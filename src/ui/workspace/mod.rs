//! The main window: a sidebar of hosts, sessions and tabs along any edge, and the active
//! tab's panes laid out exactly as the server arranges them.
mod actions;
pub mod agents;
mod attention;
pub mod autobalance;
pub mod close_guard;
pub mod context_menu;
mod cursor_shaders;
mod developer;
pub mod dragging;
mod edge_glow;
mod extras;
mod filter;
mod floating_layout;
mod forwards;
pub mod gestures;
mod header_reveal;
mod highlight;
mod host_icons;
mod host_spaces;
pub mod hover_card;
mod layer_resize;
pub mod links;
mod minimized;
pub mod motion;
mod mute;
pub mod onboarding;
mod overlay;
pub mod palette_host;
mod preferences;
mod presentation;
pub mod quick_look;
pub mod remote;
mod resize_glow;
mod reveal;
mod script_prompt;
mod segmented;
pub mod server_status;
pub mod sessions;
pub mod settings_search;
pub mod shortcuts_page;
mod sidebar;
mod sidebar_tree;
mod sidebar_view;
mod sidebar_views;
pub mod sidebar_width;
mod ssh;
pub mod ssh_questions;
pub mod status_motion;
pub mod tab_hints;
pub mod tab_icons;
mod tab_strip;
pub mod tailscale_notes;
mod themes_page;
pub mod updates;
pub mod uploads;
mod windows;
mod workspaces;

use super::{
    components::{SMALL_ICON_BUTTON_WIDTH, dot, small_icon_button},
    fonts::{self, TerminalFont},
    icons::icon,
    terminal::{FrameChrome, PaneEvent, TerminalPane},
    theme::Theme,
    titles,
};
use crate::{
    keymap::{self, Keymap},
    noctalia,
    rex::{
        activity::ProgramState,
        client::Identity,
        endpoint::Endpoint,
        host::{HostCommand, HostHandle, HostModel},
        view::{self, Rect},
    },
    settings::{
        FadeInactive, FontSmoothing, HighlightAnimation, HostConfig, PaneHeaders, PaneStyle,
        Settings, SidebarEdge, SidebarView,
    },
};
pub use actions::{Outcome, Target};
use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Context, DispatchPhase, Entity, FocusHandle,
    Focusable, Hsla, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString,
    Task, TextRenderingMode, Window, canvas, div, prelude::*, px, relative,
};
pub use overlay::{Confirm, ListKind, RenameTarget};
pub use preferences::Section as SettingsSection;
use resize_glow::Grip;
use status_motion::{StatusClock, StatusMotion};

/// Settings that apply to the whole process: the startup command, generated titles and
/// font smoothing.
fn apply_global_settings(settings: &Settings, cx: &mut App) {
    crate::rex::install::choose(settings.rex_location.clone());
    let command = crate::rex::host::split_command(&settings.terminal.startup_command);
    crate::rex::host::set_startup_command(Some(command));
    crate::ui::titles::set_prefer_generated(settings.terminal.prefer_generated_titles);
    let mode = text_rendering_mode(settings.terminal.font_smoothing);
    if cx.text_rendering_mode() != mode {
        cx.set_text_rendering_mode(mode);
        cx.refresh_windows();
    }
}

fn text_rendering_mode(smoothing: FontSmoothing) -> TextRenderingMode {
    match smoothing {
        FontSmoothing::Grayscale => TextRenderingMode::Grayscale,
        FontSmoothing::Subpixel => TextRenderingMode::Subpixel,
    }
}
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

pub struct HostEntry {
    pub config: HostConfig,
    pub handle: HostHandle,
    /// The host's ID in the home server's host list, for hosts that come from it.
    pub server_id: Option<String>,
    _wake: Task<()>,
    _frames: Task<()>,
}

