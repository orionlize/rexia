//! Rexia's preferences and local state.
//!
//! Preferences are saved as TOML in `$XDG_CONFIG_HOME/rexia/settings.toml`.
//! Local, system-specific state is saved in `$XDG_DATA_HOME/rexia/state.toml`.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostConfig {
    /// Stable across renames; `local` for this machine's server.
    pub id: String,
    pub label: String,
    /// A server address, as `rex -S` takes it. Empty means the local server.
    #[serde(default)]
    pub endpoint: String,
}

impl HostConfig {
    pub fn local() -> Self {
        Self {
            id: "local".into(),
            label: hostname(),
            endpoint: String::new(),
        }
    }

    pub fn is_local(&self) -> bool {
        self.endpoint.is_empty()
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|h| h.trim().to_owned())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "This computer".into())
}

/// The window edge the sidebar lies along. Along the top or bottom, its hosts, sessions and
/// tabs run across in one row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarEdge {
    #[default]
    Left,
    Right,
    /// `above` is the old toolbar layout that put tabs across the top.
    #[serde(alias = "above")]
    Top,
    Bottom,
}

impl SidebarEdge {
    /// Along the top or bottom edge.
    pub fn horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }
}

/// What color the active pane's highlight draws in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightColor {
    /// Noctalia's primary color.
    #[default]
    Accent,
    /// One of the terminal's 16 colors.
    Palette(u8),
    /// The terminal's text color.
    Text,
}

/// How the highlight reaches a newly focused pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightAnimation {
    #[default]
    Fade,
    Move,
    Instant,
}

/// Where a session's tabs are when the sidebar lies down a side: under the session in the
/// sidebar, or across the top of the panes, with only sessions in the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarTabs {
    #[default]
    Sidebar,
    Above,
}

/// When the sidebar shows: always, beside the panes; when the pointer comes near its edge,
/// floating over them; or only after Reveal Sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarBehavior {
    #[default]
    Always,
    Hover,
    Hidden,
}

/// One of the lists the sidebar can hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarView {
    /// Layouts of panes from any host.
    Workspaces,
    /// Each host's sessions and their tabs.
    Sessions,
    /// Programs that report a status.
    Activity,
}

impl SidebarView {
    pub fn title(self) -> &'static str {
        match self {
            Self::Workspaces => "Workspaces",
            Self::Sessions => "Sessions",
            Self::Activity => "Activity",
        }
    }
}

/// A view's place in the sidebar, kept while it's hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarViewEntry {
    pub view: SidebarView,
    pub shown: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneStyle {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneHeaders {
    #[default]
    Always,
    Hover,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FadeInactive {
    #[default]
    Off,
    Surface,
    Content,
    Both,
}

/// The size of session and tab titles in the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarTextSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl SidebarTextSize {
    /// Session title size, tab title size, and tab row height, in pixels.
    pub fn metrics(self) -> (f32, f32, f32) {
        match self {
            Self::Small => (10., 11., 24.),
            Self::Medium => (12., 13., 28.),
            Self::Large => (14., 15., 32.),
        }
    }
}

/// Which touchpad swipe shows or hides the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarGesture {
    /// A two-finger swipe sideways; hold Alt to scroll content sideways instead.
    #[default]
    Swipe,
    /// A swipe sideways with Alt held.
    AltSwipe,
    Off,
}

/// Which tab icons draw in their program's colors; the rest draw in the text color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabIconColor {
    #[default]
    Always,
    /// The icon of each tab's focused pane.
    ActivePanes,
    /// Every icon in the selected tab.
    ActiveTabs,
    Never,
}

/// How a colored shell icon is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellIconTheme {
    /// Its own artwork: a light glyph on a dark tile.
    #[default]
    Default,
    /// The terminal theme's foreground on its background.
    Theme,
    /// The theme's accent.
    Accent,
}

/// How panes move, the active border travels, and the sidebar shows or hides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationStyle {
    /// Quick and direct.
    Snappy,
    /// Slower, easing in and out.
    #[default]
    Natural,
    /// No motion: everything moves at once.
    Off,
}

impl AnimationStyle {
    /// How long a motion takes, or `None` when nothing animates.
    pub fn duration(self) -> Option<std::time::Duration> {
        match self {
            Self::Snappy => Some(std::time::Duration::from_millis(120)),
            Self::Natural => Some(std::time::Duration::from_millis(260)),
            Self::Off => None,
        }
    }
}

/// Where terminal text sits in a pane taller than its whole lines: the leftover part of
/// a line goes below the text (Top) or above it (Bottom).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalAnchor {
    #[default]
    Top,
    Bottom,
}

/// Whether links that launch other apps, such as ssh://, open on ctrl+click.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppLinks {
    #[default]
    Ask,
    Always,
    Never,
}

/// A color for selected text or behind it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionColor {
    /// The terminal theme's selection color.
    #[default]
    Theme,
    /// The interface's accent.
    Accent,
    /// Text keeps the colors its program gave it (foreground only).
    Keep,
    /// One of the 16 terminal colors.
    Palette(u8),
}

