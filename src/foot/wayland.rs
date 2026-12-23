//! Minimal embedded Wayland compositor for hosting `foot --server` inside Rexia.
//!
//! Speaks the exact Wayland globals required by `foot 1.28`:
//! `wl_compositor` (v4), `wl_subcompositor` (v1), `wl_shm` (v1), `xdg_wm_base` (v2),
//! `zxdg_decoration_manager_v1` (v1, server-side decorations), `wl_seat` (v5),
//! `wl_output` (v2), and `wl_data_device_manager` (v3).
//!
//! Uses `tokio` epoll wakeup for 0% idle CPU and sub-millisecond latency, `rustix::net`
//! for `SCM_RIGHTS` FD passing, and damage-tracked `FileExt::read_exact_at` reads into
//! per-surface cached buffers to avoid copying unchanged pixels on every keystroke.
use super::keymap;
use anyhow::{Context, Result};
use gpui::RenderImage;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{self, IoSlice, IoSliceMut, Seek, SeekFrom, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::FileExt,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::Interest,
    net::{UnixListener, UnixStream},
    sync::{Notify, mpsc},
};

/// One rendered terminal surface frame from `foot --server`, already packaged as a
/// shareable GPUI `RenderImage` so consumers never clone pixel buffers.
#[derive(Clone)]
pub struct FootFrame {
    pub width: u32,
    pub height: u32,
    pub image: Arc<RenderImage>,
}

/// Events emitted by the compositor straight into `PaneSurfaceStore`.
#[derive(Clone)]
pub enum SurfaceEvent {
    Frame { app_id: String, frame: FootFrame },
    Title { app_id: String, title: String },
    Closed { app_id: String },
}

const MAX_SELECTION_BYTES: usize = 16 * 1024 * 1024;

/// Commands from Rexia panes to the compositor thread.
pub enum CompositorCmd {
    Register {
        app_id: String,
        width: u32,
        height: u32,
        scale: u32,
    },
    Resize {
        app_id: String,
        width: u32,
        height: u32,
        scale: u32,
    },
    Focus {
        app_id: String,
        focused: bool,
    },
    Key {
        app_id: String,
        evdev_key: u32,
        mods: u32,
        pressed: bool,
    },
    PointerMotion {
        app_id: String,
        x: f64,
        y: f64,
    },
    PointerButton {
        app_id: String,
        button: u32,
        pressed: bool,
    },
    PointerAxis {
        app_id: String,
        vertical: f64,
        horizontal: f64,
    },
    Close {
        app_id: String,
    },
}

/// Running embedded Wayland compositor bound to `<runtime_dir>/<socket_name>`.
pub struct Compositor {
    cmd_tx: mpsc::UnboundedSender<CompositorCmd>,
    stop: Arc<AtomicBool>,
    stop_notify: Arc<Notify>,
    connected: Arc<AtomicBool>,
    output_ready: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    socket_path: PathBuf,
}

impl Compositor {
    pub fn start(
        runtime_dir: &Path,
        socket_name: &str,
        store: Arc<PaneSurfaceStore>,
    ) -> Result<Self> {
        let socket_path = runtime_dir.join(socket_name);
        let _ = std::fs::remove_file(&socket_path);
        let std_listener = std::os::unix::net::UnixListener::bind(&socket_path)
            .with_context(|| format!("binding Wayland socket {}", socket_path.display()))?;
        std_listener.set_nonblocking(true)?;

        let keymap_path = runtime_dir.join("rexia-foot.xkb");
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_notify = Arc::new(Notify::new());
        let connected = Arc::new(AtomicBool::new(false));
        let output_ready = Arc::new(AtomicBool::new(false));
        let start_time = Instant::now();

        let thread_stop = stop.clone();
        let thread_notify = stop_notify.clone();
        let thread_connected = connected.clone();
        let thread_output = output_ready.clone();
        let thread = thread::Builder::new()
            .name("rexia-foot-wayland".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .build()
                else {
                    return;
                };
                rt.block_on(async move {
                    let Ok(listener) = UnixListener::from_std(std_listener) else {
                        return;
                    };
                    let mut state = CompositorState::new(
                        listener,
                        keymap_path,
                        cmd_rx,
                        store,
                        thread_connected,
                        thread_output,
                        start_time,
                    );
                    state.run(thread_stop, thread_notify).await;
                });
            })
            .context("spawning foot Wayland compositor thread")?;

        Ok(Self {
            cmd_tx,
            stop,
            stop_notify,
            connected,
            output_ready,
            thread: Some(thread),
            socket_path,
        })
    }

    pub fn send(&self, cmd: CompositorCmd) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn is_ready(&self) -> bool {
        self.connected.load(Ordering::Acquire) && self.output_ready.load(Ordering::Acquire)
    }

    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.is_ready() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

impl Drop for Compositor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.stop_notify.notify_waiters();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

/// Shared per-pane frame store updated directly by the compositor thread. Each pane
/// registers its own `flume::Sender<()>` so new sessions, tabs and splits wake instantly.
#[derive(Default)]
pub struct PaneSurfaceStore {
    inner: Mutex<HashMap<String, PaneSurfaceData>>,
}

#[derive(Default)]
pub struct PaneSurfaceData {
    pub frame: Option<FootFrame>,
    pub title: Option<String>,
    pub selection: Option<String>,
    pub selection_seq: u64,
    pub selection_pending: bool,
    pub closed: bool,
    pub revision: u64,
    wake: Option<flume::Sender<()>>,
}

impl PaneSurfaceStore {
    pub fn register_wake(&self, app_id: String, wake: flume::Sender<()>) {
        let mut map = self.inner.lock().expect("foot surface store");
        let entry = map.entry(app_id).or_default();
        entry.wake = Some(wake);
    }

    pub fn begin_selection(&self, app_id: &str) -> u64 {
        let mut map = self.inner.lock().expect("foot surface store");
        let entry = map.entry(app_id.to_owned()).or_default();
        entry.selection_seq += 1;
        entry.selection_pending = true;
        entry.selection_seq
    }

    pub fn finish_selection(&self, app_id: &str, seq: u64, text: Option<String>) {
        let wake = {
            let mut map = self.inner.lock().expect("foot surface store");
            let Some(entry) = map.get_mut(app_id) else {
                return;
            };
            if entry.selection_seq != seq {
                return;
            }
            entry.selection = text.filter(|s| !s.is_empty());
            entry.selection_pending = false;
            entry.revision += 1;
            entry.wake.clone()
        };
        if let Some(tx) = wake {
            let _ = tx.try_send(());
        }
    }

    pub fn clear_selection(&self, app_id: &str) {
        let wake = {
            let mut map = self.inner.lock().expect("foot surface store");
            let Some(entry) = map.get_mut(app_id) else {
                return;
            };
            entry.selection_seq += 1;
            entry.selection = None;
            entry.selection_pending = false;
            entry.revision += 1;
            entry.wake.clone()
        };
        if let Some(tx) = wake {
            let _ = tx.try_send(());
        }
    }

    pub fn selection_seq(&self, app_id: &str) -> u64 {
        let map = self.inner.lock().expect("foot surface store");
        map.get(app_id).map_or(0, |e| e.selection_seq)
    }