/// Start a host worker and the tasks that redraw the workspace when it changes, and only
/// a pane when just its terminal drew.
fn spawn_host(
    config: HostConfig,
    identity: &Identity,
    preferred: Option<String>,
    visible: bool,
    shortcuts: &super::actions::Shortcuts,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> HostEntry {
    let handle = HostHandle::spawn(endpoint_for(&config), identity.clone(), preferred);
    handle.send(HostCommand::TerminalTheme(Some(
        Theme::get(cx).terminal_theme(),
    )));
    handle.send(HostCommand::Visible(visible));
    handle.send(HostCommand::Keymap(super::actions::keymap_request(
        shortcuts,
    )));
    let wake = handle.wake.clone();
    let task = cx.spawn_in(window, async move |this, cx| {
        while wake.recv_async().await.is_ok() {
            if this
                .update_in(cx, |ws, window, cx| ws.sync(window, cx))
                .is_err()
            {
                break;
            }
        }
    });
    let frames = handle.frames.clone();
    let frame_task = cx.spawn(async move |this, cx| {
        loop {
            let blocks = frames.next().await;
            if this
                .update(cx, |ws, cx| ws.sync_frames(blocks, cx))
                .is_err()
            {
                break;
            }
        }
    });
    HostEntry {
        config,
        handle,
        server_id: None,
        _wake: task,
        _frames: frame_task,
    }
}

enum Drag {
    Divider {
        session: String,
        divider: view::Divider,
        limits: floating_layout::Limits,
        sent: Option<Instant>,
        original_ratio: f64,
    },
    Layer {
        session: String,
        layer_id: String,
        start: Point<Pixels>,
        origin: Rect,
        bounds: Rect,
        /// Its edges are moving, rather than all of it.
        resize: Option<layer_resize::Resize>,
    },
}

pub struct Workspace {
    pub settings: Settings,
    settings_path: Option<PathBuf>,
    pub state: crate::settings::State,
    state_path: Option<PathBuf>,
    pub hosts: Vec<HostEntry>,
    pub active: usize,
    panes: HashMap<String, Entity<TerminalPane>>,
    /// What the workspace last saw of each pane's frame.
    pane_chrome: HashMap<String, FrameChrome>,
    /// The sidebar's contents, cached between frames, and where its elements last drew.
    sidebar_view: Entity<sidebar_view::SidebarView>,
    sidebar_bounds: sidebar_view::SidebarBounds,
    /// Panes with new frames held back while the window is in the background, when they
    /// were last shown, and the timer that shows them.
    held_frames: HashSet<String>,
    frames_shown: Option<Instant>,
    frame_flush: Option<Task<()>>,
    font: TerminalFont,
    focus: FocusHandle,
    /// The pane area in window coordinates, from the last paint.
    area: Bounds<Pixels>,
    /// Where the notice was drawn, from the last paint.
    notice_area: Option<Bounds<Pixels>>,
    /// Where tabs and pane headers were last drawn, by `tab:ID`, `side-tab:ID` and
    /// `header:BLOCK`.
    element_bounds: HashMap<String, Bounds<Pixels>>,
    /// The previous frame's, read while this frame's are being recorded.
    drawn_bounds: HashMap<String, Bounds<Pixels>>,
    /// The tab each pane was last seen in, by host and block, for sessions whose layout
    /// isn't loaded now.
    known_tabs: HashMap<(usize, String), String>,
    /// Sessions whose layout is being fetched to learn their panes' tabs.
    fetching_tabs: HashSet<(usize, String)>,
    /// A tab or pane pressed for dragging, and the drag once it moves.
    moving: Option<dragging::Moving>,
    session_preview: Option<dragging::SessionPreview>,
    /// Offer another cross-session drop only after the last one has settled focus and fallback.
    tab_transfer_pending: bool,
    sidebar_drag_consumed: bool,
    /// The sidebar's edge while it's dragged, and the width it's being dragged to.
    sidebar_resizing: Option<sidebar_width::Resizing>,
    /// Change Shortcut came from the Shortcuts page, so it goes back there after.
    shortcut_return: bool,
    /// The tab a click started on, if it was already selected then.
    tab_selected_at_press: Option<String>,
    /// Holding the Go to Tab modifier: the wait before the hints show, and whether they do.
    tab_hint_wait: Option<Task<()>>,
    tab_hints_shown: bool,
    tab_hint_generation: u64,
    /// Each host's Tailscale as rexia last saw it, for its notifications.
    tailscale_seen: HashMap<usize, tailscale_notes::Seen>,
    /// The pane focus follows mouse asked the server to focus, until it answers.
    hover_asked: Option<String>,
    /// The terminal font family's faces, read from fontconfig when the family changes.
    font_faces: Option<(String, Vec<fonts::Face>)>,
    sidebar_drag_width: Option<f32>,
    reveal: reveal::Reveal,
    highlight: highlight::Track,
    swipe: gestures::SwipeTracker,
    workspaces: workspaces::Workspaces,
    space_slide: Option<host_spaces::SpaceSlide>,
    spaces_scroll: gpui::ScrollHandle,
    /// Each tab's tiled panes as autobalance last saw them, and the dividers people placed.
    tiled_seen: HashMap<String, Vec<String>>,
    pinned_splits: HashSet<String>,
    /// Files going to terminals on other machines, and how the last one ended.
    uploads: Vec<uploads::Upload>,
    next_upload: u64,
    last_upload: Option<Result<(), String>>,
    /// The terminal's right-click menu, while it's open.
    context_menu: Option<Box<context_menu::ContextMenu>>,
    /// ssh's questions waiting for another dialog to close.
    ssh_questions: std::collections::VecDeque<crate::rex::askpass::Question>,
    ssh_open: Option<Box<ssh_questions::SshQuestion>>,
    /// The bus GNOME's previewer is on, if not the session bus, and what Quick Look showed.
    preview_bus: Option<String>,
    quick_looks: Vec<quick_look::Shown>,
    download_directory: Option<std::path::PathBuf>,
    preview_generation: u64,
    preview_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    quick_preview: Option<quick_look::Preview>,
    pending_settings_link: Option<String>,
    /// Onboarding walkthroughs' steps as the server last answered rexia, by block, and
    /// the blocks already asked.
    onboarding: HashMap<String, (u64, String)>,
    onboarding_asked: std::collections::HashSet<String>,
    /// Why the last origin pattern wasn't added.
    origin_error: Option<String>,
    /// The chosen rex's check: which location, and what was found.
    rex_check: Option<(
        Option<PathBuf>,
        Result<crate::rex::install::Installation, String>,
    )>,
    motion: motion::Motion,
    agents: agents::AgentsState,
    shader_preview: cursor_shaders::ShaderPreview,
    focus_trails: std::rc::Rc<std::cell::RefCell<crate::ui::cursor_trail::FocusTrails>>,
    /// The chosen SSH agent's status in words, and the socket it describes.
    ssh_agent_status: ssh::AgentStatus,
    server_report: server_status::ServerReportState,
    /// The last Tailscale call's error, the call under way, and whether turning it on
    /// lets tailnet members in.
    tailscale_error: Option<String>,
    tailscale_busy: Option<&'static str>,
    tailscale_members: bool,
    pinch: gestures::PinchTracker,
    swipes: usize,
    /// Whether the window had the desktop's focus at the last draw.
    window_active: bool,
    status_clock: StatusClock,
    drag: Option<Drag>,
    /// The block this client last focused for the server's focused block.
    focused: Option<String>,
    presented_tab: Option<presentation::Tab>,
    pending_tab: Option<presentation::Pending>,
    /// Sessions whose tabs this window asked for, by host and session ID.
    loaded_sessions: HashSet<(String, String)>,
    host_filter_open: bool,
    views_menu_open: bool,
    /// The Settings choice whose menu is open, by its row's ID.
    settings_choice: Option<&'static str>,
    /// The Settings slider being dragged.
    slider_drag: Option<preferences::SliderDrag>,
    /// A host being dragged in Settings: where it was, and where it would drop.
    host_drag: Option<(usize, usize)>,
    sessions_scroll: gpui::ScrollHandle,
    /// The minimized windows' chips the pointer has been over, by layer.
    chip_hovers: HashMap<String, motion::HoverFade>,
    /// The resizable edges the pointer has been on.
    grip_hovers: HashMap<resize_glow::Grip, resize_glow::GripHover>,
    /// A floating window's bounds on their way to the server.
    pending_bounds: Option<layer_resize::PendingBounds>,
    sidebar_scroll_target: Option<String>,
    sidebar_scroll_pending: bool,
    /// Git branches by directory, with when each was read, for sessions' subtitles.
    branches: RefCell<HashMap<String, (Instant, Option<String>)>>,
    pub notice: Option<String>,
    collapsed_notice: Option<String>,
    /// Dismisses the notice it was started for once it has been up long enough.
    notice_timer: Option<(String, Task<()>)>,
    notice_hovered: bool,
    forwards: forwards::Forwards,
    new_window_session: Option<(String, Option<String>)>,
    /// The active host's keymap, and the reply it came from.
    keymap: Keymap,
    keymap_source: Option<std::sync::Arc<Value>>,
    /// Active key modes, innermost last.
    modes: Vec<String>,
    /// Keys typed so far of a sequence, each as its spellings.
    pending: Vec<Vec<String>>,
    overlay: Option<overlay::Overlay>,
    find: Option<overlay::FindBar>,
    filter: filter::TabFilter,
    identity: Identity,
    /// How Toggle Visibility hides the window.
    hide_window: std::rc::Rc<dyn Fn(&mut Window)>,
    /// Opens links on the desktop; tests swap it for a recorder.
    link_opener: links::LinkOpener,
    /// The window this workspace fills, to tell it from rexia's other windows.
    window_handle: Option<gpui::AnyWindowHandle>,
    /// Preferences changed since other windows last heard.
    settings_changed: std::cell::Cell<bool>,
    /// Local state changed since other windows last heard.
    state_changed: std::cell::Cell<bool>,
    tracker: crate::ui::activity::Tracker,
    notifier: Option<crate::notify::Notifier>,
    _tasks: Vec<Task<()>>,
    _watcher: Option<noctalia::Watcher>,
    _shortcuts_watcher: Option<::notify::RecommendedWatcher>,
}

fn endpoint_for(config: &HostConfig) -> Endpoint {
    if config.is_local() {
        Endpoint::local()
    } else {
        Endpoint::parse(&config.endpoint).unwrap_or_else(|_| Endpoint::local())
    }
}

pub fn terminal_font(settings: &Settings) -> TerminalFont {
    let mut font = fonts::default_terminal_font();
    if let Some(family) = settings
        .terminal
        .font_family
        .clone()
        .filter(|f| !f.trim().is_empty())
    {
        font.family = family;
    }
    if let Some(size) = settings.terminal.font_size {
        font.size = size.clamp(6., 72.);
    }
    font.line_height = settings.terminal.line_height.clamp(0.8, 2.0);
    if let Some(weight) = settings.terminal.font_weight {
        font.weight = f32::from(weight).clamp(100., 900.);
    }
    let terminal = &settings.terminal;
    font.spacing = terminal.character_spacing.clamp(-4., 16.);
    font.ligatures = terminal.ligatures;
    font.bold = terminal.text_styles.bold();
    font.italic = terminal.text_styles.italic();
    font.fallbacks = terminal
        .fallback_fonts
        .iter()
        .map(|f| f.trim().to_owned())
        .filter(|f| !f.is_empty())
        .collect();
    font
}

impl Workspace {
    pub fn new(
        settings: Settings,
        settings_path: Option<PathBuf>,
        state: crate::settings::State,
        state_path: Option<PathBuf>,
        watch_theme: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // ssh:// hosts below connect with the chosen agent.
        crate::rex::ssh_agent::choose(settings.ssh_agent.clone());
        apply_global_settings(&settings, cx);
        let identity = Identity {
            label: Some(crate::settings::client_name(
                settings.client_label.as_deref(),
            )),
            ..Default::default()
        };
        let active = state
            .last_host
            .as_ref()
            .and_then(|id| settings.hosts.iter().position(|h| &h.id == id))
            .unwrap_or(0);
        let mut tasks = vec![Self::listen_for_ssh_questions(window, cx)];
        let shortcuts_watcher = settings_path.as_ref().and_then(|path| {
            let (watcher, task) = Self::watch_shortcuts(path.clone(), cx)?;
            tasks.push(task);
            Some(watcher)
        });
        let workspaces = workspaces::Workspaces::new(&state, window, cx);
        let hosts: Vec<HostEntry> = settings
            .hosts
            .iter()
            .enumerate()
            .map(|(index, config)| {
                let preferred = (index == active)
                    .then(|| state.last_session.clone())
                    .flatten();
                let entry = spawn_host(
                    config.clone(),
                    &identity,
                    preferred,
                    index == active && workspaces.open().is_none(),
                    &settings.shortcuts,
                    window,
                    cx,
                );
                entry.handle.send(HostCommand::DefaultCursor(Some(
                    settings.terminal.cursor_style,
                )));
                entry
            })
            .collect();

        updates::Updater::observe(cx);

        let watcher = if watch_theme {
            let (themes, received) = flume::unbounded();
            let current = noctalia::load();
            let watcher = noctalia::watch(&current, move |theme| {
                let _ = themes.send(theme);
            })
            .ok();
            tasks.push(cx.spawn(async move |this, cx| {
                while let Ok(noctalia) = received.recv_async().await {
                    let applied = this.update(cx, |ws, cx| ws.apply_noctalia(noctalia, cx));
                    if applied.is_err() {
                        break;
                    }
                }
            }));
            watcher
        } else {
            None
        };

        // A window coming to the front shows what it held back at once. This runs outside
        // a draw: views notified during one replay their cache until something else redraws.
        cx.observe_window_activation(window, |ws, window, cx| {
            ws.window_active = window.is_window_active();
            if ws.window_active && !ws.held_frames.is_empty() {
                ws.frame_flush = None;
                let held = std::mem::take(&mut ws.held_frames);
                ws.show_frames(held, cx);
            }
        })
        .detach();

        let filter = filter::TabFilter::new(window, cx);
        let workspace = cx.entity();
        let sidebar_view = cx.new(|cx| sidebar_view::SidebarView::new(&workspace, cx));
        let fallback = super::actions::fallback_keymap(&settings.shortcuts);
        let font_faces = {
            let family = terminal_font(&settings).family;
            let faces = fonts::faces(&family);
            Some((family, faces))
        };
        Self {
            font: terminal_font(&settings),
            settings,
            settings_path,
            state,
            state_path,
            hosts,
            active,
            panes: HashMap::new(),
            pane_chrome: HashMap::new(),
            sidebar_view,
            sidebar_bounds: Default::default(),
            held_frames: HashSet::new(),
            frames_shown: None,
            frame_flush: None,
            focus: cx.focus_handle(),
            area: Bounds::default(),
            notice_area: None,
            element_bounds: HashMap::new(),
            drawn_bounds: HashMap::new(),
            known_tabs: HashMap::new(),
            fetching_tabs: HashSet::new(),
            moving: None,
            session_preview: None,
            tab_transfer_pending: false,
            sidebar_drag_consumed: false,
            sidebar_resizing: None,
            shortcut_return: false,
            tab_selected_at_press: None,
            tab_hint_wait: None,
            tab_hints_shown: false,
            tab_hint_generation: 0,
            tailscale_seen: HashMap::new(),
            hover_asked: None,
            font_faces,
            sidebar_drag_width: None,
            reveal: Default::default(),
            highlight: Default::default(),
            swipe: Default::default(),
            workspaces,
            space_slide: None,
            spaces_scroll: Default::default(),
            tiled_seen: HashMap::new(),
            pinned_splits: HashSet::new(),
            uploads: Vec::new(),
            next_upload: 0,
            last_upload: None,
            context_menu: None,
            ssh_questions: Default::default(),
            ssh_open: None,
            preview_bus: None,
            quick_looks: Vec::new(),
            download_directory: None,
            preview_generation: 0,
            preview_cancel: None,
            quick_preview: None,
            pending_settings_link: None,
            onboarding: HashMap::new(),
            onboarding_asked: Default::default(),
            origin_error: None,
            rex_check: None,
            motion: Default::default(),
            agents: Default::default(),
            shader_preview: Default::default(),
            focus_trails: Default::default(),
            ssh_agent_status: Default::default(),
            server_report: Default::default(),
            tailscale_error: None,
            tailscale_busy: None,
            tailscale_members: false,
            pinch: Default::default(),
            swipes: 0,
            window_active: true,
            status_clock: StatusClock::default(),
            drag: None,
            focused: None,
            presented_tab: None,
            pending_tab: None,
            loaded_sessions: HashSet::new(),
            host_filter_open: false,
            views_menu_open: false,
            settings_choice: None,
            slider_drag: None,
            host_drag: None,
            sessions_scroll: gpui::ScrollHandle::new(),
            chip_hovers: HashMap::new(),
            grip_hovers: HashMap::new(),
            pending_bounds: None,
            sidebar_scroll_target: None,
            sidebar_scroll_pending: false,
            branches: RefCell::default(),
            notice: None,
            collapsed_notice: None,
            notice_timer: None,
            notice_hovered: false,
            forwards: forwards::Forwards::default(),
            new_window_session: None,
            keymap: fallback,
            keymap_source: None,
            modes: Vec::new(),
            pending: Vec::new(),
            overlay: None,
            find: None,
            filter,
            identity,
            hide_window: std::rc::Rc::new(|window: &mut Window| window.minimize_window()),
            link_opener: std::rc::Rc::new(|link: &str, cx: &mut gpui::App| cx.open_url(link)),
            window_handle: Some(window.window_handle()),
            settings_changed: std::cell::Cell::new(false),
            state_changed: std::cell::Cell::new(false),
            tracker: Default::default(),
            notifier: None,
            _tasks: tasks,
            _watcher: watcher,
            _shortcuts_watcher: shortcuts_watcher,
        }
    }

    /// The host whose server keeps the host list: this machine's, else the first.
    pub fn home(&self) -> usize {
        // This computer's server; without one, the first host rexia was set up with, not
        // one the home server listed (the user can move those above it).
        self.hosts
            .iter()
            .position(|h| h.config.is_local())
            .or_else(|| self.hosts.iter().position(|h| h.server_id.is_none()))
            .unwrap_or(0)
    }

    /// Show the remote hosts saved on the home server, as every Rex client does.
    fn reconcile_hosts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let home = &self.hosts[self.home()];
        // A socket on this computer is trusted as this computer: its files and startup
        // command. Only this computer's server may list one.
        let home_is_local = home.handle.endpoint.is_local();
        let listed = home.handle.snapshot().hosts;
        let listed: Vec<(String, String, String)> = listed
            .iter()
            .filter_map(|h| {
                let id = h["id"].as_str()?.to_owned();
                let label = h["label"].as_str()?.to_owned();
                let endpoint = h["endpoints"].as_array()?.first()?.as_str()?.to_owned();
                let local =
                    crate::rex::endpoint::Endpoint::parse(&endpoint).map_or(true, |e| e.is_local());
                (home_is_local || !local).then_some((id, label, endpoint))
            })
            .collect();
        let active_id = self.hosts[self.active].config.id.clone();
        let before = self.hosts.len();
        // A host whose address changed connects anew, so its old connection goes.
        self.hosts.retain(|h| {
            h.server_id.as_ref().is_none_or(|id| {
                listed
                    .iter()
                    .any(|(listed, _, endpoint)| listed == id && *endpoint == h.config.endpoint)
            })
        });
        for (id, label, endpoint) in listed {
            if let Some(host) = self
                .hosts
                .iter_mut()
                .find(|h| h.server_id.as_ref() == Some(&id))
            {
                host.config.label = label;
                continue;
            }
            let config = HostConfig {
                id: id.clone(),
                label,
                endpoint,
            };
            let mut entry = spawn_host(
                config,
                &self.identity,
                None,
                false,
                &self.settings.shortcuts,
                window,
                cx,
            );
            entry.handle.send(HostCommand::DefaultCursor(Some(
                self.settings.terminal.cursor_style,
            )));
            entry.server_id = Some(id);
            self.hosts.push(entry);
        }
        self.order_hosts();
        if self.hosts.len() != before
            || self
                .hosts
                .get(self.active)
                .is_none_or(|h| h.config.id != active_id)
        {
            self.active = self
                .hosts
                .iter()
                .position(|h| h.config.id == active_id)
                .unwrap_or_else(|| self.home());
            self.hosts[self.active]
                .handle
                .send(HostCommand::Visible(!self.workspace_open()));
        }
    }

    /// Take a new Noctalia theme, such as a switch to light mode, with the chosen themes.
    pub fn apply_noctalia(&mut self, noctalia: noctalia::NoctaliaTheme, cx: &mut Context<Self>) {
        let theme = Theme::resolve(&noctalia, &self.settings.themes);
        self.apply_theme(theme, cx);
    }

    /// Restyle every window with `theme`, and send its terminal colors to the hosts.
    fn apply_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if *Theme::get(cx) == theme {
            return;
        }
        let terminal = theme.terminal_theme();
        for host in &self.hosts {
            host.handle
                .send(HostCommand::TerminalTheme(Some(terminal.clone())));
        }
        cx.set_global(theme);
        cx.refresh_windows();
    }

    /// The hosts' labels, in the order the sidebar and Settings list them.
    pub fn host_labels(&self) -> Vec<String> {
        self.hosts.iter().map(|h| h.config.label.clone()).collect()
    }

    /// The host on screen: the active one, or the client's own while a workspace shows.
    pub fn host(&self) -> &HostEntry {
        self.workspaces.host().unwrap_or(self.session_host())
    }

    /// The active host, whose sessions are on screen or were before a workspace.
    pub(super) fn session_host(&self) -> &HostEntry {
        &self.hosts[self.active]
    }

    pub fn model(&self) -> HostModel {
        self.host().handle.snapshot()
    }

    fn save_settings(&self) {
        self.settings_changed.set(true);
        if let Some(path) = &self.settings_path
            && let Err(error) = self.settings.save(path)
        {
            eprintln!("rexia: couldn't save settings: {error:#}");
        }
    }

    fn save_state(&self) {
        self.state_changed.set(true);
        if let Some(path) = &self.state_path
            && let Err(error) = self.state.save(path)
        {
            eprintln!("rexia: couldn't save state: {error:#}");
        }
    }

    /// Bring panes in line with the active host's model after it changed.
    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_hosts(window, cx);
        self.prune_forwards();
        self.refresh_keymap();
        self.handle_performs(window, cx);
        self.sync_script_prompt(window, cx);
        self.fetch_unknown_tabs(cx);
        self.load_expanded_sessions();
        self.process_activity(window);
        self.check_tailscale();
        self.compose_workspaces();
        self.refresh_add_pane(cx);
        self.autobalance();
        let model = self.model();
        if self.restore_previous_session_after_last_tab(&model, window, cx) {
            return;
        }
        if let Some(id) = &model.selected {
            self.loaded_sessions
                .insert((self.host().config.id.clone(), id.clone()));
        }
        for host in self.hosts_on_screen() {
            let mut model = self.hosts[host].handle.model.lock().expect("host model");
            if let Some(message) = model.notices.last().cloned() {
                self.notice = Some(message);
                model.notices.clear();
            }
        }
        // Onboarding walkthroughs are drawn by rexia, not streamed as terminals.
        let session_id = model.selected.clone().unwrap_or_default();
        let mut walkthroughs = Vec::new();
        let visible: Vec<(String, String)> = model
            .view()
            .and_then(view::View::active_window)
            .map(|w| {
                w.panes()
                    .into_iter()
                    .filter(|p| {
                        let walkthrough =
                            w.block(&p.block_id).is_some_and(onboarding::is_onboarding);
                        if walkthrough {
                            walkthroughs.push(p.block_id.clone());
                        }
                        !walkthrough
                    })
                    .filter_map(|p| {
                        if !self.workspace_open() {
                            return Some((session_id.clone(), p.block_id));
                        }
                        // A host that's away has nothing to stream yet.
                        let streaming = model.panes.contains_key(&p.block_id);
                        streaming.then(|| (self.pane_home(&p.block_id).1, p.block_id))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for block in walkthroughs {
            self.fetch_onboarding(&session_id, &block, cx);
        }
        if let Some(block) = self
            .focused
            .as_ref()
            .filter(|id| !model.panes.contains_key(*id))
        {
            // Preserve workspace shortcuts when a tab closes before its successor can draw.
            if self
                .panes
                .get(block)
                .is_some_and(|pane| pane.read(cx).has_focus(window))
            {
                window.focus(&self.focus, cx);
            }
            self.focused = None;
        }
        // Keep the GPUI terminal entities for tabs we've shown. A switch then
        // reuses focus, sizing and drawing state rather than creating new panes.
        self.panes
            .retain(|block, _| model.panes.contains_key(block));
        let panes = &self.panes;
        self.pane_chrome
            .retain(|block, _| panes.contains_key(block));
        let copy_on_select = self.settings.terminal.copy_on_select;
        let force_cursor = self
            .settings
            .terminal
            .force_cursor_style
            .then_some(self.settings.terminal.cursor_style);
        let blink = self.settings.terminal.blink_interval();
        let padding_fill = self.settings.terminal.padding_fill;
        let smooth_scrolling = self.settings.terminal.smooth_scrolling;
        let inertial_scrolling = self.settings.terminal.inertial_scrolling;
        let smooth_resizing = self.settings.terminal.smooth_resizing;
        let anchor = self.settings.terminal.anchor;
        let provider = self.settings.terminal.provider;
        let selection = self.settings.terminal.selection;
        let cursor_shader = self
            .settings
            .terminal
            .cursor_shaders
            .then_some(self.settings.terminal.cursor_shader);
        let colors = super::terminal::TextColors {
            improve_contrast: self.settings.terminal.improve_contrast,
            theme_palette: self.settings.terminal.theme_palette,
        };
        let padding = Point::new(
            px(self.settings.terminal.padding_x),
            px(self.settings.terminal.padding_y),
        );
        for (session, block) in visible {
            let shown = block.clone();
            // A transferred tab keeps its block IDs, but its input target changed.
            if self
                .panes
                .get(&block)
                .is_some_and(|pane| pane.read(cx).session_id != session)
            {
                self.panes.remove(&block);
                if self.focused.as_ref() == Some(&block) {
                    self.focused = None;
                }
            }
            if !self.panes.contains_key(&block) {
                let host = self.hosts[self.pane_home(&block).0].handle.clone();
                let in_workspace = self.workspace_open();
                let font = self.font.clone();
                let key = block.clone();
                let pane = cx.new(|cx| {
                    let mut pane = TerminalPane::new(host, session, block, font, cx);
                    pane.in_workspace = in_workspace;
                    pane.copy_on_select = copy_on_select;
                    pane.padding = padding;
                    pane.force_cursor = force_cursor;
                    pane.blink = blink;
                    pane.colors = colors;
                    pane.padding_fill = padding_fill;
                    pane.smooth_scrolling = smooth_scrolling;
                    pane.inertial_scrolling = inertial_scrolling;
                    pane.smooth_resizing = smooth_resizing;
                    pane.anchor = anchor;
                    pane.selection = selection;
                    pane.cursor_shader = cursor_shader;
                    pane.set_provider(provider, cx);
                    pane
                });
                let block = key.clone();
                cx.subscribe(&pane, move |ws, _, event: &PaneEvent, cx| match event {
                    PaneEvent::Focused => ws.focus_workspace_pane(&block),
                    PaneEvent::OpenLink(link) => ws.open_link(link.clone(), cx),
                    PaneEvent::OpenPath(path) => ws.show_quick_target(
                        crate::quick_look::Target::Path(path.clone()),
                        false,
                        &block,
                        cx,
                    ),
                    PaneEvent::QuickLook => {
                        if let Err(error) = ws.quick_look_one(cx) {
                            ws.notice = Some(error);
                        }
                    }
                    PaneEvent::ContextMenu { position, cell } => {
                        ws.open_context_menu(block.clone(), *position, *cell, cx)
                    }
                    PaneEvent::ConfirmPaste(text) => {
                        ws.confirm_paste(block.clone(), text.clone(), cx)
                    }
                    PaneEvent::Upload(files) => ws.start_upload(block.clone(), files.clone(), cx),
                    PaneEvent::ConfirmUpload(paths) => {
                        ws.confirm_upload(block.clone(), paths.clone(), cx)
                    }
                })
                .detach();
                self.panes.insert(key, pane);
            }
            let pane = &self.panes[&shown];
            pane.update(cx, |pane, cx| {
                pane.sync_clipboard(window, cx);
                if pane.changed() {
                    cx.notify();
                }
            });
        }
        self.sync_presented_tab(&model, window, cx);
        let focused = model
            .view()
            .and_then(view::View::active_window)
            .and_then(|w| w.focused_block_id.clone());
        if self.pending_tab.is_none()
            && self.overlay.is_none()
            && focused != self.focused
            && let Some(block) = &focused
            && let Some(pane) = self.panes.get(block)
        {
            let handle = pane.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
            self.focused = focused.clone();
        }
        // The server answered the hover's request, or focus went elsewhere since.
        if self.hover_asked.is_some() && focused == self.hover_asked {
            self.hover_asked = None;
        }
        if let Some(id) = model.selected.clone()
            && !self.workspace_open()
            && self.state.last_session.as_ref() != Some(&id)
        {
            self.state.last_session = Some(id);
            self.state.last_host = Some(self.host().config.id.clone());
            self.save_state();
        }
        cx.notify();
    }

    /// Redraw the panes whose terminals drew. A window in the background shows them at
    /// most every [`BACKGROUND_REDRAW`] while Redraw background windows less often is on.
    fn sync_frames(&mut self, blocks: HashSet<String>, cx: &mut Context<Self>) {
        if self.window_active || !self.settings.interface.limit_background_redraws {
            self.show_frames(blocks, cx);
            return;
        }
        self.held_frames.extend(blocks);
        if self.frame_flush.is_some() {
            return;
        }
        let wait = self.frames_shown.map_or(Duration::ZERO, |shown| {
            BACKGROUND_REDRAW.saturating_sub(shown.elapsed())
        });
        self.frame_flush = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |ws, cx| {
                ws.frame_flush = None;
                let held = std::mem::take(&mut ws.held_frames);
                ws.show_frames(held, cx);
            });
        }));
    }

    /// Redraw the panes whose terminals drew, and the workspace only when what it shows of
    /// them changed.
    fn show_frames(&mut self, blocks: HashSet<String>, cx: &mut Context<Self>) {
        self.frames_shown = Some(Instant::now());
        // Marks the sidebar shows move in this frame, rather than one of their own.
        if self.status_clock.sidebar_due(self.window_active) {
            self.sidebar_view.update(cx, |_, cx| cx.notify());
        }
        let mut chrome_changed = false;
        for block in blocks {
            let Some(pane) = self.panes.get(&block) else {
                continue;
            };
            let chrome = pane.update(cx, |pane, cx| {
                if pane.changed() {
                    cx.notify();
                }
                pane.chrome()
            });
            chrome_changed |= self.pane_chrome.insert(block, chrome) != Some(chrome);
        }
        if chrome_changed {
            cx.notify();
        }
    }

    fn call(&self, method: &str, payload: Value) {
        self.host().handle.call(method, payload);
    }

    fn session_id(&self) -> Option<String> {
        self.model().selected
    }

    /// Show another host's sessions; only the shown host streams terminals.
    pub fn switch_host(&mut self, host: usize, cx: &mut Context<Self>) {
        if host >= self.hosts.len() {
            return;
        }
        self.leave_workspace(cx);
        if host == self.active {
            return;
        }
        self.hosts[self.active]
            .handle
            .send(HostCommand::Visible(false));
        self.new_window_session = None;
        let previous = std::mem::replace(&mut self.active, host);
        self.enter_space(previous);
        self.panes.clear();
        self.focused = None;
        self.hover_asked = None;
        self.modes.clear();
        self.pending.clear();
        self.hosts[host].handle.send(HostCommand::Visible(true));
        self.refresh_keymap();
        cx.notify();
    }

    pub fn select_session(&mut self, host: usize, session: String, cx: &mut Context<Self>) {
        self.switch_host(host, cx);
        self.hosts[host].handle.send(HostCommand::Select(session));
        cx.notify();
    }

    pub fn new_session(&mut self, host: usize, cx: &mut Context<Self>) {
        self.switch_host(host, cx);
        self.hosts[host].handle.send(HostCommand::CreateSession {
            label: None,
            reply: None,
        });
        cx.notify();
    }

    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session_id() else {
            return;
        };
        if self.workspace_open() {
            // It has no tabs; a new pane is as close.
            self.call("session.new_window", json!({"session_id": session}));
            return;
        }
        self.new_tab_in(self.active, session, cx);
    }

    fn new_tab_in(&self, index: usize, session: String, cx: &mut Context<Self>) {
        let host = self.hosts[index].handle.clone();
        let source = host
            .snapshot()
            .views
            .get(&session)
            .and_then(view::View::active_window)
            .and_then(|window| window.focused_block_id.clone());
        let mut payload = json!({"session_id": session, "focus": true});
        let pinned = self.pinned(index, &session);
        cx.spawn(async move |_, _| {
            payload["layout"] = host.shell_layout_from(&session, source.as_deref()).await;
            if !pinned {
                host.call("session.new_window", payload);
            } else if let Ok(created) = host.request("session.new_window", payload).await
                && let Some(window) = created["window_id"].as_str()
            {
                host.send(HostCommand::Pin {
                    session,
                    window: Some(window.to_owned()),
                });
            }
        })
        .detach();
    }

    /// The first press of a click on a tab notes whether it was already selected, so a
    /// double-click renames only a tab that was; one that wasn't just gets selected.
    fn tab_pressed(&mut self, id: &str, selected: bool, clicks: usize) {
        if clicks <= 1 {
            self.tab_selected_at_press = selected.then(|| id.to_owned());
        }
    }

    /// A click on a tab selects it; a double-click on the tab that was already selected
    /// renames it.
    fn tab_clicked(
        &mut self,
        id: String,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if clicks >= 2 && self.tab_selected_at_press.as_deref() == Some(id.as_str()) {
            self.tab_command(context_menu::TabCommand::Rename, id, window, cx);
        } else {
            self.select_tab(id, cx);
        }
    }

    pub fn select_tab(&mut self, window_id: String, _: &mut Context<Self>) {
        let Some(session) = self.session_id() else {
            return;
        };
        self.focus_tab(self.active, session, window_id);
    }

    pub fn close_tab(&mut self, window_id: String, _: &mut Context<Self>) {
        let Some(session) = self.session_id() else {
            return;
        };
        self.close_tab_in_session(&session, &window_id);
    }

    /// Split the focused pane (or `anchor`): `horizontal` puts the new pane beside it.
    pub fn split(
        &mut self,
        anchor: Option<String>,
        horizontal: bool,
        after: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session_id() else {
            return;
        };
        let anchor = anchor.or_else(|| self.focused_block());
        let mut payload = json!({
            "session_id": session,
            "direction": if horizontal { "horizontal" } else { "vertical" },
            "side": if after { "after" } else { "before" },
            "focus": true,
        });
        if let Some(anchor) = &anchor {
            payload["anchor_id"] = json!(anchor);
        }
        self.create_terminal("session.new_split", payload, anchor, cx);
    }

    fn create_terminal(
        &self,
        method: &'static str,
        mut payload: Value,
        source: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let host = self.host().handle.clone();
        let session = payload["session_id"]
            .as_str()
            .expect("terminal creation has a session")
            .to_owned();
        cx.spawn(async move |_, _| {
            payload["layout"] = host.shell_layout_from(&session, source.as_deref()).await;
            host.call(method, payload);
        })
        .detach();
    }

    pub fn close_pane(&mut self, block: String) {
        let Some(session) = self.session_id() else {
            return;
        };
        self.call(
            "block.close",
            json!({"session_id": session, "block_id": block}),
        );
    }

    pub fn toggle_zoom(&mut self, block: String) {
        let Some(session) = self.session_id() else {
            return;
        };
        self.call(
            "session.zoom_block",
            json!({"session_id": session, "block_id": block}),
        );
    }

    /// Float a tiled pane over its window, or dock a floating one beside the focused tile.
    pub fn toggle_float(&mut self, block: String) {
        let model = self.model();
        let Some(session) = model.selected.clone() else {
            return;
        };
        let Some(window) = model.view().and_then(view::View::active_window) else {
            return;
        };
        let floating = window.layer_of(&block).is_some_and(|l| l.kind != "tiled");
        if floating {
            match window.first_tiled().map(str::to_owned) {
                Some(anchor) => self.call(
                    "session.move_block",
                    json!({"session_id": session, "block_id": block, "anchor_block_id": anchor}),
                ),
                None => self.notice = Some("There's no tiled pane to dock beside".into()),
            }
        } else {
            self.call(
                "session.float_block",
                json!({"session_id": session, "block_id": block, "bounds": [0.15, 0.12, 0.7, 0.72]}),
            );
        }
    }

    pub fn restore_layer(&mut self, layer: String) {
        let Some(session) = self.session_id() else {
            return;
        };
        self.call(
            "session.set_layer_state",
            json!({"session_id": session, "layer_id": layer, "state": "normal", "focus": true}),
        );
    }

    pub fn minimize_layer(&mut self, layer: String) {
        let Some(session) = self.session_id() else {
            return;
        };
        self.call(
            "session.set_layer_state",
            json!({"session_id": session, "layer_id": layer, "state": "minimized"}),
        );
    }

    /// With focus follows mouse, the pane under the pointer takes focus.
    fn focus_on_hover(&mut self, session: &str, block: &str) {
        if !self.settings.interface.focus_follows_mouse
            || self.drag.is_some()
            || self.overlay.is_some()
            || self.hover_asked.as_deref() == Some(block)
        {
            return;
        }
        let model = self.model();
        let Some(window) = model.view().and_then(view::View::active_window) else {
            return;
        };
        // The pointer can still be over a pane that has closed since it was drawn.
        let shown = window.panes().iter().any(|pane| pane.block_id == block);
        if !shown || window.focused_block_id.as_deref() == Some(block) {
            return;
        }
        // Only ask once per pane until the server answers. This mustn't touch
        // `self.focused`: the answer moves keyboard focus only when it differs from that.
        self.hover_asked = Some(block.to_owned());
        self.call(
            "session.focus_block",
            json!({"session_id": session, "block_id": block}),
        );
    }

    fn fraction(&self, at: Point<Pixels>) -> (f64, f64) {
        let size = self.area.size;
        let x = f64::from((at.x - self.area.origin.x) / size.width.max(px(1.)));
        let y = f64::from((at.y - self.area.origin.y) / size.height.max(px(1.)));
        (x, y)
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let pressed = event.pressed_button == Some(MouseButton::Left);
        if self.sidebar_resize_moved(event.position, pressed, cx) {
            return;
        }
        if self.moving.is_some() {
            if event.pressed_button != Some(MouseButton::Left) {
                // The press ended somewhere we didn't hear about.
                self.cancel_drag(cx);
            } else if self.drag_moved(event.position, cx) {
                return;
            }
        }
        let (fx, fy) = self.fraction(event.position);
        let start_fraction = match &self.drag {
            Some(Drag::Layer { start, .. }) => Some(self.fraction(*start)),
            _ => None,
        };
        let mut send = None;
        let mut glowing = None;
        match &mut self.drag {
            Some(Drag::Divider {
                session,
                divider,
                limits,
                sent,
                ..
            }) => {
                let rect = divider.rect;
                let ratio = if divider.horizontal {
                    (fx - rect.x) / rect.w.max(1e-6)
                } else {
                    (fy - rect.y) / rect.h.max(1e-6)
                };
                divider.ratio = autobalance::snapped(ratio).clamp(limits.0, limits.1);
                glowing = Some(Grip::divider(divider));
                // Floating splits preview locally; tiled splits follow the server.
                if let Some(sent) = sent
                    && sent.elapsed() > Duration::from_millis(50)
                {
                    *sent = Instant::now();
                    send = Some(resize_pane(session, divider));
                }
            }
            Some(Drag::Layer {
                layer_id,
                origin,
                bounds,
                resize,
                ..
            }) => {
                let (sx, sy) = start_fraction.unwrap_or((fx, fy));
                let (dx, dy) = (fx - sx, fy - sy);
                if let Some(resize) = resize {
                    *bounds = resize.apply(*origin, dx, dy);
                    glowing = Some(Grip::Layer(layer_id.clone()));
                } else {
                    bounds.x = (origin.x + dx).clamp(0., 1. - origin.w);
                    bounds.y = (origin.y + dy).clamp(0., 1. - origin.h);
                }
            }
            None => return,
        }
        if let Some((method, payload)) = send {
            self.call(method, payload);
        }
        if let Some(grip) = glowing {
            self.move_glow(&grip, event.position);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_resize_released(cx) {
            return;
        }
        if self.drag_released(cx) {
            return;
        }
        match self.drag.take() {
            Some(Drag::Divider {
                session,
                divider,
                sent,
                original_ratio,
                ..
            }) => {
                self.grip_released(&Grip::divider(&divider), cx);
                if sent.is_some() || (divider.ratio - original_ratio).abs() > 1e-6 {
                    self.pin_split(divider.split_id.clone());
                    let (method, payload) = resize_pane(&session, &divider);
                    self.call(method, payload);
                }
            }
            Some(Drag::Layer {
                session,
                layer_id,
                origin,
                bounds,
                resize,
                ..
            }) => {
                if resize.is_some() {
                    self.grip_released(&Grip::Layer(layer_id.clone()), cx);
                }
                if bounds != origin {
                    self.set_layer_bounds(&session, layer_id, bounds, cx);
                }
            }
            None => return,
        }
        cx.notify();
    }

    /// The pointer wherever it is in the window: for the edges it nears, and for a drag, which
    /// keeps receiving input when it leaves its handle or crosses an occluding pane.
    fn drag_input(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let moved = cx.listener(|ws, event: &MouseMoveEvent, window, cx| {
            // Also over what keeps the pointer from the panes, such as a floating header.
            if ws.overlay.is_none() {
                ws.track_pointer(event.position, cx);
            }
            if ws.drag_input_active() {
                ws.on_mouse_move(event, window, cx);
            }
        });
        let released = cx.listener(Self::on_mouse_up);
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved(event, window, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        released(event, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    fn drag_input_active(&self) -> bool {
        self.drag.is_some() || self.moving.is_some() || self.sidebar_resizing.is_some()
    }

    fn render_panes(
        &mut self,
        model: &HostModel,
        gpui_window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (AnyElement, bool) {
        let entity = cx.entity();
        let tracker = canvas(
            move |bounds, _, cx| {
                entity.update(cx, |ws, cx| {
                    let width_changed = ws.area.size.width != bounds.size.width
                        || (ws.area.size.height == px(0.) && bounds.size.height > px(0.));
                    ws.area = bounds;
                    if width_changed {
                        cx.notify();
                    }
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let Some(window) = model.view().and_then(view::View::active_window).cloned() else {
            let message = match &model.connection {
                crate::rex::host::Connection::Connected if model.sessions.is_empty() => {
                    "No sessions on this host".to_owned()
                }
                crate::rex::host::Connection::Connected => "Choose a session".to_owned(),
                crate::rex::host::Connection::Connecting => "Connecting…".to_owned(),
                crate::rex::host::Connection::Disconnected(reason) => reason.clone(),
            };
            let empty = div()
                .flex_1()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_color(theme.text_muted)
                .child(tracker)
                .child(div().max_w(px(420.)).text_center().child(message))
                .into_any_element();
            return (empty, false);
        };
        if self.workspace_open() && window.layers.is_empty() {
            return (self.render_empty_workspace(tracker, theme, cx), false);
        }
        let session = model.selected.clone().unwrap_or_default();
        let gap = self.pane_gap();
        // Fading needs something to stand out against.
        let fade = if window.panes().len() > 1 {
            self.settings.interface.fade_inactive
        } else {
            FadeInactive::Off
        };
        let fade_header = matches!(fade, FadeInactive::Surface | FadeInactive::Both);
        let fade_content = matches!(fade, FadeInactive::Content | FadeInactive::Both);
        let focused = window.focused_block_id.clone();
        let zoomed = window.zoomed_block_id.is_some();
        let mut panes = window.panes();
        self.settle_layers(&window);
        self.keep_grips(&window);
        let floating_layouts: HashMap<_, _> = window
            .layers
            .iter()
            .filter_map(|layer| {
                Some((
                    layer.layer_id.as_deref()?,
                    self.fit_floating_layer(layer, theme)?,
                ))
            })
            .collect();
        for pane in &mut panes {
            if let Some(layout) = pane
                .floating
                .as_deref()
                .and_then(|id| floating_layouts.get(id))
                && let Some(rect) = layout.panes.get(pane.block_id.as_str())
            {
                pane.rect = *rect;
            }
        }
        let highlighting = self.settings.interface.highlight_active_pane && panes.len() > 1;
        let focused_slot = panes
            .iter()
            .find(|p| focused.as_deref() == Some(p.block_id.as_str()))
            .map(|p| (p.rect, p.floating.is_some()));
        self.track_highlight(focused.clone().filter(|_| highlighting), focused_slot);
        let animation = self.settings.interface.highlight_animation;
        let tint = self.highlight_color(theme);
        let moves = self.highlight.moves;
        let window_fade = self.window_fade();
        let mut area = div().flex_1().relative().overflow_hidden().child(tracker);
        // A tab that's just been switched to shows its panes in place.
        let first = self.motion.window.as_deref() != Some(window.id());
        self.motion.window = Some(window.id().to_owned());
        let shown: Vec<String> = panes.iter().map(|p| p.block_id.clone()).collect();
        self.keep_pane_motion(&shown);
        let style = self.settings.interface.animation;
        let mut shared_actions = false;
        // Use the drawn bounds, not the server rectangles: floating layers can be
        // moved, expanded, or animated locally. Cards are drawn back to front.
        let hover_bounds = self
            .settings
            .interface
            .focus_follows_mouse
            .then(|| Rc::new(RefCell::new(Vec::<(String, Bounds<Pixels>)>::new())));
        let header_spots = (self.settings.interface.pane_headers == PaneHeaders::Hover)
            .then(header_reveal::Spots::default);
        let mut tiled_dividers = Some(window.dividers());
        let mut previous_layer = None;
        let mut add_dividers =
            |ws: &Self, mut area: gpui::Div, layer: Option<&str>, cx: &mut Context<Self>| {
                if let Some(layer) = layer {
                    if let Some(layout) = floating_layouts.get(layer) {
                        for (divider, limits) in &layout.dividers {
                            area = area.child(ws.divider(
                                &session,
                                divider.clone(),
                                Some(*limits),
                                gpui_window,
                                theme,
                                cx,
                            ));
                        }
                        let id = Some(layer);
                        let layer = window.layers.iter().find(|l| l.layer_id.as_deref() == id);
                        area = area.children(layer.and_then(|layer| {
                            ws.render_layer_frame(
                                &session,
                                layer,
                                layout.rect,
                                gap,
                                gpui_window,
                                theme,
                                cx,
                            )
                        }));
                    }
                } else if let Some(dividers) = tiled_dividers.take() {
                    for divider in dividers {
                        area =
                            area.child(ws.divider(&session, divider, None, gpui_window, theme, cx));
                    }
                }
                area
            };
        for pane in &panes {
            let layer = pane.floating.as_deref();
            if layer != previous_layer {
                area = add_dividers(self, area, previous_layer, cx);
                previous_layer = layer;
            }
            let walkthrough = window
                .block(&pane.block_id)
                .is_some_and(onboarding::is_onboarding);
            let terminal = self.panes.get(&pane.block_id).cloned();
            if terminal.is_none() && !walkthrough && !self.workspace_open() {
                continue;
            }
            let rect = pane.rect;
            let inset = pane_inset(rect, pane.floating.is_some(), gap);
            let dragging = matches!(&self.drag, Some(Drag::Layer { layer_id, .. }) if layer == Some(layer_id))
                || (layer.is_some()
                    && matches!(&self.drag, Some(Drag::Divider { sent: None, .. })));
            let place = self.place_pane(&pane.block_id, rect, dragging, first, cx);
            let block = window.block(&pane.block_id).cloned().unwrap_or_default();
            let state = model.blocks.get(&pane.block_id);
            let is_focused = focused.as_deref() == Some(pane.block_id.as_str());
            let opacity = self
                .settings
                .interface
                .pane_opacity(is_focused, self.window_active);
            let faded_header = self.headers_docked()
                && ((fade_header && !is_focused) || window_fade.is_some_and(|(header, _)| header));
            let faded_content =
                (fade_content && !is_focused) || window_fade.is_some_and(|(_, content)| content);
            let floating = pane.floating.clone();
            let corner = pane_inner_radius(
                theme,
                floating.is_some(),
                self.settings.interface.pane_style,
            );
            if let Some(terminal) = &terminal {
                let top = if self.headers_docked() {
                    px(0.)
                } else {
                    corner
                };
                terminal.update(cx, |pane, cx| {
                    pane.set_appearance(opacity, faded_content, cx);
                    pane.set_corners(
                        gpui::Corners {
                            top_left: top,
                            top_right: top,
                            bottom_right: corner,
                            bottom_left: corner,
                        },
                        cx,
                    );
                });
            }
            let header_fill = self
                .settings
                .terminal
                .padding_fill_header
                .then_some(())
                .filter(|()| self.headers_docked())
                .and_then(|()| terminal.as_ref().and_then(|t| t.read(cx).header_fill()));
            let inner_width = f32::from(self.area.size.width) * rect.w as f32
                - inset.left
                - inset.right
                - 2. * f32::from(theme.border_width);
            let overflow = floating.is_some()
                && self.area.size.height > px(0.)
                && inner_width < SMALL_ICON_BUTTON_WIDTH;
            shared_actions |=
                overflow && self.settings.interface.pane_headers != PaneHeaders::Hidden;
            let header = self.header_drawn(&pane.block_id).then(|| {
                self.pane_header(
                    &pane.block_id,
                    &block,
                    state,
                    floating.as_deref(),
                    zoomed,
                    is_focused,
                    &session,
                    layer
                        .and_then(|id| floating_layouts.get(id).map(|layout| layout.rect))
                        .unwrap_or(rect),
                    inner_width,
                    overflow,
                    header_fill,
                    opacity,
                    faded_header,
                    (!self.headers_docked()).then(|| header_spots.clone().unwrap_or_default()),
                    theme,
                    cx,
                )
            });
            let (docked_header, floating_header) = if self.headers_docked() {
                (header, None)
            } else {
                let floated = header
                    .map(|header| self.render_floating_header(&pane.block_id, header, gpui_window));
                (None, floated)
            };
            let highlighted = is_focused && highlighting;
            // A moving highlight is drawn over the panes instead of on one.
            let edge = pane_edge(
                theme,
                floating.is_some(),
                self.settings.interface.pane_style,
            );
            let border = match edge {
                Some(_) if highlighted && animation != HighlightAnimation::Move => tint,
                Some((_, color)) => color,
                None => theme.border,
            };
            let card = div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(theme.radius())
                .when_some(edge, |d, (width, _)| d.border(width).border_color(border))
                .when(floating.is_some() && theme.popup_shadows, |d| d.shadow_lg())
                .children(docked_header.map(|header| div().flex_none().child(header)))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .when(terminal.is_none(), |d| {
                            d.bg(theme.background.opacity(opacity))
                        })
                        .child(match &terminal {
                            // Not cached: its row bands are. A cached view that redraws
                            // repaints everything inside it, cached views included.
                            Some(terminal) => terminal.clone().into_any_element(),
                            None if self.workspace_open() => {
                                self.render_waiting_pane(&pane.block_id, theme)
                            }
                            None => self.render_onboarding(&session, &pane.block_id, theme, cx),
                        }),
                )
                .children(floating_header);
            let bordered = edge.is_some();
            // A fading highlight comes up on the newly focused pane.
            let card = if highlighted && bordered && animation == HighlightAnimation::Fade {
                card.with_animation(
                    SharedString::from(format!("highlight-{}-{moves}", pane.block_id)),
                    gpui::Animation::new(
                        self.settings
                            .interface
                            .animation
                            .duration()
                            .unwrap_or(highlight::HIGHLIGHT_MOTION),
                    ),
                    move |card, t| card.border_color(tint.opacity(t)),
                )
                .into_any_element()
            } else {
                card.into_any_element()
            };
            let pinch_block = pane.block_id.clone();
            let grab_block = pane.block_id.clone();
            let card = div()
                .id(SharedString::from(format!("card-{}", pane.block_id)))
                .size_full()
                .relative()
                .when(floating.is_some(), |card| card.block_mouse_except_scroll())
                // Ctrl-drag picks the pane up from anywhere over it.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ws, event: &gpui::MouseDownEvent, _, _| {
                        let m = &event.modifiers;
                        if m.control && !m.shift && !m.alt && !m.platform {
                            ws.press_for_drag(
                                dragging::Grab::Pane(grab_block.clone()),
                                event.position,
                            );
                        }
                    }),
                )
                .children(
                    header_spots
                        .as_ref()
                        .map(|spots| spots.card(&pane.block_id)),
                )
                .when_some(hover_bounds.clone(), |card, hover_bounds| {
                    let record = hover_bounds.clone();
                    let block = pane.block_id.clone();
                    let hover_block = block.clone();
                    let hover_session = session.clone();
                    card.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                record
                                    .borrow_mut()
                                    .push((block, bounds.intersect(&window.content_mask().bounds)));
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_mouse_move(cx.listener(
                        move |ws, event: &MouseMoveEvent, _, _| {
                            let bounds = hover_bounds.borrow();
                            let front = bounds
                                .iter()
                                .rev()
                                .find(|(_, bounds)| bounds.contains(&event.position));
                            if front.is_some_and(|(block, _)| block == &hover_block) {
                                ws.focus_on_hover(&hover_session, &hover_block);
                            }
                        },
                    ))
                })
                .on_pinch(
                    cx.listener(move |ws, event, _, cx| ws.on_pane_pinch(&pinch_block, event, cx)),
                )
                .children(
                    floating
                        .is_some()
                        .then(|| reveal::backdrop_blur(opacity, gpui::Corners::all(theme.radius())))
                        .flatten(),
                )
                .child(card);
            let positioned = div()
                .absolute()
                .left(relative(rect.x as f32))
                .top(relative(rect.y as f32))
                .w(relative(rect.w as f32))
                .h(relative(rect.h as f32))
                // The gaps show the sidebar's surface underneath, as in Rex.
                .pt(px(inset.top))
                .pr(px(inset.right))
                .pb(px(inset.bottom))
                .pl(px(inset.left))
                .child(card);
            let duration = style.duration().unwrap_or_default();
            let curve = motion::easing(style);
            // A pane glides from its old place, or a new one fades in.
            let positioned = match place {
                motion::PanePlace::Still => positioned.into_any_element(),
                motion::PanePlace::Moving { from, moves } => positioned
                    .with_animation(
                        SharedString::from(format!("move-{}-{moves}", pane.block_id)),
                        gpui::Animation::new(duration).with_easing(curve),
                        move |el, t| {
                            let r = motion::lerp(from, rect, t);
                            el.left(relative(r.x as f32))
                                .top(relative(r.y as f32))
                                .w(relative(r.w as f32))
                                .h(relative(r.h as f32))
                        },
                    )
                    .into_any_element(),
                motion::PanePlace::Opening { moves } => positioned
                    .with_animation(
                        SharedString::from(format!("open-{}-{moves}", pane.block_id)),
                        gpui::Animation::new(duration).with_easing(curve),
                        |el, t| el.opacity(t),
                    )
                    .into_any_element(),
            };
            area = area.child(positioned);
        }
        area = add_dividers(self, area, previous_layer, cx);
        area = area.children(header_spots.map(|spots| self.header_pointer(spots, cx)));
        if highlighting {
            area = area.children(self.render_moving_highlight(gap, theme));
        }
        if let Some(Drag::Divider { divider, .. }) = &self.drag {
            area = area.children(self.divider_glow(divider, gpui_window, theme, cx));
        }
        area = area.children(self.render_minimized(&window, model, gpui_window, theme, cx));
        (area.into_any_element(), shared_actions)
    }

    fn floating_actions_footer(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let button = div()
            .id("floating-pane-actions")
            .role(Role::Button)
            .aria_label("Floating Pane Actions")
            .relative()
            .focusable()
            .tab_index(0)
            .h(px(28.))
            .min_w(px(28.))
            .max_w_full()
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(theme.radius_small())
            .border_2()
            .border_color(theme.text.opacity(0.))
            .focus_visible(|d| d.border_color(theme.primary))
            .hover(|d| d.bg(theme.overlay(0.1)))
            .cursor_pointer()
            .child(self.track_bounds("floating-pane-actions".into(), cx))
            .child(icon("dots").size(px(14.)).text_color(theme.text))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child("Floating Pane Actions"),
            )
            .tooltip(self.tip("pane.floating_actions", None))
            .on_click(cx.listener(|ws, _, window, cx| {
                ws.open_list(overlay::ListKind::FloatingPaneActions, window, cx);
            }));
        div()
            .flex()
            .flex_none()
            .justify_end()
            .px(px(6.))
            .border_t(theme.border_width)
            .border_color(theme.border)
            .bg(theme.surface)
            .text_size(px(12.))
            .child(button)
            .into_any_element()
    }

    fn pane_gap(&self) -> f32 {
        match self.settings.interface.pane_style {
            PaneStyle::Comfortable => 8.,
            PaneStyle::Compact => 2.,
        }
    }

    /// The least width of each of `layer`'s columns, as a fraction of the pane area, and how
    /// many it has.
    fn layer_min_width(&self, layer: &view::Layer, theme: &Theme) -> (f64, f64) {
        let area = f32::from(self.area.size.width);
        // Headers on hover count whether or not they're showing, so the layer keeps its size.
        let has_headers =
            !layer.blocks.is_empty() && self.settings.interface.pane_headers != PaneHeaders::Hidden;
        let columns = layer.layout.as_ref().map_or(1, floating_layout::columns) as f64;
        let min_width = if area > 0. && has_headers {
            let frame = self.pane_gap() + 2. * f32::from(theme.border_width);
            let full = f64::from(FLOATING_HEADER_MIN_WIDTH + frame) / f64::from(area);
            if full * columns <= 1. {
                full
            } else {
                f64::from(FLOATING_HEADER_COMPACT_WIDTH + frame) / f64::from(area)
            }
        } else {
            0.
        };
        (min_width, columns)
    }

    /// Fit the layer independently of its ratios so dragging a split can't move the frame.
    fn fit_floating_layer<'a>(
        &self,
        layer: &'a view::Layer,
        theme: &Theme,
    ) -> Option<floating_layout::Layout<'a>> {
        let id = layer.layer_id.as_deref()?;
        let node = layer.layout.as_ref()?;
        let mut rect = layer.rect();
        if layer.kind == "tiled" || layer.state.as_deref() == Some("minimized") || rect.w <= 0. {
            return None;
        }
        let (min_width, columns) = self.layer_min_width(layer, theme);
        rect.w = rect.w.max((min_width * columns).min(1.));
        rect.x = rect.x.clamp(0., (1. - rect.w).max(0.));
        if let Some(Drag::Layer {
            layer_id, bounds, ..
        }) = &self.drag
            && layer_id == id
        {
            rect = *bounds;
        } else if let Some(pending) = self.pending_bounds.as_ref().filter(|p| p.layer == id) {
            rect = pending.bounds;
        }
        let drag = match &self.drag {
            Some(Drag::Divider {
                divider,
                sent: None,
                ..
            }) => Some(divider),
            _ => None,
        };
        let min_width = min_width.min(rect.w / columns);
        Some(floating_layout::Layout::fit(node, rect, min_width, drag))
    }

    /// A pane's header: an island with its icon and title, which drags it, and one with its
    /// buttons. `spots` is given when it floats over the terminal instead of having a row.
    #[allow(clippy::too_many_arguments)]
    fn pane_header(
        &self,
        block_id: &str,
        block: &view::Block,
        state: Option<&crate::rex::host::BlockState>,
        floating: Option<&str>,
        zoomed: bool,
        focused: bool,
        session: &str,
        rect: Rect,
        inner_width: f32,
        overflow: bool,
        fill: Option<u32>,
        opacity: f32,
        faded: bool,
        spots: Option<header_reveal::Spots>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let motion = self.status_motion(cx);
        let label = titles::pane_title(block, state);
        let status = self.mark_for(self.pane_home(block_id).0, block_id, state);
        let docked = spots.is_none();
        // A docked header continues the terminal under it: the program's color where that
        // fills the padding, or the terminal's own background.
        let default = self
            .panes
            .get(block_id)
            .and_then(|pane| pane.read(cx).background());
        let program = fill.filter(|rgb| Some(*rgb) != default);
        let under = fill.or(default).filter(|_| docked);
        let light = under.map(|rgb| crate::ui::text_color::luminance(rgb) > 0.35);
        // The interface's text color, unless the color under it calls for the other kind.
        let ink = match light {
            Some(light) if program.is_some() || light == theme.dark => {
                gpui::hsla(0., 0., if light { 0.08 } else { 0.95 }, 1.)
            }
            _ => theme.text,
        };
        let muted = if focused {
            ink
        } else if ink == theme.text {
            theme.text_muted
        } else {
            ink.opacity(0.7)
        };
        let surface = under.map_or(theme.background.opacity(opacity), |rgb| {
            let surface = crate::ui::theme::color(rgb);
            default.map_or(surface, |default| {
                surface.opacity(super::terminal::background_opacity(rgb, default, opacity))
            })
        });
        let surface = if faded && program.is_some() {
            theme.background.blend(surface.opacity(0.55))
        } else {
            surface
        };

        let compact = floating.is_some()
            && self.area.size.width > px(0.)
            && inner_width + 0.01 < FLOATING_HEADER_MIN_WIDTH;
        let needed = if compact {
            FLOATING_HEADER_COMPACT_WIDTH
        } else {
            FLOATING_HEADER_MIN_WIDTH
        };
        let roomy = inner_width + 0.01 >= needed;
        let spacing = if overflow {
            HeaderSpacing::default()
        } else if compact {
            HeaderSpacing::compact(inner_width)
        } else {
            HeaderSpacing::FULL
        };
        let corner = pane_inner_radius(
            theme,
            floating.is_some(),
            self.settings.interface.pane_style,
        );
        // Each curve shares its center with the one around it.
        let island_radius = (corner - px(HEADER_INSET)).max(px(0.));
        let button_radius = (island_radius - px(ISLAND_INSET)).max(px(0.));
        let island = || {
            self.header_island(
                block_id,
                spots.as_ref(),
                island_radius,
                ink.opacity(0.07),
                theme,
            )
            .h(px(ISLAND_HEIGHT))
            .when(faded, |d| d.opacity(0.55))
        };

        let grip = SharedString::from(format!("pane-grip-{block_id}"));
        let program_icon = crate::ui::program_icons::render_icon(
            titles::program_icon(state),
            18.,
            muted,
            theme,
            self.panes
                .get(block_id)
                .and_then(|pane| pane.read(cx).default_colors()),
        );
        let title = island()
            .id(SharedString::from(format!("header-title-{block_id}")))
            .group(grip.clone())
            // A short title still leaves enough to grab, where there's room for it.
            .min_w(px(if roomy { HEADER_TITLE_WIDTH } else { 0. }))
            .gap(px(6.))
            .px(px(spacing.title))
            // Dragging the title moves the pane.
            .cursor_grab()
            .child(self.track_bounds(format!("header:{block_id}"), cx))
            // A double-click on the title renames the pane.
            .on_click({
                let (block, label) = (block_id.to_owned(), label.clone());
                cx.listener(move |ws, event: &gpui::ClickEvent, window, cx| {
                    if event.click_count() >= 2 {
                        ws.open_rename(
                            overlay::RenameTarget::Block(block.clone()),
                            label.clone(),
                            window,
                            cx,
                        );
                    }
                })
            })
            // Under the pointer, the icon shows that the pane can be moved.
            .child(
                div()
                    .relative()
                    .flex_none()
                    .size(px(18.))
                    .child(
                        div()
                            .group_hover(grip.clone(), |d| d.invisible())
                            .child(program_icon),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover(grip, |d| d.visible())
                            .child(icon("arrows-move").size(px(16.)).text_color(muted)),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(label),
            )
            .children(self.pane_host_label(block_id, theme))
            .children(status.map(|(state, badge)| activity_mark(state, badge, &motion, theme)));

        let press: PressListener = if let Some(layer) = floating {
            let (layer_id, session) = (layer.to_owned(), session.to_owned());
            Box::new(cx.listener(move |ws, event: &gpui::MouseDownEvent, _, cx| {
                ws.drag = Some(Drag::Layer {
                    session: session.clone(),
                    layer_id: layer_id.clone(),
                    start: event.position,
                    origin: rect,
                    bounds: rect,
                    resize: None,
                });
                cx.stop_propagation();
            }))
        } else {
            let grab = block_id.to_owned();
            Box::new(cx.listener(move |ws, event: &gpui::MouseDownEvent, _, _| {
                ws.press_for_drag(dragging::Grab::Pane(grab.clone()), event.position)
            }))
        };
        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(spacing.gap))
            .h(px(header_reveal::HEADER_HEIGHT))
            .px(px(spacing.bar))
            .text_size(px(12.))
            .text_color(muted);
        // A docked header drags from anywhere along it. Over a terminal only the title does,
        // as the space between the islands is the terminal's.
        let bar = if docked {
            bar.rounded_t(corner)
                .bg(surface)
                .on_mouse_down(MouseButton::Left, press)
                .child(title)
        } else {
            bar.child(title.on_mouse_down(MouseButton::Left, press))
        };
        if overflow {
            return bar.into_any_element();
        }

        let button_island = island()
            .flex_none()
            .gap(px(BUTTON_GAP))
            .px(px(spacing.buttons))
            .child(self.track_bounds(format!("header-buttons:{block_id}"), cx));
        let id = block_id.to_owned();
        let mut buttons = Vec::new();
        if let Some(layer) = floating {
            if compact {
                let block = block_id.to_owned();
                let actions = small_icon_button(
                    SharedString::from(format!("pane-actions-{block_id}")),
                    "dots",
                    muted,
                    theme,
                    cx.listener(move |ws, event: &gpui::ClickEvent, _, cx| {
                        ws.open_floating_header_menu(block.clone(), event.position(), cx);
                    }),
                )
                .rounded(button_radius)
                .role(Role::Button)
                .aria_label("Pane Actions")
                .tooltip(crate::ui::components::tooltip("Pane Actions", None));
                return bar.child(button_island.child(actions)).into_any_element();
            }
            let minimize = layer.to_owned();
            buttons.push(
                small_icon_button(
                    SharedString::from(format!("minimize-{block_id}")),
                    "minus",
                    muted,
                    theme,
                    cx.listener(move |ws, _, _, _| ws.minimize_layer(minimize.clone())),
                )
                .tooltip(self.tip("pane.minimize_floating", Some("Minimize"))),
            );
        }
        let (zoom_id, float_id, close_id, split_id) =
            (id.clone(), id.clone(), id.clone(), id.clone());
        buttons.extend([
            small_icon_button(
                SharedString::from(format!("split-{block_id}")),
                "layout-columns",
                muted,
                theme,
                cx.listener(move |ws, _, _, cx| ws.split(Some(split_id.clone()), true, true, cx)),
            )
            .tooltip(self.tip(
                "pane.split.right",
                self.workspace_open().then_some("Add Pane Right"),
            )),
            small_icon_button(
                SharedString::from(format!("zoom-{block_id}")),
                if zoomed {
                    "arrows-minimize"
                } else {
                    "arrows-maximize"
                },
                muted,
                theme,
                cx.listener(move |ws, _, _, _| ws.toggle_zoom(zoom_id.clone())),
            )
            .tooltip(self.tip(
                "pane.zoom",
                Some(if zoomed { "Unzoom Pane" } else { "Zoom Pane" }),
            )),
            small_icon_button(
                SharedString::from(format!("float-{block_id}")),
                if floating.is_some() {
                    "picture-in-picture-off"
                } else {
                    "picture-in-picture"
                },
                muted,
                theme,
                cx.listener(move |ws, _, _, _| ws.toggle_float(float_id.clone())),
            )
            .tooltip(self.tip(
                "pane.float",
                Some(if floating.is_some() {
                    "Dock Pane"
                } else {
                    "Float Pane"
                }),
            )),
            small_icon_button(
                SharedString::from(format!("close-{block_id}")),
                "x",
                muted,
                theme,
                cx.listener(move |ws, _, _, cx| {
                    ws.request_close(close_guard::CloseTarget::Pane(close_id.clone()), cx)
                }),
            )
            .tooltip(self.tip(
                "pane.close",
                self.workspace_open().then_some("Remove from Workspace"),
            )),
        ]);
        let buttons = buttons
            .into_iter()
            .map(|button| button.rounded(button_radius));
        bar.child(button_island.children(buttons))
            .into_any_element()
    }

    /// The space between two panes, which drags to resize them; a double-click evens them out.
    #[allow(clippy::too_many_arguments)]
    fn divider(
        &self,
        session: &str,
        divider: view::Divider,
        floating: Option<floating_layout::Limits>,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let grip = Grip::divider(&divider);
        // While it's dragged, the glow is where it will land instead.
        let dragged = matches!(&self.drag, Some(Drag::Divider { divider, .. }) if Grip::divider(divider) == grip);
        let glow = (!dragged)
            .then(|| self.divider_glow(&divider, window, theme, cx))
            .flatten();
        let id = SharedString::from(format!(
            "divider-{}-{}",
            divider.before_block, divider.after_block
        ));
        let session = session.to_owned();
        let ratio = divider.ratio;
        let handle = div()
            .id(id)
            .absolute()
            .map(|d| {
                let (rect, at) = (divider.rect, divider_at(&divider));
                if divider.horizontal {
                    d.left(relative(at))
                        .ml(px(-4.))
                        .w(px(8.))
                        .top(relative(rect.y as f32))
                        .h(relative(rect.h as f32))
                        .cursor_col_resize()
                } else {
                    d.top(relative(at))
                        .mt(px(-4.))
                        .h(px(8.))
                        .left(relative(rect.x as f32))
                        .w(relative(rect.w as f32))
                        .cursor_row_resize()
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ws, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.notify();
                    if event.click_count >= 2 {
                        ws.drag = None;
                        ws.reset_divider(&session, &divider);
                        return;
                    }
                    ws.drag = Some(Drag::Divider {
                        session: session.clone(),
                        divider: divider.clone(),
                        limits: floating.unwrap_or(floating_layout::DEFAULT_LIMITS),
                        sent: floating.is_none().then(Instant::now),
                        original_ratio: ratio,
                    });
                }),
            );
        let handle = self.glowing_handle(handle, grip, Default::default(), cx);
        div()
            .absolute()
            .inset_0()
            .children(glow)
            .child(handle)
            .into_any_element()
    }

    /// The glow on `divider`, down the middle of the space between its panes.
    fn divider_glow(
        &self,
        divider: &view::Divider,
        window: &Window,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let glow = self.resize_glow(&Grip::divider(divider), px(0.), window, theme, cx)?;
        let (rect, at) = (divider.rect, relative(divider_at(divider)));
        let gap = px(self.pane_gap());
        let line = div().absolute().map(|d| {
            if divider.horizontal {
                d.left(at)
                    .w(px(0.))
                    .top(relative(rect.y as f32))
                    .h(relative(rect.h as f32))
                    .py(gap)
            } else {
                d.top(at)
                    .h(px(0.))
                    .left(relative(rect.x as f32))
                    .w(relative(rect.w as f32))
                    .px(gap)
            }
        });
        Some(line.child(glow.size_full()).into_any_element())
    }
}

/// Where a divider is across the pane area, as a fraction of it.
fn divider_at(divider: &view::Divider) -> f32 {
    let rect = divider.rect;
    let at = if divider.horizontal {
        rect.x + rect.w * divider.ratio
    } else {
        rect.y + rect.h * divider.ratio
    };
    at as f32
}

/// The edge a pane card draws: Noctalia's card border, or with comfortable spacing a hairline
/// so the cards read apart on a background of the same color, as Rex draws them.
fn pane_edge(theme: &Theme, floating: bool, style: PaneStyle) -> Option<(Pixels, gpui::Hsla)> {
    // A floating pane is a popup over the others: Noctalia's popup border, or a faint edge
    // under its shadow as Rex draws it.
    if floating && !theme.card_borders {
        Some(if theme.popup_borders {
            (theme.border_width, theme.border)
        } else {
            (px(1.), theme.overlay(0.12))
        })
    } else if theme.card_borders || floating {
        Some((theme.border_width, theme.border))
    } else if style == PaneStyle::Comfortable {
        Some((px(1.), theme.overlay(0.08)))
    } else {
        None
    }
}

/// The radius inside a pane card's edge. The card clips its children to a rectangle,
/// so anything that fills the card to its edge rounds its own corners by this much.
/// The space around a pane in its slot. Neighbors each give half the gap; along the area's
/// edges a tiled pane gives the whole gap, so every gap is the same width. Floating panes
/// give half all round, which their minimum width allows for.
fn pane_inset(rect: Rect, floating: bool, gap: f32) -> gpui::Edges<f32> {
    const EDGE: f64 = 1e-6;
    let side = |at_edge: bool| if at_edge && !floating { gap } else { gap / 2. };
    gpui::Edges {
        top: side(rect.y <= EDGE),
        right: side(rect.x + rect.w >= 1. - EDGE),
        bottom: side(rect.y + rect.h >= 1. - EDGE),
        left: side(rect.x <= EDGE),
    }
}

fn pane_inner_radius(theme: &Theme, floating: bool, style: PaneStyle) -> Pixels {
    let inset = pane_edge(theme, floating, style).map_or(px(0.), |(width, _)| width);
    (theme.radius() - inset).max(px(0.))
}

fn resize_pane(session: &str, divider: &view::Divider) -> (&'static str, Value) {
    (
        "session.resize_pane",
        json!({
            "session_id": session,
            "direction": if divider.horizontal { "horizontal" } else { "vertical" },
            "before_block_id": divider.before_block,
            "after_block_id": divider.after_block,
            "ratio": divider.ratio,
        }),
    )
}

/// Sidebar row tints over the sidebar surface. They have to show on near-black themes, and
/// the selected tab stays a step above a hovered row.
const SIDEBAR_HOVER: f32 = 0.1;
const SIDEBAR_SELECTED: f32 = 0.15;

type PressListener = Box<dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App)>;

