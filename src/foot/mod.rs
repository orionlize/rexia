//! Linux `foot --server` terminal provider runtime.
//!
//! Starts a private `foot --server` connected to an embedded Wayland compositor owned by
//! Rexia, spawns terminal instances over `foot`'s Unix socket protocol (without invoking
//! `footclient`), bridges Rex VT output into `foot`'s PTY via `rexia --rexia-terminal-bridge`,
//! and delivers `foot`'s rendered `wl_shm` frames to GPUI.
pub mod bridge;
pub mod keymap;
pub mod protocol;
pub mod wayland;

use anyhow::{Context, Result, bail};
use std::{
    fs,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use wayland::{Compositor, CompositorCmd, FootFrame, PaneSurfaceStore};

/// Color palette overrides passed to `foot --server` so panes match Rexia's theme.
#[derive(Clone, Debug)]
pub struct FootColors {
    pub foreground: u32,
    pub background: u32,
    pub cursor: u32,
    pub ansi: [u32; 16],
    pub dark: bool,
}

impl FootColors {
    pub fn overrides(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(24);
        let mode = if self.dark { "dark" } else { "light" };
        out.push(format!("main.initial-color-theme={mode}"));
        for section in ["colors-dark", "colors-light"] {
            out.push(format!(
                "{section}.foreground={:06x}",
                self.foreground & 0xff_ffff
            ));
            out.push(format!(
                "{section}.background={:06x}",
                self.background & 0xff_ffff
            ));
            out.push(format!(
                "{section}.cursor={:06x} {:06x}",
                self.background & 0xff_ffff,
                self.cursor & 0xff_ffff
            ));
            for (i, rgb) in self.ansi.iter().take(8).enumerate() {
                out.push(format!("{section}.regular{i}={:06x}", rgb & 0xff_ffff));
            }
            for (i, rgb) in self.ansi.iter().skip(8).take(8).enumerate() {
                out.push(format!("{section}.bright{i}={:06x}", rgb & 0xff_ffff));
            }
        }
        out
    }
}

/// Configuration for opening one `foot --server` terminal pane.
#[derive(Clone, Debug)]
pub struct FootPaneConfig {
    pub cwd: String,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub font: String,
    pub padding: (u32, u32),
    pub colors: FootColors,
}

/// Handle to one terminal instance hosted inside `foot --server`.
pub struct FootPaneHandle {
    pub app_id: String,
    store: Arc<PaneSurfaceStore>,
    compositor: Arc<Compositor>,
    control: Option<Mutex<UnixStream>>,
    vt_tx: flume::Sender<Vec<u8>>,
    ctl_tx: mpsc::Sender<BridgeCtl>,
    size_rx: Mutex<mpsc::Receiver<(u16, u16)>>,
    bridge_sock: PathBuf,
    seen_revision: u64,
    seen_selection_seq: u64,
}

enum BridgeCtl {
    QuerySize,
    Close,
}

impl FootPaneHandle {
    /// Cloneable raw VT sender passed directly to `Rex`'s `TerminalState::set_raw_tap`
    /// (zero extra relay thread hop).
    pub fn vt_sender(&self) -> flume::Sender<Vec<u8>> {
        self.vt_tx.clone()
    }

    /// Push raw VT output bytes into `foot`'s PTY.
    pub fn write_vt(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.vt_tx.send(bytes);
        }
    }

    /// Ask `foot`'s bridge child to report the latest PTY `(cols, rows)`.
    pub fn query_size(&self) {
        let _ = self.ctl_tx.send(BridgeCtl::QuerySize);
    }

    /// Drain the newest `(cols, rows)` reported by `foot`, if any.
    pub fn take_size(&self) -> Option<(u16, u16)> {
        let rx = self.size_rx.lock().expect("foot size rx");
        let mut latest = None;
        while let Ok(sz) = rx.try_recv() {
            latest = Some(sz);
        }
        latest
    }

    /// Resize the Wayland toplevel surface in device pixels.
    pub fn resize(&self, width: u32, height: u32, scale: u32) {
        self.compositor.send(CompositorCmd::Resize {
            app_id: self.app_id.clone(),
            width: width.max(16),
            height: height.max(16),
            scale: scale.max(1),
        });
        let _ = self.ctl_tx.send(BridgeCtl::QuerySize);
    }

    pub fn set_focused(&self, focused: bool) {
        self.compositor.send(CompositorCmd::Focus {
            app_id: self.app_id.clone(),
            focused,
        });
    }

    pub fn send_key(&self, evdev_key: u32, mods: u32, pressed: bool) {
        self.compositor.send(CompositorCmd::Key {
            app_id: self.app_id.clone(),
            evdev_key,
            mods,
            pressed,
        });
    }

    pub fn send_pointer_motion(&self, x: f64, y: f64) {
        self.compositor.send(CompositorCmd::PointerMotion {
            app_id: self.app_id.clone(),
            x,
            y,
        });
    }

    pub fn send_pointer_button(&self, button: u32, pressed: bool) {
        self.compositor.send(CompositorCmd::PointerButton {
            app_id: self.app_id.clone(),
            button,
            pressed,
        });
    }

    pub fn send_pointer_axis(&self, vertical: f64, horizontal: f64) {
        self.compositor.send(CompositorCmd::PointerAxis {
            app_id: self.app_id.clone(),
            vertical,
            horizontal,
        });
    }

    /// Switch `foot`'s active color theme (`SIGUSR1` = dark, `SIGUSR2` = light).
    pub fn set_dark_theme(&self, dark: bool) {
        if let Some(control) = &self.control
            && let Ok(mut stream) = control.lock()
        {
            let _ = protocol::send_theme_signal(&mut stream, dark);
        }
    }

    /// Return a new rendered frame if `foot` committed one since the last check.
    pub fn poll_frame(&mut self) -> Option<(Option<FootFrame>, bool)> {
        let (revision, frame, closed) =
            self.store.take_if_newer(&self.app_id, self.seen_revision)?;
        self.seen_revision = revision;
        Some((frame, closed))
    }

    /// Latest frame regardless of whether it was already seen.
    pub fn latest_frame(&self) -> Option<FootFrame> {
        self.store.snapshot(&self.app_id).and_then(|(_, f, _, _)| f)
    }

    /// Current selection sequence number from the compositor store.
    pub fn selection_seq(&self) -> u64 {
        self.store.selection_seq(&self.app_id)
    }

    /// Return the latest completed selection if it changed since the last poll.
    pub fn poll_selection(&mut self) -> Option<(u64, Option<String>)> {
        let (seq, text, pending) = self.store.selection_state(&self.app_id);
        if pending || seq == self.seen_selection_seq {
            return None;
        }
        self.seen_selection_seq = seq;
        Some((seq, text))
    }

    /// Shared store handle and app_id so async copy commands can wait for an in-flight
    /// `wl_data_source::send` transfer without borrowing `FootPaneHandle`.
    pub fn selection_source(&self) -> (Arc<PaneSurfaceStore>, String) {
        (self.store.clone(), self.app_id.clone())
    }
}

