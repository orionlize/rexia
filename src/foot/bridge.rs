//! PTY relay helper run inside `foot --server` for Rex-backed panes.
//!
//! `foot --server` does not support `--pty`, so each foot terminal runs
//! `rexia --rexia-terminal-bridge <socket>`. Raw VT output from Rex's stream is written
//! to stdout (which `foot` renders directly to its Wayland `wl_shm` surface), and PTY
//! size probes return `foot`'s exact `cols x rows`.
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, Ordering},
    },
    thread,
};

const SIGWINCH: i32 = 28;
const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
const O_NONBLOCK: i32 = 0o4000;

static WINCH_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

unsafe extern "C" {
    fn pipe(fds: *mut i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn write(fd: i32, buf: *const std::ffi::c_void, count: usize) -> isize;
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

extern "C" fn handle_sigwinch(_sig: i32) {
    let fd = WINCH_WRITE_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = 1u8;
        // SAFETY: writing a single byte to a non-blocking pipe fd is async-signal-safe.
        unsafe {
            let _ = write(fd, (&raw const byte).cast(), 1);
        }
    }
}

/// Install a `SIGWINCH` self-pipe handler and return the read end.
fn install_winch_watcher() -> Option<File> {
    let mut fds = [0i32; 2];
    // SAFETY: `fds` points to 2 writable i32 slots.
    if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
        return None;
    }
    let (read_fd, write_fd) = (fds[0], fds[1]);
    // SAFETY: configure write end non-blocking so the signal handler never blocks.
    unsafe {
        let flags = fcntl(write_fd, F_GETFL);
        if flags >= 0 {
            let _ = fcntl(write_fd, F_SETFL, flags | O_NONBLOCK);
        }
        WINCH_WRITE_FD.store(write_fd, Ordering::Release);
        let _ = signal(SIGWINCH, handle_sigwinch);
        let owned = OwnedFd::from_raw_fd(read_fd);
        Some(File::from(owned))
    }
}

pub const ARG_FLAG: &str = "--rexia-terminal-bridge";

/// Frame tags over the private bridge Unix socket.
pub const TAG_OUTPUT: u8 = 0x00;
pub const TAG_QUERY_SIZE: u8 = 0x01;
pub const TAG_SIZE: u8 = 0x02;

/// If Rexia was invoked as a `foot` terminal bridge child, run the relay and return its
/// exit code. Returns `None` for normal app launches.
pub fn helper() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(ARG_FLAG.as_ref()) {
        return None;
    }
    let Some(sock) = args.next() else {
        eprintln!("rexia: missing terminal bridge socket path");
        return Some(2);
    };
    if args.next().is_some() {
        eprintln!("rexia: unexpected extra arguments to {ARG_FLAG}");
        return Some(2);
    }
    match run(Path::new(&sock)) {
        Ok(()) => Some(0),
        Err(error) => {
            eprintln!("rexia: terminal bridge failed: {error}");
            Some(1)
        }
    }
}

/// Write a framed VT output chunk from Rexia to the bridge child in a single write.
pub fn write_output(stream: &mut UnixStream, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bridge chunk too large"))?;
    let mut header = [0u8; 5];
    header[0] = TAG_OUTPUT;
    header[1..5].copy_from_slice(&len.to_le_bytes());
    let mut slices = [io::IoSlice::new(&header), io::IoSlice::new(bytes)];
    let mut slices_ref: &mut [io::IoSlice<'_>] = &mut slices;
    while !slices_ref.is_empty() {
        match stream.write_vectored(slices_ref) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "bridge socket closed",
                ));
            }
            Ok(n) => {
                io::IoSlice::advance_slices(&mut slices_ref, n);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Ask the bridge child to reply with `foot`'s current PTY size.
pub fn write_size_query(stream: &mut UnixStream) -> io::Result<()> {
    stream.write_all(&[TAG_QUERY_SIZE])
}

/// Parse one `(cols, rows)` message from the bridge child.
pub fn read_size_reply(stream: &mut UnixStream) -> io::Result<Option<(u16, u16)>> {
    let mut tag = [0u8; 1];
    match stream.read_exact(&mut tag) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if tag[0] != TAG_SIZE {
        return Ok(None);
    }
    let mut buf = [0u8; 4];
    stream.read_exact(&mut buf)?;
    let cols = u16::from_le_bytes([buf[0], buf[1]]);
    let rows = u16::from_le_bytes([buf[2], buf[3]]);
    Ok((cols > 0 && rows > 0).then_some((cols, rows)))
}

fn query_tty_size() -> Option<(u16, u16)> {
    let ws = rustix::termios::tcgetwinsize(io::stdin()).ok()?;
    (ws.ws_col > 0 && ws.ws_row > 0).then_some((ws.ws_col, ws.ws_row))
}

fn send_size(
    reply: &Mutex<UnixStream>,
    last_sent: &Mutex<Option<(u16, u16)>>,
    force: bool,
) -> io::Result<()> {
    let Some((cols, rows)) = query_tty_size() else {
        return Ok(());
    };
    {
        let mut last = last_sent.lock().expect("bridge last size");
        if !force && *last == Some((cols, rows)) {
            return Ok(());
        }
        *last = Some((cols, rows));
    }
    let mut msg = [0u8; 5];
    msg[0] = TAG_SIZE;
    msg[1..3].copy_from_slice(&cols.to_le_bytes());
    msg[3..5].copy_from_slice(&rows.to_le_bytes());
    let mut stream = reply.lock().expect("bridge reply");
    stream.write_all(&msg)?;
    stream.flush()
}

fn set_tty_raw() {
    let _ = Command::new("stty")
        .args(["raw", "-echo", "isig"])
        .stdin(Stdio::inherit())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn run(socket_path: &Path) -> io::Result<()> {
    set_tty_raw();
    let mut stream = UnixStream::connect(socket_path)?;
    let reply = Arc::new(Mutex::new(stream.try_clone()?));
    let last_sent = Arc::new(Mutex::new(None));

    // Install SIGWINCH watcher before querying the initial PTY size so a resize arriving
    // between startup and the first query is never lost.
    if let Some(mut winch_rx) = install_winch_watcher() {
        let reply = reply.clone();
        let last_sent = last_sent.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 64];
            loop {
                match winch_rx.read(&mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        if send_size(&reply, &last_sent, false).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
    }

    // Report the initial PTY geometry chosen by `foot`.
    let _ = send_size(&reply, &last_sent, true);

    // Drain bridge stdin (foot's PTY slave input / DA responses) so foot never blocks.
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut discard = [0u8; 4096];
        while let Ok(n) = stdin.read(&mut discard) {
            if n == 0 {
                break;
            }
        }
    });

    let mut stdout = io::stdout().lock();
    let mut tag = [0u8; 1];
    loop {
        match stream.read_exact(&mut tag) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        match tag[0] {
            TAG_OUTPUT => {
                let mut len_buf = [0u8; 4];
                stream.read_exact(&mut len_buf)?;
                let len = u32::from_le_bytes(len_buf) as usize;
                let mut remaining = len;
                let mut buf = [0u8; 8192];
                while remaining > 0 {
                    let take = remaining.min(buf.len());
                    stream.read_exact(&mut buf[..take])?;
                    stdout.write_all(&buf[..take])?;
                    remaining -= take;
                }
                stdout.flush()?;
            }
            TAG_QUERY_SIZE => {
                send_size(&reply, &last_sent, true)?;
            }
            _ => break,
        }
    }
    Ok(())
}