/// Between a header's islands and the edges of its pane.
const HEADER_INSET: f32 = 4.;
const ISLAND_HEIGHT: f32 = header_reveal::HEADER_HEIGHT - 2. * HEADER_INSET;
/// Between an island's buttons and its edges.
const ISLAND_INSET: f32 = (ISLAND_HEIGHT - SMALL_ICON_BUTTON_WIDTH) / 2.;
const BUTTON_GAP: f32 = 2.;
/// The least a title's island takes where there's room for it.
const HEADER_TITLE_WIDTH: f32 = 48.;
const FLOATING_HEADER_MIN_WIDTH: f32 = HeaderSpacing::FULL.width()
    + HEADER_TITLE_WIDTH
    + 5. * SMALL_ICON_BUTTON_WIDTH
    + 4. * BUTTON_GAP;
const FLOATING_HEADER_COMPACT_WIDTH: f32 = HeaderSpacing::FULL.width()
    - 2. * HeaderSpacing::FULL.title
    + HEADER_TITLE_WIDTH
    + SMALL_ICON_BUTTON_WIDTH;

/// The space in a header: at the bar's ends, between the islands, and at the ends of the
/// title's island and the buttons'.
#[derive(Clone, Copy, Debug, Default)]
struct HeaderSpacing {
    bar: f32,
    gap: f32,
    title: f32,
    buttons: f32,
}

