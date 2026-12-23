//! Client side of `foot --server`'s Unix socket protocol (`client-protocol.h`).
//!
//! Rexia speaks this protocol directly rather than invoking `footclient`, so the terminal
//! pane's server-hosted lifecycle stays inside the process.
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
};

/// Upper bound enforced by `foot`'s `server.c` for a setup packet body.
const MAX_PACKET_SIZE: usize = 128 * 1024;

/// Foot doesn't negotiate a protocol version on the socket. Since 1.29 it expects
/// the original client's executable and argv separately from the terminal command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnLayout {
    V1_28,
    V1_29,
}

impl SpawnLayout {
    pub fn from_version(output: &str) -> Result<Self> {
        let version = output
            .split_whitespace()
            .find_map(|word| {
                let mut parts = word.split('.');
                Some((
                    parts.next()?.parse::<u32>().ok()?,
                    parts.next()?.parse::<u32>().ok()?,
                ))
            })
            .context("missing version in foot --version output")?;
        Ok(if version >= (1, 29) {
            Self::V1_29
        } else {
            Self::V1_28
        })
    }
}

/// Linux `SIGUSR1` / `SIGUSR2` values on x86_64 and aarch64.
pub const SIGUSR1: i32 = 10;
pub const SIGUSR2: i32 = 12;

/// Parameters sent to `foot --server` to open one terminal instance.
#[derive(Clone, Debug, Default)]
pub struct SpawnRequest {
    pub hold: bool,
    pub no_wait: bool,
    pub xdga_token: Option<String>,
    pub cwd: String,
    pub overrides: Vec<String>,
    pub argv: Vec<String>,
    pub envp: Vec<String>,
}