impl Drop for FootPaneHandle {
    fn drop(&mut self) {
        let _ = self.ctl_tx.send(BridgeCtl::Close);
        self.compositor.send(CompositorCmd::Close {
            app_id: self.app_id.clone(),
        });
        self.store.remove(&self.app_id);
        drop(self.control.take());
        let _ = fs::remove_file(&self.bridge_sock);
    }
}

/// Manages one private `foot --server` daemon and its embedded Wayland compositor.
pub struct FootServer {
    runtime_dir: PathBuf,
    foot_sock: PathBuf,
    layout: protocol::SpawnLayout,
    compositor: Arc<Compositor>,
    store: Arc<PaneSurfaceStore>,
    child: Mutex<Child>,
    next_id: AtomicU64,
}

impl FootServer {
    /// Spawn an embedded Wayland compositor and `foot --server` connected to it.
    pub fn start() -> Result<Self> {
        let version = Command::new("foot")
            .arg("--version")
            .output()
            .context("couldn't check foot version (is foot installed and on PATH?)")?;
        let layout = protocol::SpawnLayout::from_version(&String::from_utf8_lossy(&version.stdout))
            .context("couldn't determine foot server protocol")?;
        let runtime_dir = make_runtime_dir()?;
        let foot_sock = runtime_dir.join("foot.sock");
        let _ = fs::remove_file(&foot_sock);

        let store = Arc::new(PaneSurfaceStore::default());
        let compositor = Arc::new(Compositor::start(&runtime_dir, "wayland-0", store.clone())?);

        let mut child = Command::new("foot")
            .arg(format!("--server={}", foot_sock.display()))
            .arg("--log-no-syslog")
            .env("XDG_RUNTIME_DIR", &runtime_dir)
            .env("WAYLAND_DISPLAY", "wayland-0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    anyhow::anyhow!("foot isn't installed or isn't on PATH")
                } else {
                    anyhow::anyhow!("couldn't start foot --server: {e}")
                }
            })?;

        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if let Ok(Some(status)) = child.try_wait() {
                let mut stderr = String::new();
                if let Some(mut err) = child.stderr.take() {
                    use std::io::Read;
                    let _ = err.read_to_string(&mut stderr);
                }
                let detail = stderr.trim();
                let _ = fs::remove_dir_all(&runtime_dir);
                if detail.is_empty() {
                    bail!("foot --server exited with {status}");
                }
                bail!("foot --server exited with {status}: {detail}");
            }
            if foot_sock.exists() && compositor.is_ready() {
                return Ok(Self {
                    runtime_dir,
                    foot_sock,
                    layout,
                    compositor,
                    store,
                    child: Mutex::new(child),
                    next_id: AtomicU64::new(1),
                });
            }
            thread::sleep(Duration::from_millis(2));
        }

        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&runtime_dir);
        bail!("timed out waiting for foot --server to connect to Rexia's Wayland socket")
    }

    /// Open a terminal hosted inside `foot --server` running `rexia --rexia-terminal-bridge`.
    pub fn open_pane(
        &self,
        config: FootPaneConfig,
        wake: flume::Sender<()>,
    ) -> Result<FootPaneHandle> {
        let exe = std::env::current_exe().context("locating current rexia executable")?;
        self.open_pane_with_command(config, vec![exe.display().to_string()], true, Some(wake))
    }

    /// Open a terminal hosted inside `foot --server`. When `bridge` is true, appends
    /// `--rexia-terminal-bridge <socket>` and connects the PTY relay.
    pub fn open_pane_with_command(
        &self,
        config: FootPaneConfig,
        mut argv: Vec<String>,
        bridge: bool,
        wake: Option<flume::Sender<()>>,
    ) -> Result<FootPaneHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let app_id = format!("rexia-pane-{id}");
        let wake_size = wake.clone();
        if let Some(wake) = wake {
            self.store.register_wake(app_id.clone(), wake);
        }
        let bridge_sock = self.runtime_dir.join(format!("bridge-{id}.sock"));
        let _ = fs::remove_file(&bridge_sock);

        let listener = if bridge {
            let l = UnixListener::bind(&bridge_sock)
                .with_context(|| format!("binding bridge socket {}", bridge_sock.display()))?;
            let _ = fs::set_permissions(&bridge_sock, fs::Permissions::from_mode(0o600));
            l.set_nonblocking(true)?;
            argv.push(bridge::ARG_FLAG.into());
            argv.push(bridge_sock.display().to_string());
            Some(l)
        } else {
            None
        };

        self.compositor.send(CompositorCmd::Register {
            app_id: app_id.clone(),
            width: config.width,
            height: config.height,
            scale: config.scale,
        });

        let logical_w = (config.width / config.scale.max(1)).max(1);
        let logical_h = (config.height / config.scale.max(1)).max(1);
        let mut overrides = vec![
            format!("main.app-id={app_id}"),
            format!("main.font={}", config.font),
            format!("main.pad={}x{}", config.padding.0, config.padding.1),
            format!("main.initial-window-size-pixels={logical_w}x{logical_h}"),
            "main.resize-delay-ms=0".into(),
            "main.selection-target=clipboard".into(),
            "main.dpi-aware=no".into(),
            "scrollback.lines=10000".into(),
            "cursor.style=block".into(),
        ];
        overrides.extend(config.colors.overrides());

        let cwd = if config.cwd.is_empty() || !Path::new(&config.cwd).is_dir() {
            std::env::var("HOME").unwrap_or_else(|_| "/".into())
        } else {
            config.cwd
        };
        let control = protocol::connect_and_spawn(
            &self.foot_sock,
            self.layout,
            &protocol::SpawnRequest {
                hold: false,
                no_wait: false,
                xdga_token: None,
                cwd,
                overrides,
                argv,
                envp: Vec::new(),
            },
        )?;

        let (vt_tx, vt_rx) = flume::unbounded::<Vec<u8>>();
        let (ctl_tx, ctl_rx) = mpsc::channel::<BridgeCtl>();
        let (size_tx, size_rx) = mpsc::channel::<(u16, u16)>();
        if let Some(listener) = listener {
            let sock_cleanup = bridge_sock.clone();
            let store = self.store.clone();
            let bridge_id = app_id.clone();
            thread::Builder::new()
                .name(format!("rexia-foot-bridge-{id}"))
                .spawn(move || {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    let stream = loop {
                        match listener.accept() {
                            Ok((s, _)) => break Some(s),
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                if Instant::now() >= deadline {
                                    break None;
                                }
                                thread::sleep(Duration::from_millis(1));
                            }
                            Err(_) => break None,
                        }
                    };
                    let _ = fs::remove_file(&sock_cleanup);
                    let Some((mut stream, mut reader)) = stream.and_then(|s| {
                        s.set_nonblocking(false).ok()?;
                        let reader = s.try_clone().ok()?;
                        Some((s, reader))
                    }) else {
                        // A rejected spawn never creates a Wayland surface, so the
                        // compositor can't notify the waiting pane on its own.
                        store.apply(wayland::SurfaceEvent::Closed { app_id: bridge_id });
                        return;
                    };
                    let size_thread = thread::spawn(move || {
                        while let Ok(Some(sz)) = bridge::read_size_reply(&mut reader) {
                            let _ = size_tx.send(sz);
                            if let Some(wake) = &wake_size {
                                let _ = wake.try_send(());
                            }
                        }
                    });
                    let mut batch = Vec::new();
                    loop {
                        while let Ok(ctl) = ctl_rx.try_recv() {
                            match ctl {
                                BridgeCtl::QuerySize => {
                                    if bridge::write_size_query(&mut stream).is_err() {
                                        drop(stream);
                                        let _ = size_thread.join();
                                        return;
                                    }
                                }
                                BridgeCtl::Close => {
                                    drop(stream);
                                    let _ = size_thread.join();
                                    return;
                                }
                            }
                        }
                        match vt_rx.recv_timeout(Duration::from_millis(5)) {
                            Ok(bytes) => {
                                batch.clear();
                                batch.extend_from_slice(&bytes);
                                while let Ok(more) = vt_rx.try_recv() {
                                    batch.extend_from_slice(&more);
                                    if batch.len() >= 64 * 1024 {
                                        break;
                                    }
                                }
                                if bridge::write_output(&mut stream, &batch).is_err() {
                                    break;
                                }
                            }
                            Err(flume::RecvTimeoutError::Timeout) => {}
                            Err(flume::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    drop(stream);
                    let _ = size_thread.join();
                })
                .context("spawning foot bridge thread")?;
        }

        Ok(FootPaneHandle {
            app_id,
            store: self.store.clone(),
            compositor: self.compositor.clone(),
            control: Some(Mutex::new(control)),
            vt_tx,
            ctl_tx,
            size_rx: Mutex::new(size_rx),
            bridge_sock,
            seen_revision: 0,
            seen_selection_seq: 0,
        })
    }

    pub fn is_alive(&self) -> bool {
        self.child
            .lock()
            .expect("foot child")
            .try_wait()
            .is_ok_and(|s| s.is_none())
    }
}