impl HeaderSpacing {
    const FULL: Self = Self {
        bar: HEADER_INSET,
        gap: 6.,
        title: 6.,
        buttons: ISLAND_INSET,
    };

    const fn width(self) -> f32 {
        2. * (self.bar + self.title + self.buttons) + self.gap
    }

    /// What fits a header `width` wide beside its one button, giving up the title's space
    /// first and the bar's ends last.
    fn compact(width: f32) -> Self {
        let mut room = (width - SMALL_ICON_BUTTON_WIDTH).max(0.);
        let mut take = |sides: f32, want: f32| {
            let space = want.min(room / sides);
            room -= space * sides;
            space
        };
        Self {
            bar: take(2., Self::FULL.bar),
            buttons: take(2., Self::FULL.buttons),
            gap: take(1., Self::FULL.gap),
            title: take(2., Self::FULL.title),
        }
    }
}

/// The crossed-out speaker a muted tab shows.
fn muted_mark(color: Hsla, _theme: &Theme) -> AnyElement {
    icon("volume-off")
        .flex_none()
        .size(px(13.))
        .text_color(color.opacity(0.8))
        .into_any_element()
}

pub(super) fn state_color(state: ProgramState, theme: &Theme) -> Hsla {
    match state {
        ProgramState::Blocked => theme.secondary,
        ProgramState::Error => theme.error,
        ProgramState::Done => theme.tertiary,
        ProgramState::Working => theme.primary,
        ProgramState::Idle => theme.text_muted,
    }
}