    pub fn selection_state(&self, app_id: &str) -> (u64, Option<String>, bool) {
        let map = self.inner.lock().expect("foot surface store");
        match map.get(app_id) {
            Some(entry) => (
                entry.selection_seq,
                entry.selection.clone(),
                entry.selection_pending,
            ),
            None => (0, None, false),
        }
    }

    pub fn apply(&self, event: SurfaceEvent) {
        let wake = {
            let mut map = self.inner.lock().expect("foot surface store");
            match event {
                SurfaceEvent::Frame { app_id, frame } => {
                    let entry = map.entry(app_id).or_default();
                    entry.frame = Some(frame);
                    entry.revision += 1;
                    entry.wake.clone()
                }
                SurfaceEvent::Title { app_id, title } => {
                    let entry = map.entry(app_id).or_default();
                    entry.title = Some(title);
                    entry.revision += 1;
                    None
                }
                SurfaceEvent::Closed { app_id } => {
                    // A delayed bridge timeout or surface destroy can follow pane removal.
                    let Some(entry) = map.get_mut(&app_id) else {
                        return;
                    };
                    entry.closed = true;
                    entry.revision += 1;
                    entry.wake.clone()
                }
            }
        };
        if let Some(tx) = wake {
            let _ = tx.try_send(());
        }
    }

    pub fn snapshot(&self, app_id: &str) -> Option<(u64, Option<FootFrame>, Option<String>, bool)> {
        let map = self.inner.lock().expect("foot surface store");
        let entry = map.get(app_id)?;
        Some((
            entry.revision,
            entry.frame.clone(),
            entry.title.clone(),
            entry.closed,
        ))
    }

    pub fn take_if_newer(
        &self,
        app_id: &str,
        seen_revision: u64,
    ) -> Option<(u64, Option<FootFrame>, bool)> {
        let map = self.inner.lock().expect("foot surface store");
        let entry = map.get(app_id)?;
        if entry.revision == seen_revision {
            return None;
        }
        Some((entry.revision, entry.frame.clone(), entry.closed))
    }