fn push_c_string(out: &mut Vec<u8>, value: &str, label: &str) -> Result<u16> {
    ensure!(!value.contains('\0'), "{label} contains a NUL byte");
    let len = value
        .len()
        .checked_add(1)
        .and_then(|n| u16::try_from(n).ok())
        .with_context(|| format!("{label} is too long for foot's protocol"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(value.as_bytes());
    out.push(0);
    Ok(len)
}

/// Encode a `SpawnRequest` as `uint32_t total_len` followed by `struct client_data` and its
/// trailing NUL-terminated payloads.
pub fn encode_spawn(layout: SpawnLayout, request: &SpawnRequest) -> Result<Vec<u8>> {
    ensure!(!request.cwd.is_empty(), "foot spawn cwd cannot be empty");
    ensure!(!request.cwd.contains('\0'), "foot spawn cwd contains NUL");
    let cwd_len = u16::try_from(request.cwd.len() + 1).context("cwd is too long")?;

    let token_bytes = match &request.xdga_token {
        Some(token) if !token.is_empty() => {
            ensure!(!token.contains('\0'), "activation token contains NUL");
            Some(token.as_bytes())
        }
        _ => None,
    };
    let token_len = match token_bytes {
        Some(bytes) => u8::try_from(bytes.len() + 1).context("activation token is too long")?,
        None => 0,
    };
    let override_count =
        u16::try_from(request.overrides.len()).context("too many foot config overrides")?;
    let argc = u16::try_from(request.argv.len()).context("too many foot argv entries")?;
    let env_count = u16::try_from(request.envp.len()).context("too many foot env entries")?;

    let mut flags = 0u8;
    if request.hold {
        flags |= 1 << 0;
    }
    if request.no_wait {
        flags |= 1 << 1;
    }
    if token_bytes.is_some() {
        flags |= 1 << 2;
    }

    let mut body = Vec::new();
    body.push(flags);
    body.push(token_len);
    if layout == SpawnLayout::V1_29 {
        // Rexia embeds the client, so there is no standalone client to relaunch.
        body.extend_from_slice(&1u16.to_le_bytes()); // empty executable, including NUL
    }
    body.extend_from_slice(&cwd_len.to_le_bytes());
    body.extend_from_slice(&override_count.to_le_bytes());
    if layout == SpawnLayout::V1_29 {
        body.extend_from_slice(&0u16.to_le_bytes()); // original client argc
    }
    body.extend_from_slice(&argc.to_le_bytes());
    body.extend_from_slice(&env_count.to_le_bytes());

    if layout == SpawnLayout::V1_29 {
        body.push(0);
    }
    body.extend_from_slice(request.cwd.as_bytes());
    body.push(0);
    if let Some(bytes) = token_bytes {
        body.extend_from_slice(bytes);
        body.push(0);
    }
    for item in &request.overrides {
        push_c_string(&mut body, item, "foot override")?;
    }
    for arg in &request.argv {
        push_c_string(&mut body, arg, "foot argv")?;
    }
    for env in &request.envp {
        push_c_string(&mut body, env, "foot env")?;
    }

    if body.len() > MAX_PACKET_SIZE {
        bail!(
            "foot spawn packet exceeds {} bytes ({})",
            MAX_PACKET_SIZE,
            body.len()
        );
    }
    let total_len = u32::try_from(body.len()).context("foot packet size overflow")?;
    let mut packet = Vec::with_capacity(4 + body.len());
    packet.extend_from_slice(&total_len.to_le_bytes());
    packet.extend_from_slice(&body);
    Ok(packet)
}

/// Connect to `foot --server` and send a spawn packet. Keep the returned stream open while
/// the terminal runs (closing it shuts the terminal down in `foot --server`).
pub fn connect_and_spawn(
    socket_path: &Path,
    layout: SpawnLayout,
    request: &SpawnRequest,
) -> Result<UnixStream> {
    let packet = encode_spawn(layout, request)?;
    let mut stream = UnixStream::connect(socket_path)
        .with_context(|| format!("connecting to foot server at {}", socket_path.display()))?;
    stream
        .write_all(&packet)
        .context("sending spawn packet to foot server")?;
    stream.flush().ok();
    Ok(stream)
}

/// Ask a running `foot --server` terminal instance to switch color theme (`SIGUSR1` for
/// dark, `SIGUSR2` for light) using `FOOT_IPC_SIGUSR`.
pub fn send_theme_signal(stream: &mut UnixStream, dark: bool) -> io::Result<()> {
    let signo = if dark { SIGUSR1 } else { SIGUSR2 };
    let mut buf = [0u8; 9];
    // enum client_ipc_code FOOT_IPC_SIGUSR = 0 (4 bytes LE)
    buf[0..4].copy_from_slice(&0u32.to_le_bytes());
    // uint8_t size = sizeof(int) = 4
    buf[4] = 4;
    // int signo (4 bytes LE)
    buf[5..9].copy_from_slice(&signo.to_le_bytes());
    stream.write_all(&buf)
}

/// Read the child's exit code once `foot --server` closes the terminal instance.
pub fn read_exit_code(stream: &mut UnixStream) -> io::Result<i32> {
    let mut buf = [0u8; 4];
    stream.read_exact(&mut buf)?;
    Ok(i32::from_le_bytes(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_client_data_matching_foot_1_28_layout() {
        let layout = SpawnLayout::from_version("foot version: 1.28.1 (release)").unwrap();
        let packet = encode_spawn(
            layout,
            &SpawnRequest {
                hold: true,
                no_wait: false,
                xdga_token: Some("tok".into()),
                cwd: "/tmp".into(),
                overrides: vec!["main.app-id=rexia-1".into()],
                argv: vec!["/bin/sh".into()],
                envp: vec!["TERM=foot".into()],
            },
        )
        .unwrap();
        let total = u32::from_le_bytes(packet[0..4].try_into().unwrap()) as usize;
        assert_eq!(total, packet.len() - 4);
        let body = &packet[4..];
        // flags: hold (bit 0) | xdga_token (bit 2) = 0b101
        assert_eq!(body[0], 0b101);
        assert_eq!(body[1], 4); // "tok\0"
        assert_eq!(u16::from_le_bytes(body[2..4].try_into().unwrap()), 5); // "/tmp\0"
        assert_eq!(u16::from_le_bytes(body[4..6].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(body[6..8].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(body[8..10].try_into().unwrap()), 1);
        assert_eq!(&body[10..15], b"/tmp\0");
        assert_eq!(&body[15..19], b"tok\0");
        let rest = &body[19..];
        let mut at = 0;
        for expected in [
            b"main.app-id=rexia-1\0".as_slice(),
            b"/bin/sh\0",
            b"TERM=foot\0",
        ] {
            let len = u16::from_le_bytes(rest[at..at + 2].try_into().unwrap()) as usize;
            assert_eq!(len, expected.len());
            assert_eq!(&rest[at + 2..at + 2 + len], expected);
            at += 2 + len;
        }
        assert_eq!(at, rest.len());
    }

    #[test]
    fn encodes_client_data_matching_foot_1_29_layout() {
        let layout = SpawnLayout::from_version("foot version: 1.29.0 (Dec 19 2026)").unwrap();
        let packet = encode_spawn(
            layout,
            &SpawnRequest {
                cwd: "/tmp".into(),
                overrides: vec!["main.app-id=p".into()],
                argv: vec!["/bin/sh".into(), "-i".into()],
                ..Default::default()
            },
        )
        .unwrap();
        let len = u32::from_le_bytes(packet[..4].try_into().unwrap());
        assert_eq!(len as usize, packet.len() - 4);
        // flags, token length, client path length, cwd length, override count,
        // client argc, command argc, env count
        assert_eq!(&packet[4..18], &[0, 0, 1, 0, 5, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(
            &packet[18..],
            b"\0/tmp\0\x0e\0main.app-id=p\0\x08\0/bin/sh\0\x03\0-i\0"
        );
    }

    #[test]
    fn rejects_invalid_inputs() {
        assert!(encode_spawn(SpawnLayout::V1_28, &SpawnRequest::default()).is_err());
        assert!(
            encode_spawn(
                SpawnLayout::V1_28,
                &SpawnRequest {
                    cwd: "/tmp".into(),
                    argv: vec!["bad\0arg".into()],
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}