/// Selection lifts the label; collapsing dims it against its own host surface.
fn disclosure_color(
    theme: &Theme,
    surface: gpui::Hsla,
    selected: bool,
    expanded: bool,
) -> gpui::Hsla {
    let label = if selected {
        theme.text_muted.blend(theme.text.opacity(0.5))
    } else {
        theme.text_muted
    };
    if expanded {
        label
    } else {
        surface.blend(label.opacity(0.75))
    }
}

/// A program's status, as Rex marks it: dots that light in turn while it works, and a
/// dot and its word when it needs the user, hopping now and then until it gets attention.
fn activity_mark(
    state: ProgramState,
    badge: &'static str,
    motion: &StatusMotion,
    theme: &Theme,
) -> AnyElement {
    if state == ProgramState::Working {
        return working_dots(motion, theme);
    }
    let tint = state_color(state, theme);
    let mut mark = div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .child(dot(tint, 7.));
    if matches!(
        state,
        ProgramState::Blocked | ProgramState::Error | ProgramState::Done
    ) {
        mark = mark.child(div().text_size(px(11.)).text_color(tint).child(badge));
    }
    if matches!(state, ProgramState::Blocked | ProgramState::Error)
        && let Some(hop) = motion.hop()
    {
        mark = mark.top(px(-hop));
    }
    mark.into_any_element()
}