    pub fn remove(&self, app_id: &str) {
        self.inner
            .lock()
            .expect("foot surface store")
            .remove(app_id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjKind {
    Display,
    Registry,
    Compositor,
    Subcompositor,
    Shm,
    ShmPool,
    Buffer,
    Surface,
    Region,
    Subsurface,
    XdgWmBase,
    XdgPositioner,
    XdgSurface,
    XdgToplevel,
    XdgPopup,
    DecorationManager,
    ToplevelDecoration,
    Seat,
    Keyboard,
    Pointer,
    Touch,
    Output,
    DataDeviceManager,
    DataSource,
    DataDevice,
    Callback,
}

struct ShmPool {
    file: File,
    size: usize,
}

struct ShmBuffer {
    pool_id: u32,
    offset: usize,
    width: u32,
    height: u32,
    stride: usize,
    format: u32,
}

#[derive(Clone, Copy)]
struct DamageRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    buffer_coords: bool,
}

#[derive(Default)]
struct SurfaceState {
    pending_buffer: Option<u32>,
    has_buffer_update: bool,
    pending_damage: Vec<DamageRect>,
    cached_pixels: Option<(u32, u32, Vec<u8>)>,
    pending_frame_cbs: Vec<u32>,
    scale: u32,
    xdg_surface_id: Option<u32>,
    toplevel_id: Option<u32>,
    app_id: Option<String>,
    title: Option<String>,
    configured: bool,
    decoration_id: Option<u32>,
    decoration_configured: bool,
    is_cursor: bool,
}

#[derive(Default)]
struct PendingPane {
    width: u32,
    height: u32,
    scale: u32,
    focused: bool,
}

struct ClientConn {
    stream: UnixStream,
    recv_buf: Vec<u8>,
    recv_fds: VecDeque<OwnedFd>,
    objects: HashMap<u32, ObjKind>,
    pools: HashMap<u32, ShmPool>,
    buffers: HashMap<u32, ShmBuffer>,
    surfaces: HashMap<u32, SurfaceState>,
    xdg_surfaces: HashMap<u32, u32>, // xdg_surface_id -> wl_surface_id
    toplevels: HashMap<u32, u32>,    // xdg_toplevel_id -> wl_surface_id
    decorations: HashMap<u32, u32>,  // decoration_id -> wl_surface_id
    data_sources: HashMap<u32, Vec<String>>,
    selection_source: Option<(u32, String)>, // (wl_data_source id, owner app_id)
    keyboards: Vec<u32>,
    pointers: Vec<u32>,
    outputs: Vec<u32>,
    keyboard_focus: Option<u32>,
    pointer_focus: Option<u32>,
    next_serial: u32,
    alive: bool,
}

impl ClientConn {
    fn new(stream: UnixStream) -> Self {
        let mut objects = HashMap::new();
        objects.insert(1, ObjKind::Display);
        Self {
            stream,
            recv_buf: Vec::new(),
            recv_fds: VecDeque::new(),
            objects,
            pools: HashMap::new(),
            buffers: HashMap::new(),
            surfaces: HashMap::new(),
            xdg_surfaces: HashMap::new(),
            toplevels: HashMap::new(),
            decorations: HashMap::new(),
            data_sources: HashMap::new(),
            selection_source: None,
            keyboards: Vec::new(),
            pointers: Vec::new(),
            outputs: Vec::new(),
            keyboard_focus: None,
            pointer_focus: None,
            next_serial: 1,
            alive: true,
        }
    }

    fn serial(&mut self) -> u32 {
        let s = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1).max(1);
        s
    }

    fn send_msg(&mut self, obj_id: u32, opcode: u16, payload: &[u8], fds: &[OwnedFd]) {
        let total = 8 + payload.len();
        let mut packet = Vec::with_capacity(total);
        packet.extend_from_slice(&obj_id.to_le_bytes());
        let header = ((total as u32) << 16) | u32::from(opcode);
        packet.extend_from_slice(&header.to_le_bytes());
        packet.extend_from_slice(payload);

        let mut sent = 0usize;
        let mut send_fds = true;
        while sent < packet.len() {
            let slice = [IoSlice::new(&packet[sent..])];
            let res = self.stream.try_io(Interest::WRITABLE, || {
                if send_fds && !fds.is_empty() {
                    let borrowed: Vec<_> = fds.iter().map(AsFd::as_fd).collect();
                    let mut space =
                        vec![MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(borrowed.len()))];
                    let mut anc = SendAncillaryBuffer::new(&mut space);
                    let _ = anc.push(SendAncillaryMessage::ScmRights(&borrowed));
                    sendmsg(self.stream.as_fd(), &slice, &mut anc, SendFlags::NOSIGNAL)
                        .map_err(io::Error::from)
                } else {
                    let mut anc = SendAncillaryBuffer::new(&mut []);
                    sendmsg(self.stream.as_fd(), &slice, &mut anc, SendFlags::NOSIGNAL)
                        .map_err(io::Error::from)
                }
            });
            match res {
                Ok(n) if n > 0 => {
                    sent += n;
                    send_fds = false;
                }
                Ok(_) => {
                    self.alive = false;
                    return;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_micros(100));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.alive = false;
                    return;
                }
            }
        }
    }

    fn read_incoming(&mut self) -> bool {
        let mut progressed = false;
        let mut buf = [0u8; 32768];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(16))];
        loop {
            let mut anc = RecvAncillaryBuffer::new(&mut space);
            let res = self.stream.try_io(Interest::READABLE, || {
                recvmsg(
                    self.stream.as_fd(),
                    &mut [IoSliceMut::new(&mut buf)],
                    &mut anc,
                    RecvFlags::CMSG_CLOEXEC,
                )
                .map_err(io::Error::from)
            });
            match res {
                Ok(msg) if msg.bytes == 0 => {
                    self.alive = false;
                    return progressed;
                }
                Ok(msg) => {
                    self.recv_buf.extend_from_slice(&buf[..msg.bytes]);
                    for item in anc.drain() {
                        if let RecvAncillaryMessage::ScmRights(fds) = item {
                            self.recv_fds.extend(fds);
                        }
                    }
                    progressed = true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return progressed,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.alive = false;
                    return progressed;
                }
            }
        }
    }

    fn delete_id(&mut self, id: u32) {
        self.objects.remove(&id);
        self.send_msg(1, 1, &id.to_le_bytes(), &[]);
    }

    fn surface_id_by_app(&self, app_id: &str) -> Option<u32> {
        self.surfaces
            .iter()
            .find_map(|(&id, s)| (s.app_id.as_deref() == Some(app_id)).then_some(id))
    }

    fn send_configure(&mut self, surface_id: u32, width: u32, height: u32, scale: u32) {
        let scale = scale.max(1);
        let logical_w = (width / scale).max(1) as i32;
        let logical_h = (height / scale).max(1) as i32;
        let (xdg_id, toplevel_id, deco_id, deco_done) = {
            let Some(surface) = self.surfaces.get(&surface_id) else {
                return;
            };
            (
                surface.xdg_surface_id,
                surface.toplevel_id,
                surface.decoration_id,
                surface.decoration_configured,
            )
        };
        if let (Some(deco_id), false) = (deco_id, deco_done) {
            self.send_msg(deco_id, 0, &2u32.to_le_bytes(), &[]);
            if let Some(surface) = self.surfaces.get_mut(&surface_id) {
                surface.decoration_configured = true;
            }
        }
        if let Some(toplevel_id) = toplevel_id {
            let mut payload = Vec::with_capacity(32);
            payload.extend_from_slice(&logical_w.to_le_bytes());
            payload.extend_from_slice(&logical_h.to_le_bytes());
            let states: [u32; 5] = [4, 5, 6, 7, 8];
            let array_len = (states.len() * 4) as u32;
            payload.extend_from_slice(&array_len.to_le_bytes());
            for state in states {
                payload.extend_from_slice(&state.to_le_bytes());
            }
            self.send_msg(toplevel_id, 0, &payload, &[]);
        }
        if let Some(xdg_id) = xdg_id {
            let serial = self.serial();
            self.send_msg(xdg_id, 0, &serial.to_le_bytes(), &[]);
            if let Some(surface) = self.surfaces.get_mut(&surface_id) {
                surface.configured = true;
            }
        }
    }

    fn send_output_info(&mut self, output_id: u32, scale: u32) {
        let scale = scale.max(1) as i32;
        let mut geo = Vec::new();
        geo.extend_from_slice(&0i32.to_le_bytes());
        geo.extend_from_slice(&0i32.to_le_bytes());
        geo.extend_from_slice(&340i32.to_le_bytes());
        geo.extend_from_slice(&210i32.to_le_bytes());
        geo.extend_from_slice(&0i32.to_le_bytes());
        put_string(&mut geo, "Rexia");
        put_string(&mut geo, "Foot");
        geo.extend_from_slice(&0i32.to_le_bytes());
        self.send_msg(output_id, 0, &geo, &[]);

        let mut mode = Vec::with_capacity(16);
        mode.extend_from_slice(&3u32.to_le_bytes());
        mode.extend_from_slice(&1920i32.to_le_bytes());
        mode.extend_from_slice(&1080i32.to_le_bytes());
        mode.extend_from_slice(&60_000i32.to_le_bytes());
        self.send_msg(output_id, 1, &mode, &[]);

        self.send_msg(output_id, 3, &scale.to_le_bytes(), &[]);
        self.send_msg(output_id, 2, &[], &[]);
    }

    fn send_keymap(&mut self, keyboard_id: u32, keymap_path: &Path) {
        let bytes = keymap::US_KEYMAP.as_bytes();
        let size = (bytes.len() + 1) as u32;
        let Ok(mut file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(keymap_path)
        else {
            return;
        };
        let _ = std::fs::remove_file(keymap_path);
        if file.write_all(bytes).is_err()
            || file.write_all(&[0]).is_err()
            || file.seek(SeekFrom::Start(0)).is_err()
        {
            return;
        }
        let fd: OwnedFd = file.into();
        let mut payload = Vec::with_capacity(8);
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&size.to_le_bytes());
        self.send_msg(keyboard_id, 0, &payload, &[fd]);
        let mut repeat = Vec::with_capacity(8);
        repeat.extend_from_slice(&25i32.to_le_bytes());
        repeat.extend_from_slice(&400i32.to_le_bytes());
        self.send_msg(keyboard_id, 5, &repeat, &[]);
    }

    fn set_keyboard_focus(&mut self, surface_id: Option<u32>) {
        if self.keyboard_focus == surface_id {
            return;
        }
        if let Some(old) = self.keyboard_focus.take() {
            let serial = self.serial();
            let mut payload = Vec::with_capacity(8);
            payload.extend_from_slice(&serial.to_le_bytes());
            payload.extend_from_slice(&old.to_le_bytes());
            let keyboards = self.keyboards.clone();
            for kb in keyboards {
                self.send_msg(kb, 2, &payload, &[]);
            }
        }
        if let Some(new_id) = surface_id {
            let serial = self.serial();
            let mut payload = Vec::with_capacity(12);
            payload.extend_from_slice(&serial.to_le_bytes());
            payload.extend_from_slice(&new_id.to_le_bytes());
            payload.extend_from_slice(&0u32.to_le_bytes());
            let keyboards = self.keyboards.clone();
            for kb in keyboards {
                self.send_msg(kb, 1, &payload, &[]);
            }
            self.keyboard_focus = Some(new_id);
        }
    }

    fn send_key(
        &mut self,
        surface_id: u32,
        evdev_key: u32,
        mods: u32,
        pressed: bool,
        time_ms: u32,
    ) {
        self.set_keyboard_focus(Some(surface_id));
        let keyboards = self.keyboards.clone();
        let mod_serial = self.serial();
        let mut mod_payload = Vec::with_capacity(20);
        mod_payload.extend_from_slice(&mod_serial.to_le_bytes());
        mod_payload.extend_from_slice(&mods.to_le_bytes());
        mod_payload.extend_from_slice(&0u32.to_le_bytes());
        mod_payload.extend_from_slice(&0u32.to_le_bytes());
        mod_payload.extend_from_slice(&0u32.to_le_bytes());
        let key_serial = self.serial();
        let mut key_payload = Vec::with_capacity(16);
        key_payload.extend_from_slice(&key_serial.to_le_bytes());
        key_payload.extend_from_slice(&time_ms.to_le_bytes());
        key_payload.extend_from_slice(&evdev_key.to_le_bytes());
        key_payload.extend_from_slice(&(u32::from(pressed)).to_le_bytes());
        for kb in keyboards {
            self.send_msg(kb, 4, &mod_payload, &[]);
            self.send_msg(kb, 3, &key_payload, &[]);
        }
    }

    fn ensure_pointer_focus(&mut self, surface_id: u32, x: f64, y: f64) {
        if self.pointer_focus == Some(surface_id) {
            return;
        }
        let pointers = self.pointers.clone();
        if let Some(old) = self.pointer_focus.take() {
            let serial = self.serial();
            let mut payload = Vec::with_capacity(8);
            payload.extend_from_slice(&serial.to_le_bytes());
            payload.extend_from_slice(&old.to_le_bytes());
            for ptr in &pointers {
                self.send_msg(*ptr, 1, &payload, &[]);
                self.send_msg(*ptr, 5, &[], &[]);
            }
        }
        let serial = self.serial();
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&serial.to_le_bytes());
        payload.extend_from_slice(&surface_id.to_le_bytes());
        payload.extend_from_slice(&wl_fixed(x).to_le_bytes());
        payload.extend_from_slice(&wl_fixed(y).to_le_bytes());
        for ptr in &pointers {
            self.send_msg(*ptr, 0, &payload, &[]);
            self.send_msg(*ptr, 5, &[], &[]);
        }
        self.pointer_focus = Some(surface_id);
    }

    fn send_pointer_motion(&mut self, surface_id: u32, x: f64, y: f64, time_ms: u32) {
        self.ensure_pointer_focus(surface_id, x, y);
        let pointers = self.pointers.clone();
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&time_ms.to_le_bytes());
        payload.extend_from_slice(&wl_fixed(x).to_le_bytes());
        payload.extend_from_slice(&wl_fixed(y).to_le_bytes());
        for ptr in pointers {
            self.send_msg(ptr, 2, &payload, &[]);
            self.send_msg(ptr, 5, &[], &[]);
        }
    }

    fn send_pointer_button(&mut self, surface_id: u32, button: u32, pressed: bool, time_ms: u32) {
        self.ensure_pointer_focus(surface_id, 0.0, 0.0);
        let pointers = self.pointers.clone();
        let serial = self.serial();
        let mut payload = Vec::with_capacity(16);
        payload.extend_from_slice(&serial.to_le_bytes());
        payload.extend_from_slice(&time_ms.to_le_bytes());
        payload.extend_from_slice(&button.to_le_bytes());
        payload.extend_from_slice(&(u32::from(pressed)).to_le_bytes());
        for ptr in pointers {
            self.send_msg(ptr, 3, &payload, &[]);
            self.send_msg(ptr, 5, &[], &[]);
        }
    }

    fn send_pointer_axis(&mut self, surface_id: u32, vertical: f64, horizontal: f64, time_ms: u32) {
        self.ensure_pointer_focus(surface_id, 0.0, 0.0);
        let pointers = self.pointers.clone();
        for ptr in pointers {
            let mut any = false;
            if vertical.abs() > f64::EPSILON {
                let mut payload = Vec::with_capacity(12);
                payload.extend_from_slice(&time_ms.to_le_bytes());
                payload.extend_from_slice(&0u32.to_le_bytes());
                payload.extend_from_slice(&wl_fixed(vertical).to_le_bytes());
                self.send_msg(ptr, 4, &payload, &[]);
                any = true;
            }
            if horizontal.abs() > f64::EPSILON {
                let mut payload = Vec::with_capacity(12);
                payload.extend_from_slice(&time_ms.to_le_bytes());
                payload.extend_from_slice(&1u32.to_le_bytes());
                payload.extend_from_slice(&wl_fixed(horizontal).to_le_bytes());
                self.send_msg(ptr, 4, &payload, &[]);
                any = true;
            }
            if any {
                self.send_msg(ptr, 5, &[], &[]);
            }
        }
    }

    /// Read a `wl_shm` buffer into the surface's cached pixel buffer, reading only the
    /// damaged rows when the surface size is unchanged and damage rects were supplied.
    /// Wraps the result in `Arc<RenderImage>` once so downstream consumers never re-copy.
    fn read_buffer_frame(
        &mut self,
        surface_id: u32,
        buffer_id: u32,
        damage: &[DamageRect],
    ) -> Option<FootFrame> {
        let buf = self.buffers.get(&buffer_id)?;
        let pool = self.pools.get(&buf.pool_id)?;
        let (width, height, stride, offset, format) =
            (buf.width, buf.height, buf.stride, buf.offset, buf.format);
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return None;
        }
        let row_bytes = (width as usize).checked_mul(4)?;
        if stride < row_bytes {
            return None;
        }
        let total_src = stride
            .checked_mul(height as usize - 1)?
            .checked_add(row_bytes)?;
        let end = offset.checked_add(total_src)?;
        if end > pool.size {
            return None;
        }

        let surface = self.surfaces.get_mut(&surface_id)?;
        let scale = surface.scale.max(1) as i64;
        let dest_len = row_bytes * height as usize;

        let reuse = matches!(
            &surface.cached_pixels,
            Some((cw, ch, buf)) if *cw == width && *ch == height && buf.len() == dest_len
        ) && !damage.is_empty();

        let bgra_owned = if reuse {
            let (_, _, cached) = surface.cached_pixels.as_mut().expect("cached");
            let mut full = false;
            let mut row_ranges: Vec<(usize, usize)> = Vec::with_capacity(damage.len());
            for rect in damage {
                let (x, y, w, h) = if rect.buffer_coords {
                    (
                        i64::from(rect.x),
                        i64::from(rect.y),
                        i64::from(rect.w),
                        i64::from(rect.h),
                    )
                } else {
                    (
                        i64::from(rect.x).saturating_mul(scale),
                        i64::from(rect.y).saturating_mul(scale),
                        i64::from(rect.w).saturating_mul(scale),
                        i64::from(rect.h).saturating_mul(scale),
                    )
                };
                if w <= 0 || h <= 0 {
                    continue;
                }
                let x0 = x.clamp(0, i64::from(width)) as usize;
                let y0 = y.clamp(0, i64::from(height)) as usize;
                let x1 = x.saturating_add(w).clamp(0, i64::from(width)) as usize;
                let y1 = y.saturating_add(h).clamp(0, i64::from(height)) as usize;
                if x0 == 0 && y0 == 0 && x1 == width as usize && y1 == height as usize {
                    full = true;
                    break;
                }
                if y1 > y0 && x1 > x0 {
                    row_ranges.push((y0, y1));
                }
            }
            if full || row_ranges.is_empty() {
                if !read_full_frame(
                    &pool.file,
                    offset,
                    stride,
                    row_bytes,
                    height as usize,
                    format,
                    cached,
                ) {
                    return None;
                }
            } else {
                // Merge overlapping row intervals so every damaged row is read once.
                row_ranges.sort_unstable();
                let mut merged: Vec<(usize, usize)> = Vec::with_capacity(row_ranges.len());
                for (s, e) in row_ranges {
                    if let Some(last) = merged.last_mut()
                        && s <= last.1
                    {
                        last.1 = last.1.max(e);
                    } else {
                        merged.push((s, e));
                    }
                }
                for (y0, y1) in merged {
                    let count = y1 - y0;
                    if stride == row_bytes {
                        let dst_start = y0 * row_bytes;
                        let dst_end = y1 * row_bytes;
                        let src_off = offset + dst_start;
                        pool.file
                            .read_exact_at(&mut cached[dst_start..dst_end], src_off as u64)
                            .ok()?;
                        if format == 1 {
                            for pixel in cached[dst_start..dst_end].as_chunks_mut::<4>().0 {
                                pixel[3] = 255;
                            }
                        }
                    } else {
                        for row in 0..count {
                            let y = y0 + row;
                            let dst_start = y * row_bytes;
                            let src_off = offset + y * stride;
                            pool.file
                                .read_exact_at(
                                    &mut cached[dst_start..dst_start + row_bytes],
                                    src_off as u64,
                                )
                                .ok()?;
                            if format == 1 {
                                for pixel in cached[dst_start..dst_start + row_bytes]
                                    .as_chunks_mut::<4>()
                                    .0
                                {
                                    pixel[3] = 255;
                                }
                            }
                        }
                    }
                }
            }
            cached.clone()
        } else {
            let mut pixels = vec![0u8; dest_len];
            if !read_full_frame(
                &pool.file,
                offset,
                stride,
                row_bytes,
                height as usize,
                format,
                &mut pixels,
            ) {
                return None;
            }
            let copy = pixels.clone();
            surface.cached_pixels = Some((width, height, pixels));
            copy
        };

        let image_buf = image::RgbaImage::from_raw(width, height, bgra_owned)?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(image_buf)]));
        Some(FootFrame {
            width,
            height,
            image,
        })
    }
}