/// How selections look: their colors, corners, and the shine that confirms a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectionLook {
    pub foreground: SelectionColor,
    pub background: SelectionColor,
    pub rounded: bool,
    pub copy_animation: bool,
}

impl Default for SelectionLook {
    fn default() -> Self {
        Self {
            foreground: SelectionColor::Theme,
            background: SelectionColor::Theme,
            rounded: false,
            copy_animation: true,
        }
    }
}

/// The effect cursor shaders draw behind a cursor that jumps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShader {
    #[default]
    Warp,
    Sweep,
    Comet,
    Blaze,
    Tapered,
    Rainbow,
    Gradient,
    Frozen,
}

/// Whether a program's background colors reach into the padding around its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaddingFill {
    #[default]
    Off,
    /// While a full-screen program runs, along each edge that has one color.
    Automatic,
    /// Every edge cell's color, whatever is running.
    Always,
}

/// Which of bold and italic text draws in its style; the rest draws plain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextStyles {
    #[default]
    Both,
    BoldOnly,
    ItalicOnly,
    Neither,
}

impl TextStyles {
    pub fn bold(self) -> bool {
        matches!(self, Self::Both | Self::BoldOnly)
    }

    pub fn italic(self) -> bool {
        matches!(self, Self::Both | Self::ItalicOnly)
    }
}

/// How fast cursors blink when their program asks for a blinking cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlinkSpeed {
    Off,
    Slow,
    #[default]
    Normal,
    Fast,
    Custom,
}

/// How glyph edges are antialiased. GPUI applies one mode to all of rexia's text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSmoothing {
    /// Gray edges, as Ghostty draws them. Crisp at any scale and on any panel.
    #[default]
    Grayscale,
    /// LCD edges that address each color subpixel. Sharper only on a low-density
    /// display with horizontal RGB or BGR stripes; colored fringes elsewhere.
    Subpixel,
}

/// Which terminal provider server Rexia targets.
///
/// Linux additionally supports `foot` alongside `ghostty`. Currently Rexia connects to
/// Rex servers using `ghostty-vt` snapshots; runtime switching to a `foot` backend is
/// not wired up yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalProvider {
    #[default]
    Ghostty,
    Foot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    /// Which terminal provider server to use (`ghostty`, or `foot` on Linux).
    pub provider: TerminalProvider,
    /// Overrides the font found in the Ghostty config or fontconfig.
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    /// The weight of ordinary terminal text, 100 to 900: a face of the font such as Light,
    /// or a step of a variable font. None draws the regular weight.
    pub font_weight: Option<u16>,
    pub line_height: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub copy_on_select: bool,
    pub selection: SelectionLook,
    /// Show the keys that can come next after the first key of a sequence.
    pub key_hints: bool,
    /// Move through history by pixels instead of whole lines.
    pub smooth_scrolling: bool,
    /// Keep scrolling after fingers leave a touchpad, slowing to a stop.
    pub inertial_scrolling: bool,
    /// Reflow text on the frame a pane changes size, without waiting for the server.
    pub smooth_resizing: bool,
    /// Experimental: pin terminal text to the top or the bottom of each pane.
    pub anchor: TerminalAnchor,
    /// List recently chosen paths first in the path browser.
    pub recent_paths: bool,
    pub app_links: AppLinks,
    /// App links chosen to always open, by scheme and host (`ssh://build`).
    pub trusted_links: Vec<String>,
    pub padding_fill: PaddingFill,
    /// Color the pane header to match the program too, while the padding fills.
    pub padding_fill_header: bool,
    /// The cursor programs get until they pick one.
    pub cursor_style: crate::rex::stream::CursorShape,
    /// Ignore programs that change the cursor's shape.
    pub force_cursor_style: bool,
    pub cursor_blink: BlinkSpeed,
    /// The time between blinks with a custom speed, in milliseconds.
    pub cursor_blink_ms: u32,
    /// The program and arguments new local terminals run; empty runs the login shell.
    pub startup_command: String,
    /// Name panes after their program and directory, not titles shells set.
    pub prefer_generated_titles: bool,
    /// Draw a trail behind the cursor when it jumps.
    pub cursor_shaders: bool,
    pub cursor_shader: CursorShader,
    /// Pixels added to (or, negative, taken from) each character's width.
    pub character_spacing: f32,
    /// Join characters like -> and != into single symbols.
    pub ligatures: bool,
    pub text_styles: TextStyles,
    pub font_smoothing: FontSmoothing,
    /// Fonts, in order, for characters the terminal font doesn't have.
    pub fallback_fonts: Vec<String>,
    /// Lift text that's too faint to read against its background.
    pub improve_contrast: bool,
    /// Map program colors to the nearest theme color (and improve contrast).
    pub theme_palette: bool,
}