fn working_dots(motion: &StatusMotion, theme: &Theme) -> AnyElement {
    let dots = (0..3).map(|index| {
        let opacity = motion.dot_opacity(index).unwrap_or(0.6);
        dot(theme.text, 4.).opacity(opacity)
    });
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.5))
        .px(px(2.))
        .children(dots)
        .into_any_element()
}

impl Workspace {
    /// Where a tab (`tab:ID`, or `side-tab:ID` in the sidebar) or a pane header's title
    /// (`header:BLOCK`) was last drawn, in window coordinates.
    pub fn element_bounds(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.element_bounds
            .get(key)
            .or_else(|| self.drawn_bounds.get(key))
            .copied()
    }

    /// Records where its parent is drawn under `key`; the parent must be `relative`.
    fn track_bounds(&self, key: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let in_sidebar = self.sidebar_bounds.drawing.get();
        canvas(
            move |bounds, _, cx| {
                entity.update(cx, |ws, cx| {
                    ws.element_bounds.insert(key.clone(), bounds);
                    if in_sidebar {
                        ws.sidebar_bounds.bounds.insert(key.clone(), bounds);
                    }
                    if ws.sidebar_scroll_pending && ws.sidebar_scroll_target.as_ref() == Some(&key)
                    {
                        ws.sidebar_scroll_pending = false;
                        let workspace = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            let _ = workspace
                                .update(cx, |ws, cx| ws.reveal_sidebar_session(bounds, cx));
                        });
                    }
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// Where the last notice was drawn, in window coordinates.
    pub fn notice_bounds(&self) -> Option<Bounds<Pixels>> {
        self.notice_area
    }

    /// Start the dismissal timer for a notice that just appeared. The notice stays while the
    /// pointer is on it, and a replacement starts over.
    fn time_notice(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.notice.clone() else {
            self.notice_timer = None;
            return;
        };
        if self
            .notice_timer
            .as_ref()
            .is_some_and(|(timed, _)| *timed == message)
        {
            return;
        }
        let shown_for = notice_duration(&message);
        let timed = message.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut wait = shown_for;
            loop {
                cx.background_executor().timer(wait).await;
                let Ok(done) = this.update(cx, |ws, cx| {
                    if ws.notice.as_ref() != Some(&timed) {
                        return true;
                    }
                    if ws.notice_hovered {
                        return false;
                    }
                    ws.notice = None;
                    cx.notify();
                    true
                }) else {
                    return;
                };
                if done {
                    return;
                }
                wait = NOTICE_LINGER;
            }
        });
        self.notice_timer = Some((message, task));
    }

    fn toggle_notice_details(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self
            .notice
            .as_ref()
            .filter(|message| notice_summary(message).is_some())
        else {
            return;
        };
        self.collapsed_notice =
            (self.collapsed_notice.as_ref() != Some(message)).then(|| message.clone());
        cx.notify();
    }

    /// The innermost active key mode.
    pub fn active_mode(&self) -> Option<String> {
        let copy = self
            .focused
            .as_deref()
            .and_then(|block| self.host().handle.pane(block))
            .is_some_and(|pane| pane.in_copy_mode());
        if copy {
            Some("copy".into())
        } else {
            self.modes.last().cloned()
        }
    }

    /// How many keys of a sequence are waiting for the rest.
    pub fn pending_keys(&self) -> usize {
        self.pending.len()
    }

    /// The active mode, and the keys that can follow a started sequence.
    /// Whether the next keys of a sequence are listed now, for tests.
    pub fn showing_key_hints(&self) -> bool {
        self.settings.terminal.key_hints && !self.pending.is_empty()
    }

    fn key_hint(&self, theme: &Theme) -> Option<AnyElement> {
        let mode = self.active_mode();
        // The pane draws its own mode badge; only the sequence hint belongs here.
        let badge = mode.as_deref().filter(|&mode| mode != "copy");
        let hints = self.settings.terminal.key_hints && !self.pending.is_empty();
        if badge.is_none() && !hints {
            return None;
        }
        let mut pill = div()
            .absolute()
            .bottom(px(16.))
            .right(px(16.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(10.))
            .max_w(px(420.))
            .rounded(theme.radius())
            .bg(theme.surface_high)
            .when(theme.popup_borders, |d| {
                d.border(theme.border_width).border_color(theme.border)
            })
            .when(theme.popup_shadows, |d| d.shadow_lg())
            .text_size(px(12.));
        if let Some(mode) = badge {
            pill = pill.child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .px(px(6.))
                            .rounded(theme.radius_small())
                            .bg(theme.primary)
                            .text_color(theme.on_primary)
                            .child(mode.to_owned()),
                    )
                    .child(div().text_color(theme.text_muted).child("Esc leaves")),
            );
        }
        if hints {
            let typed = self.pending.len();
            for binding in self
                .keymap
                .continuations(mode.as_deref(), &self.pending)
                .into_iter()
                .take(12)
            {
                let title = super::actions::find(&binding.action)
                    .map(|a| a.title.to_owned())
                    .or_else(|| {
                        self.keymap
                            .actions
                            .iter()
                            .find(|a| a.name == binding.action)
                            .and_then(|a| a.title.clone())
                    })
                    .unwrap_or_else(|| binding.action.clone());
                pill = pill.child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            div()
                                .min_w(px(70.))
                                .text_color(theme.primary)
                                .child(keymap::display(&binding.keys[typed..])),
                        )
                        .child(title),
                );
            }
        }
        Some(pill.into_any_element())
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(link) = self.pending_settings_link.take() {
            cx.spawn_in(window, async move |this, cx| {
                let _ = this.update_in(cx, |ws, window, cx| {
                    if let Err(error) = ws.open_settings_link(&link, window, cx) {
                        ws.notice = Some(error);
                    }
                });
            })
            .detach();
        }
        self.window_active = window.is_window_active();
        if self.status_motion(cx).moving() {
            self.keep_status_moving(cx);
        }
        let translucent = self.settings.interface.translucent();
        window.set_background_appearance(if translucent {
            gpui::WindowBackgroundAppearance::Blurred
        } else {
            gpui::WindowBackgroundAppearance::Opaque
        });
        if self.settings_changed.take() {
            self.share_settings(cx);
        }
        if self.state_changed.take() {
            self.share_state(cx);
        }
        // Tabs and headers record where they're drawn again this frame; until then, reads
        // see the last frame's.
        self.drawn_bounds = std::mem::take(&mut self.element_bounds);
        self.settle_session_preview();
        let theme = Theme::get(cx).clone();
        let mut model = self.model();
        let loading_tab = self.apply_presented_tab(&mut model);
        let edge = self.settings.interface.sidebar_edge;
        let horizontal = edge.horizontal();
        let floats = self.sidebar_floats();
        self.reveal.window = window.viewport_size();
        if !floats {
            self.reveal.sidebar = false;
            self.reveal.slide = None;
            self.reveal.glow = 0.;
        }
        // An always-shown sidebar slides in and out beside the panes; one that isn't floats
        // over them while it's revealed.
        let docked_shown = !floats && self.settings.interface.sidebar;
        let slide = self.sidebar_slide(docked_shown, cx);
        let docked_drawn = docked_shown || slide.is_some_and(|(showing, _)| !showing);
        let floating_drawn = floats && (self.reveal.sidebar || self.sidebar_sliding_out());
        let sidebar_drawn = docked_drawn || floating_drawn;
        let sessions_shown = self.settings.interface.view_shown(SidebarView::Sessions);
        let sidebar_target = (sidebar_drawn && sessions_shown)
            .then(|| {
                model
                    .selected
                    .as_ref()
                    .map(|id| format!("session:{}:{id}", self.active))
            })
            .flatten();
        if self.sidebar_scroll_target != sidebar_target {
            self.sidebar_scroll_pending = sidebar_target.is_some();
            self.sidebar_scroll_target = sidebar_target;
        }
        let sidebar_width = self.sidebar_width();
        let bar_height = self.sidebar_bar_height();
        // A sidebar replayed from its cache doesn't record where its elements are, so they
        // stay where it last drew them.
        if sidebar_drawn {
            let kept = self.sidebar_bounds.bounds.clone();
            self.element_bounds.extend(kept);
        } else {
            self.sidebar_bounds.bounds.clear();
        }
        let content = sidebar_drawn.then(|| {
            self.sidebar_view
                .clone()
                .cached(gpui::StyleRefinement::default().size_full())
                .into_any_element()
        });
        let (docked, floating) = if floating_drawn {
            (None, content)
        } else {
            (content, None)
        };
        let docked = docked.map(|content| {
            let frame = div().relative().flex().flex_none().child(content).map(|d| {
                if horizontal {
                    d.w_full().h(px(bar_height))
                } else {
                    d.flex_col().h_full().w(px(sidebar_width))
                }
            });
            // Sliding in or out, the sidebar grows or shrinks across its edge; its contents
            // stay their size and are cut off.
            match slide {
                Some((showing, moves)) => {
                    let style = self.settings.interface.animation;
                    let full = if horizontal {
                        bar_height
                    } else {
                        sidebar_width
                    };
                    div()
                        .flex_none()
                        .overflow_hidden()
                        .map(|d| if horizontal { d.w_full() } else { d.h_full() })
                        .child(frame)
                        .with_animation(
                            ("sidebar-slide", moves as usize),
                            gpui::Animation::new(style.duration().unwrap_or_default())
                                .with_easing(motion::easing(style)),
                            move |el, t| {
                                let shown = if showing { t } else { 1. - t };
                                if horizontal {
                                    el.h(px(full * shown))
                                } else {
                                    el.w(px(full * shown))
                                }
                            },
                        )
                        .into_any_element()
                }
                None => frame.into_any_element(),
            }
        });
        let (panes, shared_actions) = if loading_tab {
            let previous_available = model
                .view()
                .is_some_and(|view| view.active_window_id.is_some());
            let (previous, shared_actions) = if previous_available {
                let (panes, shared_actions) = self.render_panes(&model, window, &theme, cx);
                (Some(panes), shared_actions)
            } else {
                (None, false)
            };
            let area = div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .children(previous)
                .bg(theme.background)
                .child(self.render_tab_wait(previous_available, &theme, cx))
                .into_any_element();
            (area, shared_actions)
        } else {
            self.render_panes(&model, window, &theme, cx)
        };
        // With sessions only in the sidebar, the selected one's tabs run above the panes,
        // or float down over them on hover.
        let floating_strip = (self.tab_strip_floats() && self.tab_strip_drawn())
            .then(|| self.render_floating_tab_strip(&model, window, &theme, cx));
        let panes = if self.tab_strip_floats() {
            let glow = self.render_strip_glow(&theme, window, cx);
            div()
                .relative()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(panes)
                .children(glow)
                .into_any_element()
        } else if self.tabs_above() {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(self.render_tab_strip(&model, window, &theme, cx))
                .child(panes)
                .into_any_element()
        } else {
            panes
        };
        // The sidebar's surface spans the window, so the panes sit on it.
        let row = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(horizontal, |d| d.flex_col())
            .bg(self.sidebar_surface(&theme));
        // The side sidebar's edge goes over both sides of the seam, drawn after the panes so
        // its pane side can be grabbed too. Not while the sidebar slides.
        let resize = (docked.is_some() && slide.is_none() && !horizontal)
            .then(|| self.render_sidebar_edge(edge, sidebar_width, window, &theme, cx));
        let body = match docked {
            Some(side) if matches!(edge, SidebarEdge::Right | SidebarEdge::Bottom) => {
                row.child(panes).child(side)
            }
            Some(side) => row.child(side).child(panes),
            None => row.child(panes),
        }
        .children(resize);
        let glow = self.render_sidebar_glow(&theme, window, cx);
        let floating = floating.map(|content| {
            self.render_floating_sidebar(content, sidebar_width, bar_height, window, &theme, cx)
        });
        if self.notice.is_none() {
            self.notice_area = None;
            self.notice_hovered = false;
        }
        self.time_notice(cx);
        if self.collapsed_notice != self.notice {
            self.collapsed_notice = None;
        }
        let position = self.settings.notifications.notice_position;
        // Notices keep clear of a sidebar docked along the edge they're near.
        let docked_along = |side: SidebarEdge| {
            if !floats && self.settings.interface.sidebar && edge == side {
                bar_height
            } else {
                0.
            }
        };
        let (notice_top, notice_bottom) = (
            16. + docked_along(SidebarEdge::Top),
            16. + docked_along(SidebarEdge::Bottom),
        );
        let entity = cx.entity();
        let notice = self.notice.clone().map(|message| {
            let copy_link = self.notice_forward_link(&message);
            let summary = notice_summary(&message);
            let collapsed = summary.is_some() && self.collapsed_notice.is_some();
            let visible = if collapsed {
                summary.unwrap_or(&message)
            } else {
                &message
            };
            let tracker = canvas(
                move |bounds, _, cx| entity.update(cx, |ws, _| ws.notice_area = Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0();
            let card = div()
                .id("notice")
                .occlude()
                .on_hover(cx.listener(|ws, hovered: &bool, _, _| ws.notice_hovered = *hovered))
                .relative()
                .max_w(px(440.))
                .child(tracker)
                .flex()
                .items_center()
                .gap(px(10.))
                .p(px(10.))
                .rounded(theme.radius())
                .bg(theme.surface_high)
                .border(theme.border_width)
                .border_color(if theme.popup_borders {
                    theme.border
                } else {
                    theme.overlay(0.1)
                })
                .when(theme.popup_shadows, |d| d.shadow_lg())
                .child(if copy_link.is_some() {
                    icon("world")
                        .flex_none()
                        .size(px(16.))
                        .text_color(theme.primary)
                } else {
                    icon("alert-triangle")
                        .flex_none()
                        .size(px(16.))
                        .text_color(theme.error)
                })
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(13.))
                        .when(collapsed, |d| {
                            d.overflow_hidden().text_ellipsis().whitespace_nowrap()
                        })
                        .child(visible.to_owned()),
                )
                .children(copy_link.map(|link| {
                    preferences::button("copy-forward-link", "Copy Link", false, &theme).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(link.clone()));
                        },
                    )
                }))
                .when(summary.is_some(), |card| {
                    let label = if collapsed {
                        "Expand Notice"
                    } else {
                        "Collapse Notice"
                    };
                    card.child(
                        small_icon_button(
                            "notice-disclosure",
                            if collapsed {
                                "chevron-down"
                            } else {
                                "chevron-up"
                            },
                            theme.text_muted,
                            &theme,
                            cx.listener(|ws, _, _, cx| ws.toggle_notice_details(cx)),
                        )
                        .size(px(24.))
                        .relative()
                        .focusable()
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(label)
                        .aria_expanded(!collapsed)
                        .border_2()
                        .border_color(theme.text.opacity(0.))
                        .focus_visible(|d| d.border_color(theme.primary))
                        .tooltip(crate::ui::components::tooltip(label, None))
                        .child(self.track_bounds("notice-disclosure".into(), cx)),
                    )
                })
                .child(
                    small_icon_button(
                        "dismiss-notice",
                        "x",
                        theme.text_muted,
                        &theme,
                        cx.listener(|ws, _, _, cx| {
                            ws.notice = None;
                            cx.notify();
                        }),
                    )
                    .tooltip(self.tip("client.notice.dismiss", None)),
                );
            div()
                .absolute()
                .left(px(16.))
                .right(px(16.))
                .when(position.top(), |d| d.top(px(notice_top)))
                .when(!position.top(), |d| d.bottom(px(notice_bottom)))
                .flex()
                .map(|d| match position.column() {
                    0 => d.justify_start(),
                    2 => d.justify_end(),
                    _ => d.justify_center(),
                })
                .child(card)
        });
        div()
            .id("workspace")
            .track_focus(&self.focus)
            .key_context("Workspace")
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .when(!translucent, |d| d.bg(theme.background))
            .text_color(theme.text)
            .font_family(theme.ui_font.clone())
            .capture_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(
                cx.listener(|ws, event: &gpui::ModifiersChangedEvent, _, cx| {
                    ws.tab_hint_modifiers_changed(event.modifiers, cx);
                    for pane in ws.panes.values() {
                        pane.update(cx, |pane, cx| pane.link_modifiers_changed(cx));
                    }
                }),
            )
            .on_mouse_move(cx.listener(|ws, event: &MouseMoveEvent, window, cx| {
                if !ws.drag_input_active() {
                    ws.on_mouse_move(event, window, cx);
                }
            }))
            .on_scroll(cx.listener(|ws, event, _, cx| ws.on_swipe(event, cx)))
            .child(self.drag_input(cx))
            .child(body)
            .children(shared_actions.then(|| self.floating_actions_footer(&theme, cx)))
            .children(glow)
            // Floating panels come after every glow, so no glow's bend reaches them.
            .children(floating_strip)
            .children(floating)
            .children(notice)
            .children(self.key_hint(&theme))
            .children(self.render_find(&theme, cx))
            .children(self.render_overlay(window, &theme, cx))
            .children(self.render_uploads(&theme, cx))
            .children(self.render_update(&theme, cx))
            .children(self.render_quick_look(&theme, cx))
            .children(self.render_context_menu(&theme, cx))
            .children(self.render_drag(&theme, cx))
            .children(self.moving_pane().then(dragging::grabbing_cursor))
            .children(self.resize_cursor())
            .children(self.render_ssh_question(&theme, cx))
            .children(self.render_focus_trail(window, &theme, cx))
    }
}