impl Drop for FootServer {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }
}

fn make_runtime_dir() -> Result<PathBuf> {
    let pid = std::process::id();
    let seq = RUNTIME_SEQ.fetch_add(1, Ordering::Relaxed);
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dir = base.join(format!("rexia-foot-{pid}-{seq}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)
        .with_context(|| format!("creating private foot runtime dir {}", dir.display()))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

static RUNTIME_SEQ: AtomicU64 = AtomicU64::new(1);

/// Shared lazy `FootServer` instance for the process.
static SHARED: Mutex<Option<Arc<FootServer>>> = Mutex::new(None);

/// Return the shared `FootServer`, starting it on demand if needed.
pub fn shared_server() -> Result<Arc<FootServer>> {
    let mut guard = SHARED.lock().expect("foot server lock");
    if let Some(existing) = guard.as_ref()
        && existing.is_alive()
    {
        return Ok(existing.clone());
    }
    let server = Arc::new(FootServer::start()?);
    *guard = Some(server.clone());
    Ok(server)
}

/// Stop the shared `FootServer` (for example when switching back to Ghostty).
pub fn stop_shared_server() {
    let dropped = SHARED.lock().expect("foot server lock").take();
    drop(dropped);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawns_foot_server_renders_frame_and_resizes() {
        let has_foot = Command::new("foot")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_foot {
            return;
        }
        let (wake_tx, wake_rx) = flume::unbounded();
        let t_start = Instant::now();
        let server = FootServer::start().expect("start foot --server");
        eprintln!("foot --server start: {:?}", t_start.elapsed());

        let mut pane = server
            .open_pane_with_command(
                FootPaneConfig {
                    cwd: "/tmp".into(),
                    width: 400,
                    height: 200,
                    scale: 1,
                    font: "monospace:pixelsize=14".into(),
                    padding: (8, 6),
                    colors: FootColors {
                        foreground: 0xffffff,
                        background: 0x000000,
                        cursor: 0xffffff,
                        ansi: [
                            0x000000, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff,
                            0xcccccc, 0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff,
                            0x55ffff, 0xffffff,
                        ],
                        dark: true,
                    },
                },
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "printf '\\033[2J\\033[H\\033[1;32mHELLO_FOOT\\033[0m\\n'; sleep 2".into(),
                ],
                false,
                Some(wake_tx),
            )
            .expect("open foot pane");

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut got_initial = None;
        while Instant::now() < deadline {
            if let Some((Some(frame), _)) = pane.poll_frame()
                && frame.width == 400
                && frame.height == 200
            {
                let pixels = frame.image.as_bytes(0).unwrap();
                let non_black = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[1] > 100 && p[1] > p[0].saturating_add(40))
                    .count();
                if non_black > 20 {
                    got_initial = Some((frame.width, frame.height, non_black));
                    break;
                }
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        assert!(
            got_initial.is_some(),
            "expected foot to render a 400x200 frame with green text, latest={:?}",
            pane.latest_frame().map(|f| (f.width, f.height))
        );

        // Verify live resize via xdg_toplevel::configure -> new wl_shm buffer.
        let t_resize = Instant::now();
        pane.resize(520, 260, 1);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut resized = false;
        while Instant::now() < deadline {
            if let Some((Some(frame), _)) = pane.poll_frame()
                && frame.width == 520
                && frame.height == 260
            {
                eprintln!("foot resize round-trip: {:?}", t_resize.elapsed());
                resized = true;
                break;
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        assert!(
            resized,
            "expected foot to resize and commit a 520x260 frame"
        );

        // Verify a SECOND pane (simulating creating a new session) gets its own instant wakeup
        // and updates cleanly under repeated typing-like commits.
        let (wake2_tx, wake2_rx) = flume::unbounded();
        let t_pane2 = Instant::now();
        let mut pane2 = server
            .open_pane_with_command(
                FootPaneConfig {
                    cwd: "/tmp".into(),
                    width: 640,
                    height: 360,
                    scale: 1,
                    font: "monospace:pixelsize=14".into(),
                    padding: (8, 6),
                    colors: FootColors {
                        foreground: 0xffffff,
                        background: 0x000000,
                        cursor: 0xffffff,
                        ansi: [
                            0x000000, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff,
                            0xcccccc, 0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff,
                            0x55ffff, 0xffffff,
                        ],
                        dark: true,
                    },
                },
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "for c in A B C D E; do printf '%s' \"$c\"; sleep 0.02; done; sleep 1".into(),
                ],
                false,
                Some(wake2_tx),
            )
            .expect("open second foot pane");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got_pane2 = false;
        while Instant::now() < deadline {
            if let Some((Some(frame), _)) = pane2.poll_frame()
                && frame.width == 640
                && frame.height == 360
            {
                got_pane2 = true;
                break;
            }
            let _ = wake2_rx.recv_timeout(Duration::from_millis(50));
        }
        assert!(
            got_pane2,
            "expected second session pane to receive its own instant wakeup"
        );
        eprintln!("second foot pane first frame: {:?}", t_pane2.elapsed());

        let t_key = Instant::now();
        let _ = wake2_rx.recv_timeout(Duration::from_millis(200));
        eprintln!("second foot pane update wakeup: {:?}", t_key.elapsed());

        // Verify keyboard input over our US XKB keymap and FOOT_IPC_SIGUSR theme signal.
        pane.set_focused(true);
        pane.set_dark_theme(false);
        pane.set_dark_theme(true);
        pane.send_key(30, 0, true); // evdev KEY_A
        pane.send_key(30, 0, false);
        assert!(
            server.is_alive(),
            "foot --server must remain alive after key/theme IPC"
        );
    }

    #[test]
    fn bridge_frames_round_trip_vt_and_size() {
        let (mut a, mut b) = UnixStream::pair().unwrap();
        bridge::write_output(&mut a, b"\x1b[32mhi\x1b[0m").unwrap();
        let mut tag = [0u8; 1];
        std::io::Read::read_exact(&mut b, &mut tag).unwrap();
        assert_eq!(tag[0], bridge::TAG_OUTPUT);
        let mut len = [0u8; 4];
        std::io::Read::read_exact(&mut b, &mut len).unwrap();
        let mut data = vec![0u8; u32::from_le_bytes(len) as usize];
        std::io::Read::read_exact(&mut b, &mut data).unwrap();
        assert_eq!(data, b"\x1b[32mhi\x1b[0m");

        bridge::write_size_query(&mut a).unwrap();
        std::io::Read::read_exact(&mut b, &mut tag).unwrap();
        assert_eq!(tag[0], bridge::TAG_QUERY_SIZE);

        std::io::Write::write_all(&mut b, &[bridge::TAG_SIZE, 80, 0, 24, 0]).unwrap();
        assert_eq!(bridge::read_size_reply(&mut a).unwrap(), Some((80, 24)));
    }

    #[test]
    fn opens_at_exact_device_size_without_cross_pane_scale_pollution() {
        let has_foot = Command::new("foot")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_foot {
            return;
        }
        let server = FootServer::start().expect("start foot --server");
        let colors = FootColors {
            foreground: 0xffffff,
            background: 0x000000,
            cursor: 0xffffff,
            ansi: [
                0x000000, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff, 0xcccccc,
                0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff,
            ],
            dark: true,
        };

        // Pane 1: 2x HiDPI (device pixels 2400x1600, scale pinned to 1) must report its real
        // initial PTY size immediately (not 80x24) and render at 2400x1600 on its first frame.
        let (wake1_tx, wake1_rx) = flume::unbounded();
        let size1_path = server.runtime_dir.join("size1.txt");
        let mut pane1 = server
            .open_pane_with_command(
                FootPaneConfig {
                    cwd: "/tmp".into(),
                    width: 2400,
                    height: 1600,
                    scale: 1,
                    font: "monospace:pixelsize=32.00".into(),
                    padding: (16, 12),
                    colors: colors.clone(),
                },
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    format!(
                        "stty size > {}; sleep 0.2; stty size >> {}; printf '\\033[2J\\033[H'; printf 'A%.0s' $(seq 1 200); sleep 1",
                        size1_path.display(),
                        size1_path.display()
                    ),
                ],
                false,
                Some(wake1_tx),
            )
            .expect("open pane1");

        // Pane 2: 1x (device pixels 1200x800, scale pinned to 1) must NOT inherit pane 1's size
        // or scale even after pane 1 resizes.
        pane1.resize(2400, 1600, 1);
        let (wake2_tx, wake2_rx) = flume::unbounded();
        let mut pane2 = server
            .open_pane_with_command(
                FootPaneConfig {
                    cwd: "/tmp".into(),
                    width: 1200,
                    height: 800,
                    scale: 1,
                    font: "monospace:pixelsize=16.00".into(),
                    padding: (8, 6),
                    colors,
                },
                vec!["/bin/sh".into(), "-c".into(), "sleep 1".into()],
                false,
                Some(wake2_tx),
            )
            .expect("open pane2");

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut frame1 = None;
        let mut frame2 = None;
        while Instant::now() < deadline && (frame1.is_none() || frame2.is_none()) {
            if let Some((Some(f), _)) = pane1.poll_frame()
                && f.width == 2400
                && f.height == 1600
            {
                let pixels = f.image.as_bytes(0).unwrap();
                let right_lit = pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .any(|(i, p)| (i % 2400) > 2000 && p[0] > 100);
                if right_lit {
                    frame1 = Some(f);
                }
            }
            if let Some((Some(f), _)) = pane2.poll_frame()
                && f.width == 1200
                && f.height == 800
            {
                frame2 = Some(f);
            }
            if frame1.is_none() {
                let _ = wake1_rx.recv_timeout(Duration::from_millis(20));
            }
            if frame2.is_none() {
                let _ = wake2_rx.recv_timeout(Duration::from_millis(20));
            }
        }
        let stty1 = fs::read_to_string(&size1_path).unwrap_or_default();
        let last_line = stty1.lines().last().unwrap_or_default();
        let mut parts = last_line.split_whitespace();
        let rows: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let cols: u16 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        eprintln!("[mixed_dpi] stty1={stty1:?}");
        assert!(
            cols > 80 && rows > 24,
            "expected configured PTY size matching 2400x1600, got {rows}x{cols} ({stty1:?})"
        );
        assert!(
            frame1.is_some(),
            "expected 2400x1600 pane1 with text wrapping across the full width (>2000px)"
        );
        assert!(
            frame2.is_some(),
            "expected 1200x800 pane2 without cross-pane scale pollution"
        );
    }

    #[test]
    fn bridge_reports_post_configure_pty_size_via_sigwinch() {
        let has_foot = Command::new("foot")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_foot {
            return;
        }
        let bin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/debug/rexia");
        if !bin.is_file() {
            return;
        }
        let server = FootServer::start().expect("start foot --server");
        let (wake_tx, wake_rx) = flume::unbounded();
        let pane = server
            .open_pane_with_command(
                FootPaneConfig {
                    cwd: "/tmp".into(),
                    width: 2400,
                    height: 1600,
                    scale: 1,
                    font: "monospace:pixelsize=32.00".into(),
                    padding: (16, 12),
                    colors: FootColors {
                        foreground: 0xffffff,
                        background: 0x000000,
                        cursor: 0xffffff,
                        ansi: [0; 16],
                        dark: true,
                    },
                },
                vec![bin.display().to_string()],
                true,
                Some(wake_tx),
            )
            .expect("open bridge pane");

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut sizes = Vec::new();
        while Instant::now() < deadline {
            if let Some(sz) = pane.take_size() {
                sizes.push(sz);
                if sz.0 > 80 && sz.1 > 24 {
                    break;
                }
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        eprintln!("[bridge_sigwinch] sizes={sizes:?}");
        assert!(
            sizes.iter().any(|&(c, r)| c > 80 && r > 24),
            "expected bridge to report post-configure size > 80x24 via SIGWINCH, got {sizes:?}"
        );

        // Resize to a different size and ensure SIGWINCH reports it without QuerySize racing.
        pane.resize(1600, 1000, 1);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut resized_size = None;
        while Instant::now() < deadline {
            if let Some(sz) = pane.take_size()
                && sz.0 < sizes.last().unwrap().0
            {
                resized_size = Some(sz);
                break;
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        eprintln!("[bridge_sigwinch] resized={resized_size:?}");
        assert!(
            resized_size.is_some(),
            "expected bridge to report smaller size after resize to 1600x1000"
        );
    }

    #[test]
    fn selection_store_ignores_stale_async_completions() {
        let store = PaneSurfaceStore::default();
        let (wake_tx, _wake_rx) = flume::unbounded();
        store.register_wake("p1".into(), wake_tx);

        let seq1 = store.begin_selection("p1");
        assert_eq!(store.selection_state("p1"), (seq1, None, true));

        let seq2 = store.begin_selection("p1");
        store.finish_selection("p1", seq1, Some("stale".into()));
        assert_eq!(store.selection_state("p1"), (seq2, None, true));

        store.finish_selection("p1", seq2, Some("fresh".into()));
        assert_eq!(
            store.selection_state("p1"),
            (seq2, Some("fresh".into()), false)
        );

        store.clear_selection("p1");
        assert_eq!(store.selection_state("p1"), (seq2 + 1, None, false));
    }

    #[test]
    fn foot_drag_selection_copies_exact_text_with_padding() {
        let has_foot = Command::new("foot")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_foot {
            return;
        }
        let server = FootServer::start().expect("start foot --server");
        let (wake_tx, wake_rx) = flume::unbounded();
        let mut pane = server
            .open_pane_with_command(
                FootPaneConfig {
                    cwd: "/tmp".into(),
                    width: 480,
                    height: 240,
                    scale: 1,
                    font: "monospace:pixelsize=18".into(),
                    padding: (24, 18),
                    colors: FootColors {
                        foreground: 0xffffff,
                        background: 0x000000,
                        cursor: 0x000000,
                        ansi: [0; 16],
                        dark: true,
                    },
                },
                vec![
                    "/bin/sh".into(),
                    "-c".into(),
                    "printf '\\033[?25l\\033[2J\\033[HABCDEFGHIJ\\r\\n0123456789\\r\\n'; sleep 3"
                        .into(),
                ],
                false,
                Some(wake_tx),
            )
            .expect("open foot pane");

        // Wait until both rows are rendered with visible white glyphs.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut rendered = None;
        while Instant::now() < deadline {
            if let Some((Some(frame), _)) = pane.poll_frame()
                && frame.width == 480
                && frame.height == 240
            {
                let bytes = frame.image.as_bytes(0).unwrap();
                let w = frame.width as usize;
                let h = frame.height as usize;
                let mut rows_with_ink = Vec::new();
                for y in 0..h {
                    let row = &bytes[y * w * 4..(y + 1) * w * 4];
                    let has_ink = row.as_chunks::<4>().0.iter().any(|p| p[0] > 120);
                    if has_ink {
                        rows_with_ink.push(y);
                    }
                }
                if rows_with_ink.len() >= 20 {
                    // Find contiguous vertical bands (row 0 and row 1).
                    let mut bands: Vec<(usize, usize)> = Vec::new();
                    for y in rows_with_ink {
                        match bands.last_mut() {
                            Some((_, end)) if y <= *end + 2 => *end = y,
                            _ => bands.push((y, y)),
                        }
                    }
                    if bands.len() >= 2 {
                        let (y0, y1) = bands[1];
                        let mut min_x = usize::MAX;
                        let mut max_x = 0usize;
                        for y in y0..=y1 {
                            let row = &bytes[y * w * 4..(y + 1) * w * 4];
                            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                                if p[0] > 120 {
                                    min_x = min_x.min(x);
                                    max_x = max_x.max(x);
                                }
                            }
                        }
                        if max_x > min_x + 40 {
                            rendered = Some((min_x, max_x, y0, y1));
                            break;
                        }
                    }
                }
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        let (min_x, max_x, y0, y1) = rendered.expect("expected two rendered text rows in foot");
        let mid_y = (y0 + y1) as f64 / 2.0;
        eprintln!("[foot_selection] row1 ink x=({min_x}..={max_x}) y=({y0}..={y1}) mid_y={mid_y}");

        // Triple-click row 1 ("0123456789") — confirms pointer y accounts for padding (24x18)
        // and Wayland wl_data_device::set_selection / wl_data_source::send deliver exact text.
        pane.send_pointer_motion(min_x as f64 + 2.0, mid_y);
        for _ in 0..3 {
            pane.send_pointer_button(272, true);
            pane.send_pointer_button(272, false);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut selected = None;
        while Instant::now() < deadline {
            if let Some((_, text)) = pane.poll_selection() {
                selected = text;
                if selected.is_some() {
                    break;
                }
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        assert_eq!(
            selected.as_deref().map(str::trim_end),
            Some("0123456789"),
            "triple-clicking row 1 must copy row 1 exactly (got {selected:?})"
        );

        // Single click in empty space below clears the visual highlight; note that foot
        // may keep the previous clipboard offer intact (standard clipboard behavior) rather
        // than calling set_selection(NULL). Drain any events, then verify partial drag
        // replaces the selection accurately.
        pane.send_pointer_motion(min_x as f64 + 2.0, (y1 + 60) as f64);
        pane.send_pointer_button(272, true);
        pane.send_pointer_button(272, false);
        let cleared_deadline = Instant::now() + Duration::from_millis(200);
        let mut click_event = None;
        while Instant::now() < cleared_deadline {
            if let Some(ev) = pane.poll_selection() {
                click_event = Some(ev);
                break;
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        eprintln!("[foot_selection] after empty click: {click_event:?}");

        // Drag-select the middle of row 1 ("0123456789") — confirms horizontal pointer
        // mapping accounts for padding=24 and replaces the previous selection.
        let cell_span = (max_x - min_x) as f64;
        let drag_start_x = 24.0 + cell_span * 0.25;
        let drag_end_x = 24.0 + cell_span * 0.75;
        pane.send_pointer_motion(drag_start_x, mid_y);
        pane.send_pointer_button(272, true);
        pane.send_pointer_motion(drag_end_x, mid_y);
        pane.send_pointer_button(272, false);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut partial = None;
        while Instant::now() < deadline {
            if let Some((_, Some(text))) = pane.poll_selection() {
                partial = Some(text);
                break;
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        eprintln!("[foot_selection] partial={partial:?}");
        let partial = partial.expect("expected partial drag selection from foot");
        assert!(
            "0123456789".contains(&partial) && partial.len() >= 3 && partial.len() < 10,
            "expected a middle substring of '0123456789', got {partial:?}"
        );

        // Also test dragging over row 0 ("ABCDEFGHIJ") with exact padding offset (y=24..=42).
        let row0_y = mid_y - (y1 - y0 + 6) as f64;
        let row0_mid_y = if row0_y > 18.0 { row0_y } else { 28.0 };
        pane.send_pointer_motion(25.0, row0_mid_y);
        pane.send_pointer_button(272, true);
        pane.send_pointer_motion(max_x as f64 + 2.0, row0_mid_y);
        pane.send_pointer_button(272, false);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut row0_text = None;
        while Instant::now() < deadline {
            if let Some((_, Some(text))) = pane.poll_selection() {
                row0_text = Some(text);
                break;
            }
            let _ = wake_rx.recv_timeout(Duration::from_millis(20));
        }
        eprintln!("[foot_selection] row0={row0_text:?} row0_mid_y={row0_mid_y}");
        assert_eq!(
            row0_text.as_deref().map(str::trim_end),
            Some("ABCDEFGHIJ"),
            "dragging row 0 must copy 'ABCDEFGHIJ' exactly"
        );
    }
}