impl TerminalSettings {
    /// The time between blinks, or none when cursors never blink.
    pub fn blink_interval(&self) -> Option<std::time::Duration> {
        let ms = match self.cursor_blink {
            BlinkSpeed::Off => return None,
            BlinkSpeed::Slow => 900,
            BlinkSpeed::Normal => 600,
            BlinkSpeed::Fast => 300,
            BlinkSpeed::Custom => self.cursor_blink_ms.clamp(100, 5000),
        };
        Some(std::time::Duration::from_millis(ms as u64))
    }
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            provider: TerminalProvider::Ghostty,
            font_family: None,
            font_size: None,
            font_weight: None,
            line_height: 1.0,
            padding_x: 8.,
            padding_y: 6.,
            copy_on_select: false,
            selection: SelectionLook::default(),
            key_hints: true,
            smooth_scrolling: true,
            inertial_scrolling: true,
            smooth_resizing: true,
            anchor: TerminalAnchor::Top,
            recent_paths: true,
            app_links: AppLinks::Ask,
            trusted_links: Vec::new(),
            padding_fill: PaddingFill::Off,
            padding_fill_header: true,
            cursor_style: crate::rex::stream::CursorShape::Block,
            force_cursor_style: false,
            cursor_blink: BlinkSpeed::Normal,
            cursor_blink_ms: 600,
            startup_command: String::new(),
            prefer_generated_titles: false,
            cursor_shaders: false,
            cursor_shader: CursorShader::Warp,
            character_spacing: 0.,
            ligatures: false,
            text_styles: TextStyles::Both,
            font_smoothing: FontSmoothing::Grayscale,
            fallback_fonts: Vec::new(),
            improve_contrast: false,
            theme_palette: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MinimizedCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl MinimizedCorner {
    pub fn from_position(x: f64, y: f64) -> Self {
        match (x >= 0.5, y >= 0.5) {
            (false, false) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (true, true) => Self::BottomRight,
        }
    }

    pub fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    pub fn right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InterfaceSettings {
    pub sidebar: bool,
    /// The sidebar's width in pixels, as dragged.
    pub sidebar_width: f32,
    /// Alpha of the sidebar's surface, which also lies under the panes, from 0 to 1.
    pub sidebar_opacity: f32,
    #[serde(alias = "toolbar_layout")]
    pub sidebar_edge: SidebarEdge,
    #[serde(alias = "toolbar_behavior")]
    pub sidebar_behavior: SidebarBehavior,
    pub sidebar_tabs: SidebarTabs,
    /// The sidebar shows one host at a time, with a switcher for the others.
    pub host_spaces: bool,
    /// With the tabs above the panes, whether their strip is always there or floats over
    /// the panes when the pointer comes near their top. Hidden isn't offered.
    pub tab_strip_behavior: SidebarBehavior,
    /// What the Sidebar behavior shortcut switches to from Always, and back from: the last
    /// behavior other than Always.
    pub sidebar_toggle_behavior: SidebarBehavior,
    /// How close to its edge, in pixels, the pointer brings a sidebar shown on hover.
    pub reveal_distance: f32,
    /// How far from its edge, in pixels, the glow of a sidebar shown on hover begins.
    pub glow_distance: f32,
    /// The panes bend toward the edge under a hover sidebar's glow.
    pub bend_under_glow: bool,
    /// The panes' colors split apart under a hover sidebar's glow, as through a lens.
    pub aberration_under_glow: bool,
    /// The edge Toggle Sidebar Position goes to: a side from the top or bottom, and back.
    #[serde(alias = "vertical_side")]
    pub toggle_edge: SidebarEdge,
    pub animation: AnimationStyle,
    /// Keep program status marks moving, at a lower frame rate, while the window is in the
    /// background.
    pub animate_status_in_background: bool,
    /// Terminals in a window in the background redraw at most three times a second.
    pub limit_background_redraws: bool,
    /// Experimental: Go to Anything lists every session, pane and reporting program.
    pub quick_switcher: bool,
    pub sidebar_text_size: SidebarTextSize,
    /// How far, in pixels, a vertical sidebar indents sessions under their host; tabs go
    /// twice as far.
    pub sidebar_indent: f32,
    pub sidebar_gesture: SidebarGesture,
    /// Spread or pinch over a pane to zoom or restore it, and swipe for the sidebar.
    pub trackpad_gestures: bool,
    /// Show the tab filter search bar in the sidebar.
    pub sidebar_filter: bool,
    pub tab_icon_color: TabIconColor,
    /// Legacy preference retained for config compatibility; shell icons now follow their pane.
    pub shell_icon_theme: ShellIconTheme,
    /// How many pane icons a tab shows: up to three in vertical tabs, five in horizontal.
    pub tab_icons: u8,
    pub pane_style: PaneStyle,
    pub pane_headers: PaneHeaders,
    pub minimized_corner: MinimizedCorner,
    /// Default-background alpha, from 0 (clear) to 1 (opaque); program colors stay opaque.
    pub active_pane_opacity: f32,
    pub inactive_pane_opacity: f32,
    pub highlight_active_pane: bool,
    pub highlight_color: HighlightColor,
    /// How strongly the highlight draws, from 0.2 to 1.
    pub highlight_opacity: f32,
    pub highlight_animation: HighlightAnimation,
    pub fade_inactive: FadeInactive,
    /// Fade the panes of a window that isn't focused, as inactive panes fade.
    pub fade_inactive_windows: bool,
    pub focus_follows_mouse: bool,
    /// Even out a tab's splits when a pane opens or closes, keeping dividers people place.
    pub autobalance_splits: bool,
    /// Next Session and Previous Session go through every host's sessions, not only the
    /// active host's.
    pub cycle_all_hosts: bool,
    /// The sidebar's views in order; read them with [`Self::sidebar_views`].
    pub sidebar_views: Vec<SidebarViewEntry>,
    /// From before the views had an order: Activity instead of sessions, and below them.
    /// Only read, by [`Self::adopt_older_views`].
    #[serde(rename = "activity_view", skip_serializing)]
    pub older_activity_view: bool,
    #[serde(rename = "activity_below_sessions", skip_serializing)]
    pub older_activity_below: bool,
}

impl Default for InterfaceSettings {
    fn default() -> Self {
        Self {
            sidebar: true,
            sidebar_width: 260.,
            sidebar_opacity: 1.,
            sidebar_edge: SidebarEdge::Left,
            sidebar_behavior: SidebarBehavior::Always,
            sidebar_tabs: SidebarTabs::Sidebar,
            host_spaces: false,
            tab_strip_behavior: SidebarBehavior::Always,
            sidebar_toggle_behavior: SidebarBehavior::Hover,
            reveal_distance: 24.,
            glow_distance: 96.,
            bend_under_glow: true,
            aberration_under_glow: true,
            toggle_edge: SidebarEdge::Top,
            animation: AnimationStyle::Natural,
            animate_status_in_background: true,
            limit_background_redraws: true,
            quick_switcher: false,
            sidebar_text_size: SidebarTextSize::Medium,
            sidebar_indent: 0.,
            sidebar_gesture: SidebarGesture::Swipe,
            trackpad_gestures: true,
            sidebar_filter: true,
            tab_icon_color: TabIconColor::Always,
            shell_icon_theme: ShellIconTheme::Default,
            tab_icons: 3,
            pane_style: PaneStyle::Comfortable,
            pane_headers: PaneHeaders::Always,
            minimized_corner: MinimizedCorner::default(),
            active_pane_opacity: 1.,
            inactive_pane_opacity: 1.,
            highlight_active_pane: true,
            highlight_color: HighlightColor::Accent,
            highlight_opacity: 1.0,
            highlight_animation: HighlightAnimation::Fade,
            fade_inactive: FadeInactive::Off,
            fade_inactive_windows: false,
            focus_follows_mouse: false,
            autobalance_splits: true,
            cycle_all_hosts: false,
            sidebar_views: DEFAULT_VIEWS.to_vec(),
            older_activity_view: false,
            older_activity_below: false,
        }
    }
}

const DEFAULT_VIEWS: [SidebarViewEntry; 3] = [
    SidebarViewEntry {
        view: SidebarView::Workspaces,
        shown: true,
    },
    SidebarViewEntry {
        view: SidebarView::Sessions,
        shown: true,
    },
    SidebarViewEntry {
        view: SidebarView::Activity,
        shown: false,
    },
];

impl InterfaceSettings {
    /// Every sidebar view once, in order. One the settings file doesn't name comes last, as
    /// it is by default.
    pub fn sidebar_views(&self) -> Vec<SidebarViewEntry> {
        let mut views: Vec<SidebarViewEntry> = Vec::new();
        for entry in self.sidebar_views.iter().chain(&DEFAULT_VIEWS) {
            if !views.iter().any(|known| known.view == entry.view) {
                views.push(*entry);
            }
        }
        views
    }

    pub fn view_shown(&self, view: SidebarView) -> bool {
        self.sidebar_views()
            .iter()
            .any(|entry| entry.view == view && entry.shown)
    }

    pub fn show_view(&mut self, view: SidebarView, shown: bool) {
        self.sidebar_views = self.sidebar_views();
        for entry in &mut self.sidebar_views {
            if entry.view == view {
                entry.shown = shown;
            }
        }
    }

    /// Move `view` just before the view titled `before`, hidden ones included, or last.
    pub fn move_view_before(&mut self, view: SidebarView, before: Option<&str>) {
        let mut views = self.sidebar_views();
        if let Some(from) = views.iter().position(|entry| entry.view == view) {
            let entry = views.remove(from);
            let to = views
                .iter()
                .position(|entry| Some(entry.view.title()) == before);
            views.insert(to.unwrap_or(views.len()), entry);
        }
        self.sidebar_views = views;
    }

    /// Carry over how older settings showed Activity.
    fn adopt_older_views(&mut self) {
        if std::mem::take(&mut self.older_activity_view) {
            self.show_view(SidebarView::Sessions, false);
            self.show_view(SidebarView::Activity, true);
        }
        if std::mem::take(&mut self.older_activity_below) {
            self.show_view(SidebarView::Activity, true);
        }
    }

    pub fn pane_opacity(&self, selected: bool, window_active: bool) -> f32 {
        let value = if selected && window_active {
            self.active_pane_opacity
        } else {
            self.inactive_pane_opacity
        };
        unit_opacity(value)
    }

    pub fn sidebar_opacity(&self) -> f32 {
        unit_opacity(self.sidebar_opacity)
    }

    /// Choose how the sidebar shows. Always turns on one that was toggled off; any other
    /// behavior is also what the shortcut goes back to.
    pub fn set_sidebar_behavior(&mut self, behavior: SidebarBehavior) {
        self.sidebar_behavior = behavior;
        if behavior == SidebarBehavior::Always {
            self.sidebar = true;
        } else {
            self.sidebar_toggle_behavior = behavior;
        }
    }

    /// The Sidebar behavior shortcut: from On hover or Hidden to Always for a while, and
    /// back to it on the next press.
    pub fn toggle_sidebar_behavior(&mut self) {
        if self.sidebar_behavior == SidebarBehavior::Always {
            self.sidebar_behavior = match self.sidebar_toggle_behavior {
                SidebarBehavior::Always => SidebarBehavior::Hover,
                other => other,
            };
        } else {
            self.sidebar_toggle_behavior = self.sidebar_behavior;
            self.sidebar_behavior = SidebarBehavior::Always;
            self.sidebar = true;
        }
    }

    /// Toggle Sidebar Position: from a side to the top or bottom, or back, to the edge last
    /// used there.
    pub fn toggle_sidebar_edge(&mut self) {
        let mut next = self.toggle_edge;
        if next.horizontal() == self.sidebar_edge.horizontal() {
            next = if self.sidebar_edge.horizontal() {
                SidebarEdge::Left
            } else {
                SidebarEdge::Top
            };
        }
        self.toggle_edge = self.sidebar_edge;
        self.sidebar_edge = next;
        self.sidebar = true;
    }

    /// Whether anything lets the desktop show through, so the window needs a clear background.
    pub fn translucent(&self) -> bool {
        self.pane_opacity(true, true) < 1.
            || self.pane_opacity(false, true) < 1.
            || self.sidebar_opacity() < 1.
    }
}

fn unit_opacity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        1.
    }
}