fn read_full_frame(
    file: &File,
    offset: usize,
    stride: usize,
    row_bytes: usize,
    height: usize,
    format: u32,
    dst: &mut [u8],
) -> bool {
    if stride == row_bytes {
        if file.read_exact_at(dst, offset as u64).is_err() {
            return false;
        }
    } else {
        for y in 0..height {
            let dst_start = y * row_bytes;
            let src_off = offset + y * stride;
            if file
                .read_exact_at(&mut dst[dst_start..dst_start + row_bytes], src_off as u64)
                .is_err()
            {
                return false;
            }
        }
    }
    if format == 1 {
        for pixel in dst.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    true
}

struct CompositorState {
    listener: UnixListener,
    keymap_path: PathBuf,
    cmd_rx: mpsc::UnboundedReceiver<CompositorCmd>,
    store: Arc<PaneSurfaceStore>,
    connected: Arc<AtomicBool>,
    output_ready: Arc<AtomicBool>,
    start_time: Instant,
    clients: Vec<ClientConn>,
    panes: HashMap<String, PendingPane>,
    scale: u32,
}

impl CompositorState {
    fn new(
        listener: UnixListener,
        keymap_path: PathBuf,
        cmd_rx: mpsc::UnboundedReceiver<CompositorCmd>,
        store: Arc<PaneSurfaceStore>,
        connected: Arc<AtomicBool>,
        output_ready: Arc<AtomicBool>,
        start_time: Instant,
    ) -> Self {
        Self {
            listener,
            keymap_path,
            cmd_rx,
            store,
            connected,
            output_ready,
            start_time,
            clients: Vec::new(),
            panes: HashMap::new(),
            scale: 1,
        }
    }

    fn now_ms(&self) -> u32 {
        self.start_time.elapsed().as_millis() as u32
    }

    async fn run(&mut self, stop: Arc<AtomicBool>, stop_notify: Arc<Notify>) {
        while !stop.load(Ordering::Acquire) {
            // Wait via epoll for any listener connection, client message, command, or stop.
            let ready = if self.clients.is_empty() {
                tokio::select! {
                    _ = stop_notify.notified() => break,
                    accepted = self.listener.accept() => {
                        if let Ok((stream, _)) = accepted {
                            self.clients.push(ClientConn::new(stream));
                            self.connected.store(true, Ordering::Release);
                        }
                        true
                    }
                    cmd = self.cmd_rx.recv() => {
                        match cmd {
                            Some(cmd) => self.handle_cmd(cmd),
                            None => break,
                        }
                        true
                    }
                }
            } else {
                // Borrow only the first client's readiness future cleanly; in practice
                // `foot --server` opens one Wayland connection shared by all its terminals.
                let readable = self.clients[0].stream.readable();
                tokio::select! {
                    _ = stop_notify.notified() => break,
                    accepted = self.listener.accept() => {
                        if let Ok((stream, _)) = accepted {
                            self.clients.push(ClientConn::new(stream));
                            self.connected.store(true, Ordering::Release);
                        }
                        true
                    }
                    cmd = self.cmd_rx.recv() => {
                        match cmd {
                            Some(cmd) => self.handle_cmd(cmd),
                            None => break,
                        }
                        true
                    }
                    res = readable => {
                        if res.is_err() {
                            self.clients[0].alive = false;
                        }
                        true
                    }
                }
            };
            if !ready {
                continue;
            }
            // Drain any additional queued commands and incoming Wayland messages in one turn.
            while let Ok(cmd) = self.cmd_rx.try_recv() {
                self.handle_cmd(cmd);
            }
            let mut idx = 0;
            while idx < self.clients.len() {
                self.clients[idx].read_incoming();
                while self.clients[idx].alive && self.dispatch_one(idx) {}
                if !self.clients[idx].alive {
                    let dropped = self.clients.remove(idx);
                    for s in dropped.surfaces.into_values() {
                        if let Some(app_id) = s.app_id {
                            self.store.apply(SurfaceEvent::Closed { app_id });
                        }
                    }
                    if self.clients.is_empty() {
                        self.connected.store(false, Ordering::Release);
                        self.output_ready.store(false, Ordering::Release);
                    }
                } else {
                    idx += 1;
                }
            }
        }
    }

    fn handle_cmd(&mut self, cmd: CompositorCmd) {
        let time_ms = self.now_ms();
        match cmd {
            CompositorCmd::Register {
                app_id,
                width,
                height,
                scale,
            } => {
                let width = width.max(16);
                let height = height.max(16);
                let scale = scale.max(1);
                self.panes.insert(
                    app_id.clone(),
                    PendingPane {
                        width,
                        height,
                        scale,
                        focused: false,
                    },
                );
                // If foot committed its surface before Register arrived, reconfigure it now
                // instead of leaving it stuck at the fallback 800x600 size.
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        client.send_configure(surface_id, width, height, scale);
                    }
                }
            }
            CompositorCmd::Resize {
                app_id,
                width,
                height,
                scale,
            } => {
                let width = width.max(16);
                let height = height.max(16);
                let scale = scale.max(1);
                let entry = self.panes.entry(app_id.clone()).or_default();
                entry.width = width;
                entry.height = height;
                entry.scale = scale;
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        client.send_configure(surface_id, width, height, scale);
                    }
                }
            }
            CompositorCmd::Focus { app_id, focused } => {
                self.panes.entry(app_id.clone()).or_default().focused = focused;
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        if focused {
                            client.set_keyboard_focus(Some(surface_id));
                        } else if client.keyboard_focus == Some(surface_id) {
                            client.set_keyboard_focus(None);
                        }
                    }
                }
            }
            CompositorCmd::Key {
                app_id,
                evdev_key,
                mods,
                pressed,
            } => {
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        client.send_key(surface_id, evdev_key, mods, pressed, time_ms);
                    }
                }
            }
            CompositorCmd::PointerMotion { app_id, x, y } => {
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        client.send_pointer_motion(surface_id, x, y, time_ms);
                    }
                }
            }
            CompositorCmd::PointerButton {
                app_id,
                button,
                pressed,
            } => {
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        client.send_pointer_button(surface_id, button, pressed, time_ms);
                    }
                }
            }
            CompositorCmd::PointerAxis {
                app_id,
                vertical,
                horizontal,
            } => {
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id) {
                        client.send_pointer_axis(surface_id, vertical, horizontal, time_ms);
                    }
                }
            }
            CompositorCmd::Close { app_id } => {
                self.panes.remove(&app_id);
                for client in &mut self.clients {
                    if let Some(surface_id) = client.surface_id_by_app(&app_id)
                        && let Some(toplevel_id) =
                            client.surfaces.get(&surface_id).and_then(|s| s.toplevel_id)
                    {
                        client.send_msg(toplevel_id, 1, &[], &[]);
                    }
                }
            }
        }
    }

    fn dispatch_one(&mut self, client_idx: usize) -> bool {
        let (obj_id, opcode, body) = {
            let client = &mut self.clients[client_idx];
            if client.recv_buf.len() < 8 {
                return false;
            }
            let obj_id = u32::from_le_bytes(client.recv_buf[0..4].try_into().unwrap());
            let word = u32::from_le_bytes(client.recv_buf[4..8].try_into().unwrap());
            let size = (word >> 16) as usize;
            let opcode = (word & 0xffff) as u16;
            if size < 8 {
                client.alive = false;
                return false;
            }
            if client.recv_buf.len() < size {
                return false;
            }
            let body = client.recv_buf[8..size].to_vec();
            client.recv_buf.drain(..size);
            (obj_id, opcode, body)
        };

        let kind = match self.clients[client_idx].objects.get(&obj_id).copied() {
            Some(k) => k,
            None => return true,
        };
        let mut r = Reader::new(&body);
        let now = self.now_ms();
        let store = &self.store;
        let client = &mut self.clients[client_idx];

        match (kind, opcode) {
            // wl_display
            (ObjKind::Display, 0) => {
                if let Some(cb) = r.u32() {
                    client.objects.insert(cb, ObjKind::Callback);
                    client.send_msg(cb, 0, &now.to_le_bytes(), &[]);
                    client.delete_id(cb);
                }
            }
            (ObjKind::Display, 1) => {
                if let Some(reg) = r.u32() {
                    client.objects.insert(reg, ObjKind::Registry);
                    for (name, iface, version) in GLOBALS {
                        let mut p = Vec::new();
                        p.extend_from_slice(&name.to_le_bytes());
                        put_string(&mut p, iface);
                        p.extend_from_slice(&version.to_le_bytes());
                        client.send_msg(reg, 0, &p, &[]);
                    }
                }
            }

            // wl_registry::bind(name, interface, version, id)
            (ObjKind::Registry, 0) => {
                let (Some(_name), Some(iface), Some(_version), Some(id)) =
                    (r.u32(), r.str(), r.u32(), r.u32())
                else {
                    return true;
                };
                let kind = match iface {
                    "wl_compositor" => ObjKind::Compositor,
                    "wl_subcompositor" => ObjKind::Subcompositor,
                    "wl_shm" => ObjKind::Shm,
                    "xdg_wm_base" => ObjKind::XdgWmBase,
                    "zxdg_decoration_manager_v1" => ObjKind::DecorationManager,
                    "wl_seat" => ObjKind::Seat,
                    "wl_output" => ObjKind::Output,
                    "wl_data_device_manager" => ObjKind::DataDeviceManager,
                    _ => return true,
                };
                client.objects.insert(id, kind);
                match kind {
                    ObjKind::Shm => {
                        client.send_msg(id, 0, &0u32.to_le_bytes(), &[]);
                        client.send_msg(id, 0, &1u32.to_le_bytes(), &[]);
                    }
                    ObjKind::Seat => {
                        client.send_msg(id, 0, &3u32.to_le_bytes(), &[]);
                        let mut name_p = Vec::new();
                        put_string(&mut name_p, "seat0");
                        client.send_msg(id, 1, &name_p, &[]);
                    }
                    ObjKind::Output => {
                        client.outputs.push(id);
                        client.send_output_info(id, self.scale);
                        self.output_ready.store(true, Ordering::Release);
                    }
                    _ => {}
                }
            }

            // wl_compositor
            (ObjKind::Compositor, 0) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::Surface);
                    client.surfaces.insert(
                        id,
                        SurfaceState {
                            scale: 1,
                            ..Default::default()
                        },
                    );
                }
            }
            (ObjKind::Compositor, 1) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::Region);
                }
            }
            (ObjKind::Compositor, 2) => client.delete_id(obj_id),

            // wl_subcompositor
            (ObjKind::Subcompositor, 0) => client.delete_id(obj_id),
            (ObjKind::Subcompositor, 1) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::Subsurface);
                }
            }

            // wl_shm
            (ObjKind::Shm, 0) => {
                if let (Some(id), Some(size)) = (r.u32(), r.i32())
                    && let Some(fd) = client.recv_fds.pop_front()
                    && size >= 0
                {
                    client.objects.insert(id, ObjKind::ShmPool);
                    client.pools.insert(
                        id,
                        ShmPool {
                            file: fd.into(),
                            size: size as usize,
                        },
                    );
                }
            }
            (ObjKind::Shm, 1) => client.delete_id(obj_id),

            // wl_shm_pool
            (ObjKind::ShmPool, 0) => {
                if let (
                    Some(id),
                    Some(offset),
                    Some(width),
                    Some(height),
                    Some(stride),
                    Some(format),
                ) = (r.u32(), r.i32(), r.i32(), r.i32(), r.i32(), r.u32())
                    && offset >= 0
                    && width > 0
                    && height > 0
                    && stride > 0
                {
                    client.objects.insert(id, ObjKind::Buffer);
                    client.buffers.insert(
                        id,
                        ShmBuffer {
                            pool_id: obj_id,
                            offset: offset as usize,
                            width: width as u32,
                            height: height as u32,
                            stride: stride as usize,
                            format,
                        },
                    );
                }
            }
            (ObjKind::ShmPool, 1) => {
                client.pools.remove(&obj_id);
                client.delete_id(obj_id);
            }
            (ObjKind::ShmPool, 2) => {
                if let (Some(size), Some(pool)) = (r.i32(), client.pools.get_mut(&obj_id))
                    && size >= 0
                {
                    pool.size = size as usize;
                }
            }

            // wl_buffer::destroy
            (ObjKind::Buffer, 0) => {
                client.buffers.remove(&obj_id);
                client.delete_id(obj_id);
            }

            // wl_surface
            (ObjKind::Surface, 0) => {
                if client.keyboard_focus == Some(obj_id) {
                    client.keyboard_focus = None;
                }
                if client.pointer_focus == Some(obj_id) {
                    client.pointer_focus = None;
                }
                if let Some(surface) = client.surfaces.remove(&obj_id)
                    && let Some(app_id) = surface.app_id
                {
                    store.apply(SurfaceEvent::Closed { app_id });
                }
                client.delete_id(obj_id);
            }
            (ObjKind::Surface, 1) => {
                if let Some(buffer_id) = r.u32()
                    && let Some(surface) = client.surfaces.get_mut(&obj_id)
                {
                    surface.pending_buffer = (buffer_id != 0).then_some(buffer_id);
                    surface.has_buffer_update = true;
                }
            }
            (ObjKind::Surface, 2) => {
                // damage(x, y, width, height) in logical surface coords
                if let (Some(x), Some(y), Some(w), Some(h)) = (r.i32(), r.i32(), r.i32(), r.i32())
                    && let Some(surface) = client.surfaces.get_mut(&obj_id)
                {
                    surface.pending_damage.push(DamageRect {
                        x,
                        y,
                        w,
                        h,
                        buffer_coords: false,
                    });
                }
            }
            (ObjKind::Surface, 3) => {
                if let Some(cb) = r.u32() {
                    client.objects.insert(cb, ObjKind::Callback);
                    if let Some(surface) = client.surfaces.get_mut(&obj_id) {
                        surface.pending_frame_cbs.push(cb);
                    } else {
                        client.send_msg(cb, 0, &now.to_le_bytes(), &[]);
                        client.delete_id(cb);
                    }
                }
            }
            (ObjKind::Surface, 6) => {
                let (buffer, damage, frame_cbs, app_id, needs_configure, is_cursor) = {
                    let Some(surface) = client.surfaces.get_mut(&obj_id) else {
                        return true;
                    };
                    let buf = if surface.has_buffer_update {
                        surface.has_buffer_update = false;
                        surface.pending_buffer.take()
                    } else {
                        None
                    };
                    let damage = std::mem::take(&mut surface.pending_damage);
                    let cbs = std::mem::take(&mut surface.pending_frame_cbs);
                    let needs_cfg = surface.toplevel_id.is_some() && !surface.configured;
                    (
                        buf,
                        damage,
                        cbs,
                        surface.app_id.clone(),
                        needs_cfg,
                        surface.is_cursor,
                    )
                };
                if needs_configure {
                    let pending = app_id
                        .as_deref()
                        .and_then(|id| self.panes.get(id))
                        .map(|p| (p.width, p.height, p.scale))
                        .unwrap_or((800, 600, self.scale.max(1)));
                    client.send_configure(obj_id, pending.0, pending.1, pending.2);
                }
                if let Some(buffer_id) = buffer {
                    if !is_cursor
                        && let Some(app_id) = app_id
                        && let Some(frame) = client.read_buffer_frame(obj_id, buffer_id, &damage)
                    {
                        store.apply(SurfaceEvent::Frame { app_id, frame });
                    }
                    if client.objects.contains_key(&buffer_id) {
                        client.send_msg(buffer_id, 0, &[], &[]);
                    }
                }
                for cb in frame_cbs {
                    client.send_msg(cb, 0, &now.to_le_bytes(), &[]);
                    client.delete_id(cb);
                }
            }
            (ObjKind::Surface, 8) => {
                if let (Some(scale), Some(surface)) = (r.i32(), client.surfaces.get_mut(&obj_id))
                    && scale > 0
                {
                    surface.scale = scale as u32;
                }
            }
            (ObjKind::Surface, 9) => {
                // damage_buffer(x, y, width, height) in buffer pixel coords
                if let (Some(x), Some(y), Some(w), Some(h)) = (r.i32(), r.i32(), r.i32(), r.i32())
                    && let Some(surface) = client.surfaces.get_mut(&obj_id)
                {
                    surface.pending_damage.push(DamageRect {
                        x,
                        y,
                        w,
                        h,
                        buffer_coords: true,
                    });
                }
            }

            // wl_region / wl_subsurface
            (ObjKind::Region, 0) | (ObjKind::Subsurface, 0) => client.delete_id(obj_id),

            // xdg_wm_base
            (ObjKind::XdgWmBase, 0) => client.delete_id(obj_id),
            (ObjKind::XdgWmBase, 1) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::XdgPositioner);
                }
            }
            (ObjKind::XdgWmBase, 2) => {
                if let (Some(xdg_id), Some(surface_id)) = (r.u32(), r.u32()) {
                    client.objects.insert(xdg_id, ObjKind::XdgSurface);
                    client.xdg_surfaces.insert(xdg_id, surface_id);
                    if let Some(surface) = client.surfaces.get_mut(&surface_id) {
                        surface.xdg_surface_id = Some(xdg_id);
                    }
                }
            }

            // xdg_positioner / xdg_popup
            (ObjKind::XdgPositioner, 0) | (ObjKind::XdgPopup, 0) => client.delete_id(obj_id),

            // xdg_surface
            (ObjKind::XdgSurface, 0) => {
                if let Some(surface_id) = client.xdg_surfaces.remove(&obj_id)
                    && let Some(surface) = client.surfaces.get_mut(&surface_id)
                {
                    surface.xdg_surface_id = None;
                }
                client.delete_id(obj_id);
            }
            (ObjKind::XdgSurface, 1) => {
                if let Some(top_id) = r.u32()
                    && let Some(&surface_id) = client.xdg_surfaces.get(&obj_id)
                {
                    client.objects.insert(top_id, ObjKind::XdgToplevel);
                    client.toplevels.insert(top_id, surface_id);
                    if let Some(surface) = client.surfaces.get_mut(&surface_id) {
                        surface.toplevel_id = Some(top_id);
                    }
                }
            }
            (ObjKind::XdgSurface, 2) => {
                if let Some(popup_id) = r.u32() {
                    client.objects.insert(popup_id, ObjKind::XdgPopup);
                }
            }

            // xdg_toplevel
            (ObjKind::XdgToplevel, 0) => {
                if let Some(surface_id) = client.toplevels.remove(&obj_id)
                    && let Some(surface) = client.surfaces.get_mut(&surface_id)
                {
                    surface.toplevel_id = None;
                }
                client.delete_id(obj_id);
            }
            (ObjKind::XdgToplevel, 2) => {
                if let Some(title) = r.str()
                    && let Some(&surface_id) = client.toplevels.get(&obj_id)
                    && let Some(surface) = client.surfaces.get_mut(&surface_id)
                {
                    surface.title = Some(title.to_owned());
                    if let Some(app_id) = surface.app_id.clone() {
                        store.apply(SurfaceEvent::Title {
                            app_id,
                            title: title.to_owned(),
                        });
                    }
                }
            }
            (ObjKind::XdgToplevel, 3) => {
                if let Some(app_id) = r.str()
                    && let Some(&surface_id) = client.toplevels.get(&obj_id)
                {
                    if let Some(surface) = client.surfaces.get_mut(&surface_id) {
                        surface.app_id = Some(app_id.to_owned());
                        if let Some(out) = client.outputs.first().copied() {
                            client.send_msg(surface_id, 0, &out.to_le_bytes(), &[]);
                        }
                    }
                    if self.panes.get(app_id).is_some_and(|p| p.focused) {
                        client.set_keyboard_focus(Some(surface_id));
                    }
                }
            }

            // zxdg_decoration_manager_v1
            (ObjKind::DecorationManager, 0) => client.delete_id(obj_id),
            (ObjKind::DecorationManager, 1) => {
                if let (Some(deco_id), Some(top_id)) = (r.u32(), r.u32()) {
                    client.objects.insert(deco_id, ObjKind::ToplevelDecoration);
                    if let Some(&surface_id) = client.toplevels.get(&top_id) {
                        client.decorations.insert(deco_id, surface_id);
                        if let Some(surface) = client.surfaces.get_mut(&surface_id) {
                            surface.decoration_id = Some(deco_id);
                        }
                        client.send_msg(deco_id, 0, &2u32.to_le_bytes(), &[]);
                        if let Some(surface) = client.surfaces.get_mut(&surface_id) {
                            surface.decoration_configured = true;
                        }
                    }
                }
            }
            (ObjKind::ToplevelDecoration, 0) => {
                if let Some(surface_id) = client.decorations.remove(&obj_id)
                    && let Some(surface) = client.surfaces.get_mut(&surface_id)
                {
                    surface.decoration_id = None;
                }
                client.delete_id(obj_id);
            }
            (ObjKind::ToplevelDecoration, 1) | (ObjKind::ToplevelDecoration, 2) => {
                client.send_msg(obj_id, 0, &2u32.to_le_bytes(), &[]);
            }

            // wl_seat
            (ObjKind::Seat, 0) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::Pointer);
                    client.pointers.push(id);
                }
            }
            (ObjKind::Seat, 1) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::Keyboard);
                    client.keyboards.push(id);
                    client.send_keymap(id, &self.keymap_path);
                    if let Some(surface_id) = client.keyboard_focus {
                        let serial = client.serial();
                        let mut payload = Vec::with_capacity(12);
                        payload.extend_from_slice(&serial.to_le_bytes());
                        payload.extend_from_slice(&surface_id.to_le_bytes());
                        payload.extend_from_slice(&0u32.to_le_bytes());
                        client.send_msg(id, 1, &payload, &[]);
                    }
                }
            }
            (ObjKind::Seat, 2) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::Touch);
                }
            }
            (ObjKind::Seat, 3) => client.delete_id(obj_id),

            // wl_pointer
            (ObjKind::Pointer, 0) => {
                if let (Some(_serial), Some(surface_id)) = (r.u32(), r.u32())
                    && surface_id != 0
                    && let Some(surface) = client.surfaces.get_mut(&surface_id)
                {
                    surface.is_cursor = true;
                }
            }
            (ObjKind::Pointer, 1) => {
                client.pointers.retain(|&id| id != obj_id);
                client.delete_id(obj_id);
            }

            // wl_keyboard / wl_touch / wl_output
            (ObjKind::Keyboard, 0) => {
                client.keyboards.retain(|&id| id != obj_id);
                client.delete_id(obj_id);
            }
            (ObjKind::Touch, 0) => client.delete_id(obj_id),
            (ObjKind::Output, 0) => {
                client.outputs.retain(|&id| id != obj_id);
                client.delete_id(obj_id);
            }

            // wl_data_device_manager / data_source / data_device
            (ObjKind::DataDeviceManager, 0) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::DataSource);
                    client.data_sources.insert(id, Vec::new());
                }
            }
            (ObjKind::DataDeviceManager, 1) => {
                if let Some(id) = r.u32() {
                    client.objects.insert(id, ObjKind::DataDevice);
                }
            }
            (ObjKind::DataDeviceManager, 2) | (ObjKind::DataDevice, 2) => {
                client.delete_id(obj_id);
            }
            (ObjKind::DataSource, 0) => {
                if let Some(mime) = r.str() {
                    client
                        .data_sources
                        .entry(obj_id)
                        .or_default()
                        .push(mime.to_owned());
                }
            }
            (ObjKind::DataSource, 1) => {
                client.data_sources.remove(&obj_id);
                if client
                    .selection_source
                    .as_ref()
                    .is_some_and(|(id, _)| *id == obj_id)
                    && let Some((_, old_app_id)) = client.selection_source.take()
                {
                    store.clear_selection(&old_app_id);
                }
                client.delete_id(obj_id);
            }
            (ObjKind::DataDevice, 1) => {
                let (Some(source_id), Some(_serial)) = (r.u32(), r.u32()) else {
                    return true;
                };
                let target_app_id = client
                    .pointer_focus
                    .or(client.keyboard_focus)
                    .and_then(|sid| client.surfaces.get(&sid))
                    .and_then(|s| s.app_id.clone());
                if let Some((old_id, old_app_id)) = client.selection_source.take()
                    && old_id != source_id
                {
                    if client.objects.contains_key(&old_id) {
                        client.send_msg(old_id, 2, &[], &[]);
                    }
                    if source_id == 0 || target_app_id.as_deref() != Some(old_app_id.as_str()) {
                        store.clear_selection(&old_app_id);
                    }
                }
                if source_id == 0 {
                    if let Some(app_id) = target_app_id {
                        store.clear_selection(&app_id);
                    }
                } else if let Some(app_id) = target_app_id {
                    let mime = client
                        .data_sources
                        .get(&source_id)
                        .and_then(|mimes| pick_text_mime(mimes));
                    match (mime, std::io::pipe()) {
                        (Some(mime), Ok((reader, writer))) => {
                            client.selection_source = Some((source_id, app_id.clone()));
                            let seq = store.begin_selection(&app_id);
                            let mut payload = Vec::new();
                            put_string(&mut payload, &mime);
                            let write_fd: OwnedFd = writer.into();
                            client.send_msg(source_id, 1, &payload, &[write_fd]);
                            let store = store.clone();
                            let _ = thread::Builder::new()
                                .name("rexia-foot-selection".into())
                                .spawn(move || {
                                    read_selection_pipe(reader, store, app_id, seq);
                                });
                        }
                        _ => {
                            store.clear_selection(&app_id);
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }
}

const GLOBALS: &[(u32, &str, u32)] = &[
    (1, "wl_compositor", 4),
    (2, "wl_subcompositor", 1),
    (3, "wl_shm", 1),
    (4, "xdg_wm_base", 2),
    (5, "zxdg_decoration_manager_v1", 1),
    (6, "wl_seat", 5),
    (7, "wl_output", 2),
    (8, "wl_data_device_manager", 3),
];

fn pick_text_mime(mimes: &[String]) -> Option<String> {
    for preferred in [
        "text/plain;charset=utf-8",
        "text/plain",
        "UTF8_STRING",
        "TEXT",
    ] {
        if let Some(found) = mimes.iter().find(|m| m.eq_ignore_ascii_case(preferred)) {
            return Some(found.clone());
        }
    }
    mimes.iter().find(|m| m.starts_with("text/")).cloned()
}

fn read_selection_pipe(
    reader: std::io::PipeReader,
    store: Arc<PaneSurfaceStore>,
    app_id: String,
    seq: u64,
) {
    use std::io::Read;
    let mut bytes = Vec::new();
    let res = reader
        .take(MAX_SELECTION_BYTES as u64)
        .read_to_end(&mut bytes);
    let text = res
        .ok()
        .filter(|_| !bytes.is_empty())
        .map(|_| String::from_utf8_lossy(&bytes).into_owned());
    store.finish_selection(&app_id, seq, text);
}

fn put_string(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = (bytes.len() + 1) as u32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    out.push(0);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn wl_fixed(value: f64) -> i32 {
    (value * 256.0).round() as i32
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.data.get(self.at..self.at + 4)?;
        self.at += 4;
        Some(u32::from_le_bytes(bytes.try_into().unwrap()))
    }

    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|v| v as i32)
    }

    fn str(&mut self) -> Option<&'a str> {
        let len = self.u32()? as usize;
        if len == 0 {
            return Some("");
        }
        let padded = (len + 3) & !3;
        let bytes = self.data.get(self.at..self.at + len)?;
        self.at = self.at.checked_add(padded)?;
        std::str::from_utf8(bytes.strip_suffix(&[0]).unwrap_or(bytes)).ok()
    }
}