/// The shortest time between terminal redraws in a window in the background.
const BACKGROUND_REDRAW: Duration = Duration::from_millis(333);

/// How long a notice stays up: about three seconds as in Rex, plus reading time for
/// longer messages.
fn notice_duration(message: &str) -> std::time::Duration {
    let reading = 50 * message.chars().count() as u64;
    std::time::Duration::from_millis((3_000 + reading).min(12_000))
}

/// How long a notice lingers after the pointer leaves it.
const NOTICE_LINGER: std::time::Duration = std::time::Duration::from_millis(1_500);

fn notice_summary(message: &str) -> Option<&str> {
    let (first, _) = message.trim().split_once('\n')?;
    Some(first.trim_end())
}

#[cfg(test)]
mod notice_tests {
    use super::notice_duration;

    #[test]
    fn notices_stay_longer_for_longer_messages() {
        assert_eq!(notice_duration("Copied").as_millis(), 3_300);
        assert_eq!(notice_duration(&"x".repeat(80)).as_millis(), 7_000);
        assert_eq!(notice_duration(&"x".repeat(1_000)).as_millis(), 12_000);
    }
}

#[cfg(test)]
mod pane_inset_tests {
    use super::{Rect, pane_inset};

    #[test]
    fn tiled_gaps_are_as_wide_at_the_edges_as_between_panes() {
        let left = Rect {
            x: 0.,
            y: 0.,
            w: 0.5,
            h: 1.,
        };
        let right = Rect { x: 0.5, ..left };
        let (tiled_left, tiled_right) = (pane_inset(left, false, 8.), pane_inset(right, false, 8.));
        assert_eq!(tiled_left.right + tiled_right.left, 8.);
        assert_eq!(
            [
                tiled_left.left,
                tiled_left.top,
                tiled_left.bottom,
                tiled_right.right
            ],
            [8.; 4]
        );
        let floating = pane_inset(left, true, 8.);
        assert_eq!([floating.left, floating.right], [4.; 2]);
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn a_compact_header_fits_its_pane() {
        for width in 22..=FLOATING_HEADER_COMPACT_WIDTH as u16 {
            let width = f32::from(width);
            let spacing = HeaderSpacing::compact(width);
            assert!(
                spacing.width() + SMALL_ICON_BUTTON_WIDTH <= width + 0.01,
                "{spacing:?} in {width}px"
            );
        }
        let roomy = HeaderSpacing::compact(FLOATING_HEADER_COMPACT_WIDTH);
        assert!((roomy.width() - HeaderSpacing::FULL.width()).abs() < 0.01);
    }
}