/// What rexia does when a program reports one state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateActivity {
    pub tabs: bool,
    pub notify: bool,
    pub sound: bool,
}

impl Default for StateActivity {
    fn default() -> Self {
        Self {
            tabs: true,
            notify: true,
            sound: true,
        }
    }
}

/// Where notices float in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticePosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
}

impl NoticePosition {
    pub const ALL: [NoticePosition; 6] = [
        Self::TopLeft,
        Self::TopCenter,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomCenter,
        Self::BottomRight,
    ];

    pub fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopCenter | Self::TopRight)
    }

    /// 0 for left, 1 for center, 2 for right.
    pub fn column(self) -> usize {
        match self {
            Self::TopLeft | Self::BottomLeft => 0,
            Self::TopCenter | Self::BottomCenter => 1,
            Self::TopRight | Self::BottomRight => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopCenter => "Top center",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomCenter => "Bottom center",
            Self::BottomRight => "Bottom right",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    /// Where in-app notices float in the window.
    pub notice_position: NoticePosition,
    /// Show working dots and attention badges on tabs.
    pub activity_in_tabs: bool,
    /// Desktop notifications for program status while the pane isn't in view.
    pub system_notifications: bool,
    /// The count of unseen attention on rexia's launcher icon.
    pub badge: bool,
    pub sounds: bool,
    pub sound_volume: f32,
    /// Let programs send desktop notifications with OSC 9 and OSC 777.
    pub terminal_notifications: bool,
    /// Desktop notifications about a server's built-in Tailscale: needing a sign-in,
    /// needing an admin's approval, and stopping or reporting a problem.
    pub tailscale_sign_in: bool,
    pub tailscale_approval: bool,
    pub tailscale_failures: bool,
    /// Ask GitHub once a day whether a newer rexia is out.
    pub update_checks: bool,
    pub working: StateActivity,
    pub blocked: StateActivity,
    pub error: StateActivity,
    pub done: StateActivity,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            activity_in_tabs: true,
            system_notifications: true,
            badge: true,
            sounds: false,
            sound_volume: 1.0,
            terminal_notifications: true,
            tailscale_sign_in: true,
            tailscale_approval: true,
            tailscale_failures: true,
            update_checks: true,
            notice_position: NoticePosition::BottomCenter,
            working: StateActivity {
                tabs: true,
                notify: false,
                sound: false,
            },
            blocked: StateActivity::default(),
            error: StateActivity::default(),
            done: StateActivity::default(),
        }
    }
}

impl NotificationSettings {
    pub fn for_state(&self, state: crate::rex::activity::ProgramState) -> StateActivity {
        use crate::rex::activity::ProgramState;
        match state {
            ProgramState::Working => self.working,
            ProgramState::Blocked => self.blocked,
            ProgramState::Error => self.error,
            ProgramState::Done => self.done,
            ProgramState::Idle => StateActivity {
                tabs: false,
                notify: false,
                sound: false,
            },
        }
    }
}

/// The name Rexia gives itself on a server: the chosen label, or this computer's hostname.
pub fn client_name(label: Option<&str>) -> String {
    label
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map_or_else(hostname, str::to_owned)
}

/// User configuration, saved as TOML in `$XDG_CONFIG_HOME/rexia/settings.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hosts: Vec<HostConfig>,
    /// Local image paths keyed by stable host ID; never sent to the Rex server.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub host_icons: std::collections::BTreeMap<String, PathBuf>,
    /// The label this client shows in `rex client ls`. Unset means this computer's hostname.
    pub client_label: Option<String>,
    /// Whether other clients, such as `rex do` on any connected host, may perform rexia's
    /// actions (`client.perform`). Off unless the user turns it on.
    pub remote_control: bool,
    pub interface: InterfaceSettings,
    pub terminal: TerminalSettings,
    /// Themes the interface and terminal follow instead of Noctalia.
    pub themes: crate::themes::ThemeChoice,
    pub notifications: NotificationSettings,
    /// Keys the user gave rexia's actions with Change Shortcut, replacing their defaults.
    /// An empty list leaves the action without a key.
    pub shortcuts: std::collections::BTreeMap<String, Vec<String>>,
    /// The SSH agent socket ssh asks for keys for ssh:// hosts; none leaves it to ssh.
    pub ssh_agent: Option<std::path::PathBuf>,
    /// Browser origins allowed to open Rex WebSocket streams, passed to the server when
    /// rexia starts it.
    pub web_origins: Vec<String>,
    /// The rex rexia runs for Restart Server and `rex skill`: an executable, or a source
    /// checkout holding one; none runs the rex on PATH.
    pub rex_location: Option<std::path::PathBuf>,
}

/// Local UI state, saved as TOML in `$XDG_DATA_HOME/rexia/state.toml`.
/// This changes from system to system and is kept out of `settings.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The order hosts are listed in, by ID, once someone moves one.
    pub host_order: Vec<String>,
    /// The host and session shown last, restored at launch.
    pub last_host: Option<String>,
    pub last_session: Option<String>,
    /// Paths chosen in the path browser, newest first, by host ID: every session on a
    /// host shares them. Directories end in `/`.
    pub recent_paths: std::collections::BTreeMap<String, Vec<String>>,
    /// The origins rexia last started each host's server with (by host ID), and which
    /// server process that was, so changes since show as pending.
    pub applied_origins: std::collections::BTreeMap<String, AppliedOrigins>,
    /// Muted tabs, by host ID: their window IDs. A muted tab sends no notifications or
    /// sounds and adds nothing to the launcher badge.
    pub muted_tabs: std::collections::BTreeMap<String, Vec<String>>,
    /// The newest update the user dismissed; rexia doesn't offer it again, only a newer one.
    pub dismissed_update: Option<String>,
    pub sidebar: SidebarSettings,
    /// Layouts of panes from any host, in the order the sidebar lists them.
    pub workspaces: Vec<crate::panes::Workspace>,
    /// The workspace on screen last, restored at launch; none when a session was.
    pub last_workspace: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarSettings {
    /// Limit the sidebar to connected hosts without altering the checked hosts.
    pub online_only: bool,
    /// None shows all hosts, including hosts added after the filter was set.
    pub selected_hosts: Option<BTreeSet<String>>,
    pub collapsed_hosts: BTreeSet<String>,
    /// Session IDs are scoped to the host that owns them.
    pub collapsed_sessions: BTreeMap<String, BTreeSet<String>>,
}

impl SidebarSettings {
    pub fn host_selected(&self, id: &str) -> bool {
        self.selected_hosts
            .as_ref()
            .is_none_or(|selected| selected.contains(id))
    }

    pub fn session_collapsed(&self, host: &str, session: &str) -> bool {
        self.collapsed_sessions
            .get(host)
            .is_some_and(|sessions| sessions.contains(session))
    }

    pub fn set_session_collapsed(&mut self, host: &str, session: &str, collapsed: bool) {
        if collapsed {
            self.collapsed_sessions
                .entry(host.to_owned())
                .or_default()
                .insert(session.to_owned());
        } else if let Some(sessions) = self.collapsed_sessions.get_mut(host) {
            sessions.remove(session);
            if sessions.is_empty() {
                self.collapsed_sessions.remove(host);
            }
        }
    }
}

/// Web client origins a server was started with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppliedOrigins {
    pub origins: Vec<String>,
    /// The server process that was running before the restart, until the new one is seen.
    pub before: Option<String>,
    /// The server process started with these origins, once seen.
    pub instance: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hosts: vec![HostConfig::local()],
            host_icons: Default::default(),
            client_label: None,
            remote_control: false,
            interface: InterfaceSettings::default(),
            terminal: TerminalSettings::default(),
            themes: Default::default(),
            notifications: NotificationSettings::default(),
            shortcuts: Default::default(),
            ssh_agent: None,
            web_origins: Vec::new(),
            rex_location: None,
        }
    }
}

pub fn default_path() -> PathBuf {
    config_home().join("rexia/settings.toml")
}

pub fn default_state_path() -> PathBuf {
    data_home().join("rexia/state.toml")
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
}

impl Settings {
    /// Read settings; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        let mut settings: Settings = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("couldn't read {}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.into()),
        };
        if settings.hosts.is_empty() {
            settings.hosts.push(HostConfig::local());
        }
        settings.interface.adopt_older_views();
        Ok(settings)
    }

    /// Write atomically, so a crash never leaves a half-written file.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_toml(path, self)
    }
}

impl State {
    /// Read local state; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("couldn't read {}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Read local state from `path`. Before it exists, take what an older `settings.toml`
    /// at `settings_path` kept and save it at once, before saving settings drops it there.
    pub fn load_or_migrate(path: &Path, settings_path: &Path) -> Result<Self> {
        if path.exists() {
            return Self::load(path);
        }
        let legacy = Self::load(settings_path).unwrap_or_default();
        if legacy != Self::default() {
            legacy.save(path)?;
        }
        Ok(legacy)
    }

    /// Write atomically, so a crash never leaves a half-written file.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_toml(path, self)
    }
}

fn write_toml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("toml.tmp");
    std::fs::write(&temporary, toml::to_string_pretty(value)?)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlabeled_clients_go_by_the_hostname() {
        assert_eq!(client_name(Some(" studio ")), "studio");
        assert_eq!(client_name(None), hostname());
        assert_eq!(client_name(Some("  ")), hostname());
    }

    #[test]
    fn round_trips_and_fills_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rexia/settings.toml");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        let mut settings = Settings::default();
        settings.interface.sidebar = false;
        settings.terminal.provider = TerminalProvider::Foot;
        settings.terminal.font_size = Some(13.);
        settings.hosts.push(HostConfig {
            id: "studio".into(),
            label: "studio".into(),
            endpoint: "https://studio.tail.ts.net".into(),
        });
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), settings);
        std::fs::write(&path, "[interface]\npane_headers = \"hidden\"\n").unwrap();
        let partial = Settings::load(&path).unwrap();
        assert_eq!(partial.interface.pane_headers, PaneHeaders::Hidden);
        assert!(partial.interface.sidebar);
        assert_eq!(partial.interface.active_pane_opacity, 1.);
        assert_eq!(partial.interface.inactive_pane_opacity, 1.);
        assert_eq!(partial.terminal.provider, TerminalProvider::Ghostty);
        assert_eq!(partial.hosts.len(), 1, "the local host is always there");
        std::fs::write(&path, "[notifications.done]\nsound = false\n").unwrap();
        let quiet = Settings::load(&path).unwrap();
        assert!(!quiet.notifications.done.sound);
        assert!(
            quiet.notifications.done.notify,
            "unset fields keep their defaults"
        );
        assert!(!quiet.notifications.working.notify);
    }

    #[test]
    fn the_old_toolbar_layout_becomes_the_sidebar_edge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let load = |text: &str| {
            std::fs::write(&path, text).unwrap();
            Settings::load(&path).unwrap().interface
        };
        // Tabs above the panes move into a sidebar along the top.
        let above = load(
            "[interface]\ntoolbar_layout = \"above\"\ntoolbar_behavior = \"hover\"\n\
             vertical_side = \"right\"\ntabs_fill = true\n",
        );
        assert_eq!(above.sidebar_edge, SidebarEdge::Top);
        assert_eq!(above.sidebar_behavior, SidebarBehavior::Hover);
        assert_eq!(above.toggle_edge, SidebarEdge::Right);
        let right = load("[interface]\ntoolbar_layout = \"right\"\n");
        assert_eq!(right.sidebar_edge, SidebarEdge::Right);

        let mut toggled = above.clone();
        toggled.toggle_sidebar_edge();
        assert_eq!(toggled.sidebar_edge, SidebarEdge::Right);
        toggled.toggle_sidebar_edge();
        assert_eq!(toggled.sidebar_edge, SidebarEdge::Top);
        // An old side layout remembered the same side; toggling still crosses over.
        let mut left = load("[interface]\ntoolbar_layout = \"left\"\nvertical_side = \"left\"\n");
        left.toggle_sidebar_edge();
        assert_eq!(left.sidebar_edge, SidebarEdge::Top);
        left.toggle_sidebar_edge();
        assert_eq!(left.sidebar_edge, SidebarEdge::Left);
    }

    #[test]
    fn the_behavior_shortcut_switches_to_always_and_back() {
        let mut interface = InterfaceSettings::default();
        interface.set_sidebar_behavior(SidebarBehavior::Hidden);
        interface.toggle_sidebar_behavior();
        assert_eq!(interface.sidebar_behavior, SidebarBehavior::Always);
        interface.toggle_sidebar_behavior();
        assert_eq!(interface.sidebar_behavior, SidebarBehavior::Hidden);
        // Chosen while Always, it's what the shortcut goes to.
        interface.set_sidebar_behavior(SidebarBehavior::Always);
        interface.sidebar_toggle_behavior = SidebarBehavior::Hover;
        interface.toggle_sidebar_behavior();
        assert_eq!(interface.sidebar_behavior, SidebarBehavior::Hover);
        interface.toggle_sidebar_behavior();
        assert_eq!(interface.sidebar_behavior, SidebarBehavior::Always);
        assert_eq!(interface.sidebar_toggle_behavior, SidebarBehavior::Hover);
    }

    #[test]
    fn choosing_always_shows_a_sidebar_that_was_toggled_off() {
        let mut interface = InterfaceSettings {
            sidebar: false,
            ..Default::default()
        };
        interface.set_sidebar_behavior(SidebarBehavior::Hover);
        assert!(!interface.sidebar);
        interface.set_sidebar_behavior(SidebarBehavior::Always);
        assert!(interface.sidebar);
    }

    #[test]
    fn sidebar_views_keep_their_order_and_carry_over() {
        let shown = |interface: &InterfaceSettings| -> Vec<SidebarView> {
            let views = interface.sidebar_views().into_iter();
            views.filter(|e| e.shown).map(|e| e.view).collect()
        };
        let mut interface = InterfaceSettings::default();
        interface.show_view(SidebarView::Workspaces, false);
        assert_eq!(shown(&interface), [SidebarView::Sessions]);
        interface.show_view(SidebarView::Activity, true);
        interface.move_view_before(SidebarView::Activity, Some("Workspaces"));
        assert_eq!(
            shown(&interface),
            [SidebarView::Activity, SidebarView::Sessions]
        );
        // A hidden view keeps its place, and one the file leaves out comes back.
        interface.show_view(SidebarView::Activity, false);
        interface.show_view(SidebarView::Activity, true);
        assert_eq!(shown(&interface)[0], SidebarView::Activity);
        interface.sidebar_views.clear();
        let defaults = [SidebarView::Workspaces, SidebarView::Sessions];
        assert_eq!(shown(&interface), defaults);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        for (older, expected) in [
            (
                "activity_view = true",
                vec![SidebarView::Workspaces, SidebarView::Activity],
            ),
            (
                "activity_below_sessions = true",
                vec![
                    SidebarView::Workspaces,
                    SidebarView::Sessions,
                    SidebarView::Activity,
                ],
            ),
        ] {
            std::fs::write(&path, format!("[interface]\n{older}\n")).unwrap();
            let settings = Settings::load(&path).unwrap();
            assert_eq!(shown(&settings.interface), expected, "{older}");
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap(), settings);
        }
    }

    #[test]
    fn sidebar_defaults_and_empty_selection_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(
            &path,
            "[notifications]\neach_process = false\ninclude_idle = true\n[interface]\nactivity_by_priority = false\n",
        )
        .unwrap();
        let settings = Settings::load(&path).unwrap();
        assert_eq!(settings, Settings::default());
        settings.save(&path).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("each_process"));
        assert!(!saved.contains("include_idle"));
        assert!(!saved.contains("activity_by_priority"));

        let mut state = State::default();
        assert!(state.sidebar.host_selected("new-host"));
        state.sidebar.selected_hosts = Some(BTreeSet::new());
        state.sidebar.set_session_collapsed("local", "s", true);
        let state_path = dir.path().join("state.toml");
        state.save(&state_path).unwrap();
        let saved = State::load(&state_path).unwrap();
        assert!(!saved.sidebar.host_selected("new-host"));
        assert!(saved.sidebar.session_collapsed("local", "s"));
        assert!(!saved.sidebar.session_collapsed("remote", "s"));
    }

    #[test]
    fn local_state_moves_out_of_older_settings() {
        let dir = tempfile::tempdir().unwrap();
        let settings_path = dir.path().join("settings.toml");
        let state_path = dir.path().join("data/state.toml");
        std::fs::write(
            &settings_path,
            "last_session = \"s\"\nhost_order = [\"b\", \"a\"]\n\
             [terminal]\nfont_size = 15.0\n\
             [sidebar]\nonline_only = true\n\
             [muted_tabs]\nlocal = [\"w\"]\n",
        )
        .unwrap();

        let state = State::load_or_migrate(&state_path, &settings_path).unwrap();
        assert_eq!(state.last_session.as_deref(), Some("s"));
        assert_eq!(state.host_order, ["b", "a"]);
        assert!(state.sidebar.online_only);
        assert_eq!(state.muted_tabs["local"], ["w"]);
        // Saved right away, so rewriting settings.toml can't lose it.
        assert_eq!(State::load(&state_path).unwrap(), state);

        let settings = Settings::load(&settings_path).unwrap();
        assert_eq!(settings.terminal.font_size, Some(15.0));
        settings.save(&settings_path).unwrap();
        let rewritten = std::fs::read_to_string(&settings_path).unwrap();
        assert!(!rewritten.contains("last_session"));
        assert!(!rewritten.contains("muted_tabs"));
        assert_eq!(
            State::load_or_migrate(&state_path, &settings_path).unwrap(),
            state
        );
    }

    #[test]
    fn no_state_file_without_older_state() {
        let dir = tempfile::tempdir().unwrap();
        let settings_path = dir.path().join("settings.toml");
        let state_path = dir.path().join("state.toml");
        std::fs::write(&settings_path, "[terminal]\nfont_size = 15.0\n").unwrap();
        let state = State::load_or_migrate(&state_path, &settings_path).unwrap();
        assert_eq!(state, State::default());
        assert!(!state_path.exists());
    }
}
