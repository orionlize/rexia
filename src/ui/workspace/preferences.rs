//! The settings page: rexia's preferences by section, applied and saved as they change.
//! Colors, corners, borders and fonts aren't here: they follow Noctalia.
use super::{
    Workspace,
    overlay::Overlay,
    segmented::{Segmented, segment},
};
use crate::settings::{
    AnimationStyle, AppLinks, SelectionColor, SidebarGesture, SidebarTextSize, TabIconColor,
};
use crate::{
    rex::stream::CursorShape,
    rex::{activity::ProgramState, host::HostCommand},
    settings::{
        BlinkSpeed, FadeInactive, FontSmoothing, HighlightAnimation, HighlightColor,
        NoticePosition, PaddingFill, PaneHeaders, PaneStyle, Settings, SidebarBehavior,
        SidebarEdge, SidebarTabs, StateActivity, TerminalProvider, TextStyles,
    },
    sound::{self, Cue},
    ui::{
        fonts,
        icons::icon,
        input::{InputEvent, TextInput},
        theme::{Theme, color},
    },
};
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, Keystroke, Pixels, SharedString, Stateful,
    Subscription, Window, anchored, deferred, div, point, prelude::*, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Interface,
    Themes,
    Terminal,
    Shortcuts,
    Notifications,
    Hosts,
    Server,
    Integrations,
    Developer,
}

impl Section {
    pub const ALL: [Section; 9] = [
        Section::Interface,
        Section::Themes,
        Section::Terminal,
        Section::Shortcuts,
        Section::Notifications,
        Section::Hosts,
        Section::Server,
        Section::Integrations,
        Section::Developer,
    ];

    /// The sidebar's groups below the server, in Rex's order.
    const GROUPS: &[&[Section]] = &[
        &[Section::Hosts],
        &[Section::Interface, Section::Themes],
        &[
            Section::Terminal,
            Section::Shortcuts,
            Section::Integrations,
            Section::Notifications,
        ],
        &[Section::Developer],
    ];

    /// The terminal color each section's tile takes, so the sidebar reads by color as Rex's.
    fn tint(self) -> usize {
        match self {
            Section::Server => 5,
            Section::Hosts => 4,
            Section::Interface => 6,
            Section::Themes => 5,
            Section::Terminal => 2,
            Section::Shortcuts => 8,
            Section::Integrations => 13,
            Section::Notifications => 1,
            Section::Developer => 8,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Section::Interface => "Interface",
            Section::Themes => "Themes",
            Section::Terminal => "Terminal",
            Section::Shortcuts => "Shortcuts",
            Section::Notifications => "Notifications",
            Section::Hosts => "Client & Hosts",
            Section::Server => "Server",
            Section::Integrations => "Integrations",
            Section::Developer => "Developer",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Interface => "layout-sidebar",
            Section::Themes => "palette",
            Section::Terminal => "terminal-2",
            Section::Shortcuts => "keyboard",
            Section::Notifications => "bell",
            Section::Hosts => "server",
            Section::Server => "power",
            Section::Integrations => "command",
            Section::Developer => "file-code",
        }
    }
}

pub struct SettingsPage {
    pub section: Section,
    pub(super) label: Entity<TextInput>,
    pub(super) font: Entity<TextInput>,
    pub(super) fallbacks: Entity<TextInput>,
    /// Tailscale's preferred hostname, tags and control server, read when signing in.
    pub(super) ts_hostname: Entity<TextInput>,
    pub(super) ts_tags: Entity<TextInput>,
    pub(super) ts_control: Entity<TextInput>,
    /// A custom SSH agent socket; Enter uses it.
    pub(super) ssh_socket: Entity<TextInput>,
    /// The startup command for new local terminals; Enter applies.
    pub(super) startup: Entity<TextInput>,
    /// A browser origin pattern to allow; Enter adds it.
    pub(super) origin: Entity<TextInput>,
    /// Where a rex of your own is; Enter uses it.
    pub(super) rex_source: Entity<TextInput>,
    /// Narrows the Shortcuts page as you type.
    pub(super) shortcut_filter: Entity<TextInput>,
    /// Narrows the Themes page's strips as you type.
    pub(super) theme_filter: Entity<TextInput>,
    /// Every theme, read when the Themes page opens.
    pub(super) themes: Vec<crate::themes::Theme>,
    /// How far each of the Themes page's strips is scrolled.
    pub(super) theme_strips: [gpui::ScrollHandle; 4],
    pub(super) search: Entity<TextInput>,
    pub(super) setting_value: Entity<TextInput>,
    pub(super) setting_target: Option<String>,
    pub(super) setting_group: Option<String>,
    pub(super) setting_error: Option<String>,
    pub(super) search_selected: usize,
    _subscriptions: [Subscription; 11],
}

fn state_mut(settings: &mut Settings, state: ProgramState) -> &mut StateActivity {
    let n = &mut settings.notifications;
    match state {
        ProgramState::Blocked => &mut n.blocked,
        ProgramState::Error => &mut n.error,
        ProgramState::Done => &mut n.done,
        _ => &mut n.working,
    }
}

/// A section's icon on a tile of its color.
fn section_tile(section: Section, theme: &Theme) -> Div {
    let background = theme.terminal.ansi[section.tint()];
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(theme.radius_small())
        .bg(color(background))
        .child(icon(section.icon()).size(px(13.)).text_color(color(
            crate::ui::program_icons::tile::foreground(background),
        )))
}

/// An on/off switch with Noctalia's corners: the accent when on, a faint track when off.
pub(super) fn switch(on: bool, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .when(on, |d| d.justify_end())
        .w(px(30.))
        .h(px(18.))
        .p(px(2.))
        .rounded(theme.radius_large())
        .when(theme.input_borders, |d| {
            d.border(theme.border_width)
                .border_color(if on { theme.primary } else { theme.border })
        })
        .bg(if on {
            theme.primary
        } else {
            theme.overlay(0.18)
        })
        .child(div().size(px(14.)).rounded(theme.radius_large()).bg(if on {
            theme.on_primary
        } else {
            theme.text.opacity(0.85)
        }))
}

pub(super) fn row(
    id: impl Into<SharedString>,
    title: &str,
    detail: &str,
    theme: &Theme,
) -> Stateful<Div> {
    row_with(id, None, title, detail, theme)
}

/// A settings row led by `leading`, such as a host's icon.
pub(super) fn row_with(
    id: impl Into<SharedString>,
    leading: Option<AnyElement>,
    title: &str,
    detail: &str,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(16.))
        .min_h(px(32.))
        .px(px(12.))
        .py(px(4.))
        .border_b_1()
        .border_color(theme.overlay(0.06))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .flex_1()
                .min_w_0()
                .children(leading)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .min_w_0()
                        .child(div().text_size(px(13.)).child(title.to_owned()))
                        .when(!detail.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.text_muted)
                                    .child(detail.to_owned()),
                            )
                        }),
                ),
        )
}

/// Rows set in one inset card, under an optional heading, as Rex's settings group them.
pub(super) fn settings_group(
    heading: Option<&'static str>,
    rows: Vec<AnyElement>,
    theme: &Theme,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .pt(px(14.))
        .children(heading.map(|text| {
            div()
                .px(px(4.))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        }))
        .child(
            div()
                .rounded(theme.radius())
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.overlay(0.06))
                .overflow_hidden()
                // Each row draws the divider below it; the card's edge replaces the last.
                .child(div().flex().flex_col().mb(px(-1.)).children(rows)),
        )
        .into_any_element()
}

/// A setting drawn as a slider: where it sits, as a fraction of the track, and how a
/// fraction sets it. Settings with a few values snap to evenly spaced stops.
#[derive(Clone, Copy)]
pub(super) struct Slider {
    fraction: f32,
    set: fn(&mut Settings, f32),
    stops: Option<u8>,
}

impl Slider {
    pub(super) fn new(fraction: f32, set: fn(&mut Settings, f32)) -> Self {
        Self {
            fraction: fraction.clamp(0., 1.),
            set,
            stops: None,
        }
    }

    pub(super) fn stops(mut self, count: u8) -> Self {
        self.stops = Some(count.max(2));
        self
    }
}

/// The slider being dragged, which follows the pointer until the button comes up.
#[derive(Clone, Copy)]
pub(crate) struct SliderDrag {
    id: &'static str,
    set: fn(&mut Settings, f32),
    stops: Option<u8>,
}

const SLIDER_WIDTH: f32 = 160.;
const SLIDER_KNOB: f32 = 14.;

/// An offset in whole pixels: signed, unless it's zero.
fn signed_px(value: f32) -> String {
    match value.round() as i32 {
        0 => "0 px".to_owned(),
        value => format!("{value:+} px"),
    }
}

/// A value between − and + buttons in one inset control.
fn stepper(
    id: &str,
    value: String,
    down: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    up: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    theme: &Theme,
) -> Div {
    // Clipping is square, so each button rounds its own outer corners to match the control.
    let step = |key: String, glyph: &'static str| {
        div()
            .id(SharedString::from(key))
            .flex()
            .items_center()
            .justify_center()
            .w(px(24.))
            .h_full()
            .cursor_pointer()
            .hover(|d| d.bg(theme.overlay(0.08)))
            .child(icon(glyph).size(px(12.)).text_color(theme.text_muted))
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.))
        .rounded(theme.radius())
        .bg(theme.overlay(0.06))
        .overflow_hidden()
        .child(
            step(format!("{id}-down"), "minus")
                .rounded_l(theme.radius())
                .on_click(down),
        )
        .child(
            div()
                .min_w(px(52.))
                .px(px(6.))
                .flex()
                .justify_center()
                .text_size(px(12.5))
                .child(value),
        )
        .child(
            step(format!("{id}-up"), "plus")
                .rounded_r(theme.radius())
                .on_click(up),
        )
}

pub(super) fn button(
    id: impl Into<SharedString>,
    label: &str,
    filled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.))
        .min_w(px(28.))
        .px(px(10.))
        .rounded(theme.radius_small())
        .text_size(px(13.))
        .cursor_pointer()
        .when(filled, |d| d.bg(theme.primary).text_color(theme.on_primary))
        .when(!filled, |d| {
            // Without Noctalia's button border, a soft fill marks it as a button, as Rex's are.
            d.text_color(theme.text)
                .when(theme.button_borders, |d| {
                    d.border(theme.border_width).border_color(theme.border)
                })
                .when(!theme.button_borders, |d| d.bg(theme.overlay(0.08)))
                .hover(|d| d.bg(theme.overlay(0.14)))
        })
        .child(label.to_owned())
}

impl Workspace {
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = cx.new(|cx| TextInput::new(crate::settings::hostname(), cx).compact());
        if let Some(text) = self.settings.client_label.clone() {
            label.update(cx, |input, cx| input.set_text(text, cx));
        }
        let font = cx.new(|cx| TextInput::new(fonts::default_terminal_font().family, cx).compact());
        if let Some(text) = self.settings.terminal.font_family.clone() {
            font.update(cx, |input, cx| input.set_text(text, cx));
        }
        let fallbacks =
            cx.new(|cx| TextInput::new("Symbols Nerd Font, Noto Color Emoji", cx).compact());
        if !self.settings.terminal.fallback_fonts.is_empty() {
            let text = self.settings.terminal.fallback_fonts.join(", ");
            fallbacks.update(cx, |input, cx| input.set_text(text, cx));
        }
        let on_submit = |ws: &mut Workspace,
                         _: &Entity<TextInput>,
                         event: &InputEvent,
                         _: &mut Window,
                         cx: &mut Context<Workspace>| {
            if let InputEvent::Submit { .. } = event {
                ws.commit_settings_fields(cx);
            }
        };
        let startup = cx.new(|cx| TextInput::new("Default login shell", cx).compact());
        if !self.settings.terminal.startup_command.is_empty() {
            let text = self.settings.terminal.startup_command.clone();
            startup.update(cx, |input, cx| input.set_text(text, cx));
        }
        let origin = cx.new(|cx| TextInput::new("https://*.example.com", cx).compact());
        let rex_source = cx.new(|cx| TextInput::new("~/src/rex", cx).compact());
        let shortcut_filter = cx.new(|cx| TextInput::new("Filter actions and keys", cx).search());
        let theme_filter = cx.new(|cx| TextInput::new("Search themes", cx).search());
        let search = cx.new(|cx| TextInput::new("Search settings", cx).search());
        let setting_value = cx.new(|cx| TextInput::new("Value", cx).compact());
        if let Some(location) = &self.settings.rex_location {
            let text = location.display().to_string();
            rex_source.update(cx, |input, cx| input.set_text(text, cx));
        }
        let ssh_socket = cx.new(|cx| TextInput::new("/path/to/agent.sock", cx).compact());
        if let Some(socket) = &self.settings.ssh_agent {
            let text = socket.display().to_string();
            ssh_socket.update(cx, |input, cx| input.set_text(text, cx));
        }
        let subscriptions = [
            cx.subscribe_in(
                &search,
                window,
                |ws: &mut Workspace, _, event: &InputEvent, window, cx| {
                    ws.settings_search_event(event, window, cx);
                },
            ),
            cx.subscribe_in(
                &setting_value,
                window,
                |ws: &mut Workspace, _, event: &InputEvent, _, cx| {
                    if let InputEvent::Submit { .. } = event {
                        ws.submit_setting_value(cx);
                    }
                },
            ),
            cx.subscribe_in(&label, window, on_submit),
            cx.subscribe_in(&font, window, on_submit),
            cx.subscribe_in(&fallbacks, window, on_submit),
            cx.subscribe_in(
                &rex_source,
                window,
                |ws: &mut Workspace, _: &Entity<TextInput>, event: &InputEvent, _, cx| {
                    if let InputEvent::Submit { .. } = event
                        && let Some(text) = ws.rex_field_text(cx)
                    {
                        ws.choose_rex(Some(text.into()), cx);
                    }
                },
            ),
            cx.subscribe_in(
                &origin,
                window,
                |ws: &mut Workspace, input: &Entity<TextInput>, event: &InputEvent, _, cx| {
                    if let InputEvent::Submit { .. } = event {
                        let text = input.read(cx).text().to_owned();
                        match ws.add_origin(&text, cx) {
                            Ok(()) => {
                                ws.origin_error = None;
                                input.update(cx, |input, cx| input.set_text(String::new(), cx));
                            }
                            Err(why) => ws.origin_error = Some(why),
                        }
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &startup,
                window,
                |ws: &mut Workspace, input: &Entity<TextInput>, event: &InputEvent, _, cx| {
                    if let InputEvent::Submit { .. } = event {
                        let text = input.read(cx).text().trim().to_owned();
                        ws.update_settings(|s| s.terminal.startup_command = text, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &ssh_socket,
                window,
                |ws: &mut Workspace, input: &Entity<TextInput>, event: &InputEvent, _, cx| {
                    if let InputEvent::Submit { .. } = event {
                        let text = input.read(cx).text().trim().to_owned();
                        ws.choose_ssh_agent((!text.is_empty()).then(|| text.into()), cx);
                    }
                },
            ),
            cx.subscribe_in(
                &shortcut_filter,
                window,
                |_: &mut Workspace, _: &Entity<TextInput>, event: &InputEvent, _, cx| {
                    if let InputEvent::Changed(_) = event {
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &theme_filter,
                window,
                |_: &mut Workspace, _: &Entity<TextInput>, event: &InputEvent, _, cx| {
                    if let InputEvent::Changed(_) = event {
                        cx.notify();
                    }
                },
            ),
        ];
        // Keys go to the page, not the terminal underneath.
        window.focus(&self.focus, cx);
        self.overlay = Some(Overlay::Settings(Box::new(SettingsPage {
            section: Section::Interface,
            label,
            font,
            fallbacks,
            ts_hostname: cx.new(|cx| TextInput::new("rex", cx).compact()),
            ts_tags: cx.new(|cx| TextInput::new("tag:rex", cx).compact()),
            ts_control: cx.new(|cx| TextInput::new("Tailscale's own", cx).compact()),
            ssh_socket,
            startup,
            origin,
            rex_source,
            shortcut_filter,
            theme_filter,
            themes: Vec::new(),
            theme_strips: Default::default(),
            search,
            setting_value,
            setting_target: None,
            setting_group: None,
            setting_error: None,
            search_selected: 0,
            _subscriptions: subscriptions,
        })));
        cx.notify();
    }

    /// The section the settings page shows, while it's open.
    pub fn settings_section(&self) -> Option<Section> {
        match &self.overlay {
            Some(Overlay::Settings(page)) => Some(page.section),
            _ => None,
        }
    }

    pub fn show_settings_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Overlay::Settings(page)) = &mut self.overlay else {
            return;
        };
        page.section = section;
        page.setting_target = None;
        page.setting_group = None;
        page.search.update(cx, |input, cx| input.set_text("", cx));
        // The Server section asks the server about itself each time it opens, and the
        // hosts section asks the SSH agent how it is.
        if section == Section::Server {
            self.refresh_server_report(cx);
        }
        if section == Section::Hosts {
            self.refresh_ssh_agent_status(cx);
        }
        if section == Section::Integrations {
            self.refresh_agents(cx);
        }
        if section == Section::Developer {
            self.check_rex(cx);
        }
        if section == Section::Themes {
            self.reload_themes();
        }
        let Some(Overlay::Settings(page)) = &mut self.overlay else {
            return;
        };
        // A section with a field starts in it.
        let handle = match section {
            Section::Terminal => gpui::Focusable::focus_handle(page.font.read(cx), cx),
            Section::Hosts => gpui::Focusable::focus_handle(page.label.read(cx), cx),
            Section::Shortcuts => gpui::Focusable::focus_handle(page.shortcut_filter.read(cx), cx),
            Section::Themes => gpui::Focusable::focus_handle(page.theme_filter.read(cx), cx),
            _ => self.focus.clone(),
        };
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Esc closes the page; Tab and Shift-Tab move between sections.
    pub(super) fn settings_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(current) = self.settings_section() else {
            return false;
        };
        match keystroke.key.as_str() {
            "f" if keystroke.modifiers.control => {
                if let Some(Overlay::Settings(page)) = &self.overlay {
                    window.focus(&gpui::Focusable::focus_handle(page.search.read(cx), cx), cx);
                }
            }
            "escape" => self.close_overlay(window, cx),
            "tab" => {
                let index = Section::ALL.iter().position(|s| *s == current).unwrap_or(0);
                let count = Section::ALL.len();
                let step = if keystroke.modifiers.shift {
                    count - 1
                } else {
                    1
                };
                self.show_settings_section(Section::ALL[(index + step) % count], window, cx);
            }
            _ => return false,
        }
        true
    }

    /// Change settings, apply them to what's on screen, and save them.
    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        if let Some(updater) = self.updater(cx) {
            updater.update(cx, |updater, cx| {
                updater.configure(&self.settings, &self.state, cx)
            });
        }
        self.apply_settings(cx);
        self.save_settings();
        cx.notify();
    }

    /// Change local state and save it, without touching preferences.
    pub fn update_state(
        &mut self,
        change: impl FnOnce(&mut crate::settings::State),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.state);
        self.save_state();
        cx.notify();
    }

    pub(super) fn apply_settings(&mut self, cx: &mut Context<Self>) {
        crate::rex::ssh_agent::choose(self.settings.ssh_agent.clone());
        let theme = Theme::get(cx).with_choice(&self.settings.themes);
        self.apply_theme(theme, cx);
        super::apply_global_settings(&self.settings, cx);
        self.font = super::terminal_font(&self.settings);
        if self
            .font_faces
            .as_ref()
            .is_none_or(|(family, _)| *family != self.font.family)
        {
            self.font_faces = Some((self.font.family.clone(), fonts::faces(&self.font.family)));
        }
        let font = self.font.clone();
        let terminal = &self.settings.terminal;
        let padding = point(px(terminal.padding_x), px(terminal.padding_y));
        let copy_on_select = terminal.copy_on_select;
        let force_cursor = terminal.force_cursor_style.then_some(terminal.cursor_style);
        let blink = terminal.blink_interval();
        let cursor = terminal.cursor_style;
        let padding_fill = terminal.padding_fill;
        let smooth_scrolling = terminal.smooth_scrolling;
        let inertial_scrolling = terminal.inertial_scrolling;
        let smooth_resizing = terminal.smooth_resizing;
        let anchor = terminal.anchor;
        let provider = terminal.provider;
        let selection = terminal.selection;
        let cursor_shader = terminal.cursor_shaders.then_some(terminal.cursor_shader);
        let colors = crate::ui::terminal::TextColors {
            improve_contrast: terminal.improve_contrast,
            theme_palette: terminal.theme_palette,
        };
        for pane in self.panes.values() {
            pane.update(cx, |pane, cx| {
                pane.set_font(font.clone(), cx);
                pane.padding = padding;
                pane.copy_on_select = copy_on_select;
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
                cx.notify();
            });
        }
        #[cfg(target_os = "linux")]
        if provider != crate::settings::TerminalProvider::Foot {
            crate::foot::stop_shared_server();
        }
        for host in &self.hosts {
            host.handle
                .send(crate::rex::host::HostCommand::DefaultCursor(Some(cursor)));
        }
    }

    /// The focused pane's cursor as drawn: shape, whether it blinks, whether it shows.
    pub fn focused_cursor(
        &self,
        cx: &gpui::App,
    ) -> Option<(crate::rex::stream::CursorShape, bool, bool)> {
        let block = self.focused.as_ref()?;
        self.panes.get(block)?.read(cx).cursor_state()
    }

    /// Act as an input method on the focused pane: compose `text`, or commit it with
    /// `commit`. Returns where the method would put its candidate window.
    pub fn input_method(
        &mut self,
        text: &str,
        commit: bool,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        use gpui::EntityInputHandler;
        let pane = self
            .focused
            .as_ref()
            .and_then(|b| self.panes.get(b))?
            .clone();
        pane.update(cx, |pane, cx| {
            if commit {
                pane.replace_text_in_range(None, text, window, cx);
            } else {
                pane.replace_and_mark_text_in_range(None, text, None, window, cx);
            }
            pane.bounds_for_range(0..0, Default::default(), window, cx)
        })
    }

    /// What an input method is composing in the focused pane.
    pub fn focused_preedit(&self, cx: &gpui::App) -> Option<String> {
        let block = self.focused.as_ref()?;
        self.panes.get(block)?.read(cx).preedit().map(str::to_owned)
    }

    /// The color the focused pane draws a cell's text in.
    pub fn focused_text_color(&self, row: usize, col: usize, cx: &gpui::App) -> Option<u32> {
        let block = self.focused.as_ref()?;
        self.panes.get(block)?.read(cx).drawn_text_color(row, col)
    }

    /// The Kitty graphics drawn in the focused pane: image ID and area within the grid.
    pub fn focused_images(&self, cx: &gpui::App) -> Vec<(u32, gpui::Bounds<gpui::Pixels>)> {
        self.focused
            .as_ref()
            .and_then(|block| self.panes.get(block))
            .map(|pane| pane.read(cx).image_areas())
            .unwrap_or_default()
    }

    /// The program colors filling the focused pane's padding, and its header's color.
    pub fn focused_padding_fill(&self, cx: &gpui::App) -> Option<(Vec<u32>, Option<u32>)> {
        let block = self.focused.as_ref()?;
        let pane = self.panes.get(block)?.read(cx);
        Some((pane.padding_fill_colors(), pane.header_fill()))
    }

    /// Keep `block`'s pane from asking the server for a new size for `hold`, as moving
    /// panes do, for tests.
    pub fn hold_pane_size(&self, block: &str, hold: std::time::Duration, cx: &mut gpui::App) {
        if let Some(pane) = self.panes.get(block) {
            pane.update(cx, |pane, _| {
                pane.hold_size_until(std::time::Instant::now() + hold)
            });
        }
    }

    /// The Source directory field's text, with `~` expanded; `None` when it's empty.
    pub fn rex_field_text(&self, cx: &gpui::App) -> Option<String> {
        let Some(Overlay::Settings(page)) = &self.overlay else {
            return None;
        };
        let text = page.rex_source.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return None;
        }
        Some(match (text.strip_prefix("~/"), std::env::var("HOME")) {
            (Some(rest), Ok(home)) => format!("{home}/{rest}"),
            _ => text,
        })
    }

    /// The pane showing `block`, for tests.
    pub fn terminal_for(&self, block: &str) -> Option<Entity<crate::ui::terminal::TerminalPane>> {
        self.panes.get(block).cloned()
    }

    /// The focused pane, for tests.
    pub fn focused_terminal(&self) -> Option<Entity<crate::ui::terminal::TerminalPane>> {
        self.panes.get(self.focused.as_ref()?).cloned()
    }

    /// The focused pane's character cell width, in pixels.
    pub fn focused_cell_width(&self, cx: &gpui::App) -> Option<f32> {
        let block = self.focused.as_ref()?;
        let cell = self.panes.get(block)?.read(cx).cell_size()?;
        Some(f32::from(cell.width))
    }

    /// Step the focused pane's cursor blink, as its timer would.
    pub fn blink_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(pane) = self.focused.as_ref().and_then(|b| self.panes.get(b)) {
            pane.update(cx, |pane, cx| pane.blink_tick(cx));
        }
    }

    /// Apply what was typed into the page's fields: the client label and the font.
    pub(super) fn commit_settings_fields(&mut self, cx: &mut Context<Self>) {
        let Some(Overlay::Settings(page)) = &self.overlay else {
            return;
        };
        let text = |input: &Entity<TextInput>| {
            let text = input.read(cx).text().trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        let label = text(&page.label);
        let font = text(&page.font);
        let fallbacks: Vec<String> = page
            .fallbacks
            .read(cx)
            .text()
            .split(',')
            .map(|f| f.trim().to_owned())
            .filter(|f| !f.is_empty())
            .collect();
        if label != self.settings.client_label {
            let name = crate::settings::client_name(label.as_deref());
            for host in &self.hosts {
                host.handle.send(HostCommand::SetLabel(Some(name.clone())));
            }
            self.identity.label = Some(name);
        }
        if label == self.settings.client_label
            && font == self.settings.terminal.font_family
            && fallbacks == self.settings.terminal.fallback_fonts
        {
            return;
        }
        self.update_settings(
            move |s| {
                s.client_label = label;
                s.terminal.font_family = font;
                s.terminal.fallback_fonts = fallbacks;
            },
            cx,
        );
    }

    /// The terminal font the panes use.
    pub fn terminal_font_size(&self) -> f32 {
        self.font.size
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn toggle_row(
        &self,
        id: &'static str,
        title: &str,
        detail: &str,
        get: fn(&Settings) -> bool,
        set: fn(&mut Settings, bool),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = get(&self.settings);
        row(id, title, detail, theme)
            .relative()
            .cursor_pointer()
            .child(self.track_bounds(format!("setting:{id}"), cx))
            .child(switch(on, theme))
            .children(self.reset_setting_control(id, theme, cx))
            .on_click(cx.listener(move |ws, _, _, cx| ws.update_settings(|s| set(s, !on), cx)))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn choice_row<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        title: &str,
        detail: &str,
        options: &[(T, &'static str)],
        current: T,
        set: fn(&mut Settings, T),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A few short options sit side by side; more become a menu, as in Rex.
        let label_length: usize = options.iter().map(|(_, label)| label.len()).sum();
        let control = if options.len() <= 3 && label_length <= 24 {
            options
                .iter()
                .fold(
                    Segmented::new(id, self.settings.interface.animation, theme),
                    |control, &(value, label)| {
                        control.option(
                            label,
                            value == current,
                            cx.listener(move |ws, _, _, cx| {
                                ws.update_settings(|s| set(s, value), cx)
                            }),
                        )
                    },
                )
                .into_any_element()
        } else {
            let options: Vec<_> = options
                .iter()
                .map(|(value, label)| (*value, SharedString::from(*label)))
                .collect();
            self.choice_menu(id, &options, current, set, theme, cx)
        };
        row(id, title, detail, theme)
            .child(control)
            .children(self.reset_setting_control(id, theme, cx))
            .into_any_element()
    }

    /// A button showing the current option that opens a menu of them all.
    pub(super) fn choice_menu<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        options: &[(T, SharedString)],
        current: T,
        set: fn(&mut Settings, T),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.settings_choice == Some(id);
        let shown = options
            .iter()
            .find(|(value, _)| *value == current)
            .map_or(SharedString::default(), |(_, label)| label.clone());
        let menu = open.then(|| {
            let rows = options.iter().enumerate().map(|(index, (value, label))| {
                let value = *value;
                div()
                    .id(SharedString::from(format!("{id}-{index}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mx(px(5.))
                    .px(px(9.))
                    .h(px(28.))
                    .rounded(theme.radius())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.overlay(0.08)))
                    .child(
                        icon("check")
                            .flex_none()
                            .size(px(14.))
                            .text_color(theme.text)
                            .when(value != current, |d| d.invisible()),
                    )
                    .child(label.clone())
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.settings_choice = None;
                        ws.update_settings(|s| set(s, value), cx)
                    }))
            });
            div().absolute().top_full().right_0().child(
                deferred(
                    anchored()
                        .anchor(gpui::Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}-menu")))
                                .occlude()
                                .mt(px(4.))
                                .min_w(px(180.))
                                .flex()
                                .flex_col()
                                .py(px(5.))
                                .bg(theme.surface_highest)
                                .rounded(theme.radius())
                                .border(theme.border_width)
                                .border_color(if theme.popup_borders {
                                    theme.border
                                } else {
                                    theme.overlay(0.1)
                                })
                                .when(theme.popup_shadows, |d| d.shadow_lg())
                                .text_size(px(13.))
                                .text_color(theme.text)
                                .on_mouse_down_out(cx.listener(|ws, _, _, cx| {
                                    ws.settings_choice = None;
                                    cx.notify();
                                }))
                                .children(rows),
                        ),
                )
                .with_priority(3),
            )
        });
        div()
            .id(SharedString::from(format!("{id}-choice")))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .pl(px(10.))
            .pr(px(6.))
            .rounded(theme.radius())
            .cursor_pointer()
            .text_size(px(12.5))
            .when(open, |d| d.bg(theme.overlay(0.08)))
            .hover(|d| d.bg(theme.overlay(0.06)))
            .child(shown)
            .child(icon("selector").size(px(13.)).text_color(theme.text_muted))
            .child(self.track_bounds(format!("setting-choice:{id}"), cx))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.settings_choice = (ws.settings_choice != Some(id)).then_some(id);
                cx.notify();
            }))
            .children(menu)
            .into_any_element()
    }

    /// Style, size, weight and line height side by side, as Rex groups its typography.
    /// Choosing a style, one of the font's upright faces, sets the weight.
    fn font_grid(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let faces: Vec<(u16, SharedString)> = self
            .font_faces
            .as_ref()
            .map(|(_, faces)| {
                faces
                    .iter()
                    .map(|face| (face.weight, SharedString::from(face.name.clone())))
                    .collect()
            })
            .unwrap_or_default();
        let weight = self.font.weight as u16;
        let style = if faces.is_empty() {
            div()
                .text_size(px(12.5))
                .text_color(theme.text_muted)
                .child(fonts::weight_name(weight))
                .into_any_element()
        } else {
            self.choice_menu(
                "font-style",
                &faces,
                weight,
                |s, weight| s.terminal.font_weight = Some(weight),
                theme,
                cx,
            )
        };
        let cell = |label: &'static str, control: AnyElement| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.text_muted)
                        .child(label),
                )
                .child(div().flex().child(control))
        };
        let t = &self.settings.terminal;
        div()
            .id("font-grid")
            .flex()
            .gap(px(12.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme.overlay(0.06))
            .child(cell("Style", style))
            .child(cell(
                "Size",
                stepper(
                    "font-size",
                    format!("{:.0} pt", self.font.size),
                    cx.listener(|ws, _, _, cx| {
                        ws.update_settings(
                            |s| {
                                let size = s
                                    .terminal
                                    .font_size
                                    .unwrap_or(fonts::TerminalFont::DEFAULT_SIZE);
                                s.terminal.font_size = Some((size - 1.).max(6.));
                            },
                            cx,
                        )
                    }),
                    cx.listener(|ws, _, _, cx| {
                        ws.update_settings(
                            |s| {
                                let size = s
                                    .terminal
                                    .font_size
                                    .unwrap_or(fonts::TerminalFont::DEFAULT_SIZE);
                                s.terminal.font_size = Some((size + 1.).min(72.));
                            },
                            cx,
                        )
                    }),
                    theme,
                )
                .into_any_element(),
            ))
            .child(cell(
                "Weight",
                stepper(
                    "font-weight",
                    weight.to_string(),
                    cx.listener(|ws, _, _, cx| {
                        ws.update_settings(
                            |s| {
                                let weight = s.terminal.font_weight.unwrap_or(400);
                                s.terminal.font_weight = Some(weight.saturating_sub(100).max(100));
                            },
                            cx,
                        )
                    }),
                    cx.listener(|ws, _, _, cx| {
                        ws.update_settings(
                            |s| {
                                let weight = s.terminal.font_weight.unwrap_or(400);
                                s.terminal.font_weight = Some((weight + 100).min(900));
                            },
                            cx,
                        )
                    }),
                    theme,
                )
                .into_any_element(),
            ))
            .child(cell(
                "Line height",
                stepper(
                    "line-height",
                    format!("{:.2}×", t.line_height),
                    cx.listener(|ws, _, _, cx| {
                        ws.update_settings(
                            |s| s.terminal.line_height = (s.terminal.line_height - 0.05).max(0.8),
                            cx,
                        )
                    }),
                    cx.listener(|ws, _, _, cx| {
                        ws.update_settings(
                            |s| s.terminal.line_height = (s.terminal.line_height + 0.05).min(2.0),
                            cx,
                        )
                    }),
                    theme,
                )
                .into_any_element(),
            ))
            .into_any_element()
    }

    /// A few lines in the terminal font and colors, so font changes show as they're made.
    fn font_preview(&self, theme: &Theme) -> AnyElement {
        let colors = &theme.terminal;
        let span = |text: &'static str, ansi: Option<usize>| {
            div()
                .text_color(color(ansi.map_or(colors.foreground, |i| colors.ansi[i])))
                .child(text)
        };
        let line = |spans: Vec<Div>| div().flex().whitespace_nowrap().children(spans);
        div()
            .id("font-preview")
            .px(px(12.))
            .py(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(theme.radius())
                    .bg(color(colors.background))
                    .border_1()
                    .border_color(theme.overlay(0.08))
                    .overflow_hidden()
                    .font_family(SharedString::from(self.font.family.clone()))
                    .font_weight(gpui::FontWeight(self.font.weight))
                    .text_size(px(self.font.size * 4. / 3.))
                    .child(line(vec![
                        span("~/rex ", Some(4)),
                        span("main ", Some(5)),
                        span("$ ", None),
                        span("cargo build && cargo test", None),
                    ]))
                    .child(line(vec![
                        span("   Compiling ", Some(2)),
                        span("Rexia v0.1.0", None),
                    ]))
                    .child(line(vec![
                        span("warning: ", Some(3)),
                        span("unused variable `frame`", None),
                    ]))
                    .child(line(vec![
                        span("    Finished ", Some(2)),
                        span("`dev` profile in 4.21s", None),
                    ])),
            )
            .into_any_element()
    }

    /// The terminal font family's faces, for tests.
    pub fn font_faces(&self) -> Vec<fonts::Face> {
        self.font_faces
            .as_ref()
            .map(|(_, faces)| faces.clone())
            .unwrap_or_default()
    }

    /// A row with a slider and the value it sets.
    #[allow(clippy::too_many_arguments)]
    fn slider_row(
        &self,
        id: &'static str,
        title: &str,
        detail: &str,
        value: String,
        slider: Slider,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        row(id, title, detail, theme)
            .children(self.reset_setting_control(id, theme, cx))
            .child(self.slider(id, slider, theme, cx))
            .child(
                div()
                    .w(px(44.))
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(value),
            )
            .into_any_element()
    }

    fn slider(
        &self,
        id: &'static str,
        slider: Slider,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let track = px(SLIDER_WIDTH - SLIDER_KNOB);
        let ticks = slider.stops.map(|count| {
            (0..count).map(move |index| {
                let at = index as f32 / (count - 1) as f32;
                div()
                    .absolute()
                    .left(px(SLIDER_KNOB / 2.) + track * at - px(1.))
                    .top(px(13.))
                    .w(px(2.))
                    .h(px(4.))
                    .bg(theme.overlay(0.25))
            })
        });
        div()
            .id(SharedString::from(format!("{id}-slider")))
            .relative()
            .flex_none()
            .w(px(SLIDER_WIDTH))
            .h(px(20.))
            .cursor_pointer()
            .child(self.track_bounds(format!("slider:{id}"), cx))
            .child(
                div()
                    .absolute()
                    .top(px(8.))
                    .left(px(SLIDER_KNOB / 2.))
                    .w(track)
                    .h(px(4.))
                    .rounded_full()
                    .bg(theme.overlay(0.16))
                    .child(
                        div()
                            .h_full()
                            .w(track * slider.fraction)
                            .rounded_full()
                            .bg(theme.primary),
                    ),
            )
            .children(ticks.into_iter().flatten())
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(track * slider.fraction)
                    .size(px(SLIDER_KNOB))
                    .rounded_full()
                    .bg(theme.text)
                    .shadow_sm(),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |ws, event: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let drag = SliderDrag {
                        id,
                        set: slider.set,
                        stops: slider.stops,
                    };
                    ws.slider_drag = Some(drag);
                    ws.slide_to(drag, event.position.x, cx);
                }),
            )
            .into_any_element()
    }

    /// Where a dragged host would land: after every other row whose middle is above `y`.
    fn host_drop_index(&self, from: usize, y: Pixels) -> usize {
        (0..self.hosts.len())
            .filter(|index| *index != from)
            .filter_map(|index| self.element_bounds(&format!("settings-host:{index}")))
            .filter(|row| row.center().y < y)
            .count()
    }

    /// Set the dragged slider's setting from the pointer's position along its track.
    fn slide_to(&mut self, drag: SliderDrag, x: Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.element_bounds(&format!("slider:{}", drag.id)) else {
            return;
        };
        let track = bounds.size.width - px(SLIDER_KNOB);
        let mut fraction = ((x - bounds.left() - px(SLIDER_KNOB / 2.)) / track).clamp(0., 1.);
        if let Some(count) = drag.stops {
            let steps = (count - 1) as f32;
            fraction = (fraction * steps).round() / steps;
        }
        self.update_settings(|s| (drag.set)(s, fraction), cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn stepper_row(
        &self,
        id: &'static str,
        title: &str,
        detail: &str,
        value: String,
        down: fn(&mut Settings),
        up: fn(&mut Settings),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        row(id, title, detail, theme)
            .children(self.reset_setting_control(id, theme, cx))
            .child(stepper(
                id,
                value,
                cx.listener(move |ws, _, _, cx| ws.update_settings(down, cx)),
                cx.listener(move |ws, _, _, cx| ws.update_settings(up, cx)),
                theme,
            ))
            .into_any_element()
    }

    pub(super) fn field_row(
        id: &'static str,
        title: &str,
        detail: &str,
        input: &Entity<TextInput>,
        theme: &Theme,
    ) -> AnyElement {
        row(id, title, detail, theme)
            .child(div().w(px(260.)).flex_none().child(input.clone()))
            .into_any_element()
    }

    fn interface_section(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let i = &self.settings.interface;
        vec![
            settings_group(
                Some("Appearance"),
                vec![
                    row(
                "appearance",
                "Noctalia theme",
                "Colors, corners, borders and the interface font follow it, live.",
                theme,
            )
            .child(icon("palette").size(px(18.)).text_color(theme.primary))
            .into_any_element(),
                ],
                theme,
            ),
            settings_group(
                Some("Sidebar"),
                {
                    let mut rows = vec![
                        self.choice_row(
                            "sidebar-edge",
                            "Position",
                            "",
                            &[
                                (SidebarEdge::Left, "Left"),
                                (SidebarEdge::Right, "Right"),
                                (SidebarEdge::Top, "Top"),
                                (SidebarEdge::Bottom, "Bottom"),
                            ],
                            i.sidebar_edge,
                            |s, v| {
                                if v.horizontal() != s.interface.sidebar_edge.horizontal() {
                                    s.interface.toggle_edge = s.interface.sidebar_edge;
                                }
                                s.interface.sidebar_edge = v;
                                s.interface.sidebar = true;
                            },
                            theme,
                            cx,
                        ),
                        self.choice_row(
                            "sidebar-behavior",
                            "Behavior",
                            "On hover, it floats over the panes when the pointer comes near its edge.",
                            &[
                                (SidebarBehavior::Always, "Always"),
                                (SidebarBehavior::Hover, "On hover"),
                                (SidebarBehavior::Hidden, "Hidden"),
                            ],
                            i.sidebar_behavior,
                            |s, v| s.interface.set_sidebar_behavior(v),
                            theme,
                            cx,
                        ),
                    ];
                    // While it's always shown, what the shortcut switches it to; otherwise
                    // that's the behavior chosen above.
                    if i.sidebar_behavior == SidebarBehavior::Always {
                        rows.push(self.choice_row(
                            "sidebar-toggle-behavior",
                            "Shortcut switches to",
                            "The Sidebar behavior shortcut switches between Always and this.",
                            &[
                                (SidebarBehavior::Hover, "On hover"),
                                (SidebarBehavior::Hidden, "Hidden"),
                            ],
                            i.sidebar_toggle_behavior,
                            |s, v| s.interface.sidebar_toggle_behavior = v,
                            theme,
                            cx,
                        ));
                    }
                    rows.push(self.toggle_row(
                        "host-spaces",
                        "Separate hosts into spaces",
                        "The sidebar shows one host at a time. Switch with the host icons, or swipe sideways on the sidebar.",
                        |s| s.interface.host_spaces,
                        |s, v| s.interface.host_spaces = v,
                        theme,
                        cx,
                    ));
                    // Down a side, tabs can sit under their sessions or above the panes.
                    if !i.sidebar_edge.horizontal() {
                        rows.push(self.choice_row(
                            "sidebar-tabs",
                            "Tabs",
                            "Above the panes, the sidebar lists sessions only.",
                            &[
                                (SidebarTabs::Sidebar, "In the sidebar"),
                                (SidebarTabs::Above, "Above the panes"),
                            ],
                            i.sidebar_tabs,
                            |s, v| s.interface.sidebar_tabs = v,
                            theme,
                            cx,
                        ));
                        if i.sidebar_tabs == SidebarTabs::Above {
                            rows.push(self.choice_row(
                                "tab-strip-behavior",
                                "Tab strip",
                                "On hover, it floats over the panes when the pointer comes near their top.",
                                &[
                                    (SidebarBehavior::Always, "Always"),
                                    (SidebarBehavior::Hover, "On hover"),
                                ],
                                i.tab_strip_behavior,
                                |s, v| s.interface.tab_strip_behavior = v,
                                theme,
                                cx,
                            ));
                        }
                        rows.push(self.slider_row(
                            "sidebar-indent",
                            "Indentation",
                            "How far sessions sit in from their host; tabs go twice as far.",
                            format!("{:.0} px", i.sidebar_indent),
                            Slider::new(i.sidebar_indent / 24., |s, f| {
                                s.interface.sidebar_indent = (f * 12.).round() * 2.
                            })
                            .stops(13),
                            theme,
                            cx,
                        ));
                    }
                    match i.sidebar_behavior {
                        SidebarBehavior::Always => rows.push(self.toggle_row(
                            "sidebar",
                            "Show sidebar",
                            "",
                            |s| s.interface.sidebar,
                            |s, v| s.interface.sidebar = v,
                            theme,
                            cx,
                        )),
                        SidebarBehavior::Hover => rows.extend([
                            self.slider_row(
                                "reveal-distance",
                                "Reveal distance",
                                "How close to the edge the pointer comes before the sidebar shows.",
                                format!("{:.0} px", i.reveal_distance),
                                Slider::new((i.reveal_distance - 8.) / 88., |s, f| {
                                    s.interface.reveal_distance = 8. + (f * 22.).round() * 4.
                                })
                                .stops(23),
                                theme,
                                cx,
                            ),
                            self.slider_row(
                                "glow-distance",
                                "Glow distance",
                                "How close to the edge the pointer comes before the edge starts to glow.",
                                format!("{:.0} px", i.glow_distance),
                                Slider::new((i.glow_distance - 32.) / 368., |s, f| {
                                    s.interface.glow_distance = 32. + (f * 46.).round() * 8.
                                })
                                .stops(47),
                                theme,
                                cx,
                            ),
                            self.toggle_row(
                                "bend-under-glow",
                                "Bend the panes under the glow",
                                "",
                                |s| s.interface.bend_under_glow,
                                |s, v| s.interface.bend_under_glow = v,
                                theme,
                                cx,
                            ),
                            self.toggle_row(
                                "aberration-under-glow",
                                "Chromatic aberration under the glow",
                                "",
                                |s| s.interface.aberration_under_glow,
                                |s, v| s.interface.aberration_under_glow = v,
                                theme,
                                cx,
                            ),
                        ]),
                        SidebarBehavior::Hidden => {}
                    }
                    rows.push(self.toggle_row(
                        "sidebar-filter",
                        "Show tab filter",
                        "",
                        |s| s.interface.sidebar_filter,
                        |s, v| s.interface.sidebar_filter = v,
                        theme,
                        cx,
                    ));
                    rows.extend([
                    self.slider_row(
                "sidebar-opacity",
                "Sidebar opacity",
                "The sidebar's surface also lies under and between the panes.",
                format!("{:.0}%", i.sidebar_opacity * 100.),
                Slider::new(i.sidebar_opacity, |s, f| {
                    s.interface.sidebar_opacity = (f * 20.).round() / 20.
                }),
                theme,
                cx,
            ),
                    self.slider_row(
                "sidebar-text-size",
                "Sidebar text size",
                "",
                format!("{:.0} pt", i.sidebar_text_size.metrics().1),
                Slider::new(
                    match i.sidebar_text_size {
                        SidebarTextSize::Small => 0.,
                        SidebarTextSize::Medium => 0.5,
                        SidebarTextSize::Large => 1.,
                    },
                    |s, f| {
                        s.interface.sidebar_text_size = match (f * 2.).round() as u8 {
                            0 => SidebarTextSize::Small,
                            1 => SidebarTextSize::Medium,
                            _ => SidebarTextSize::Large,
                        }
                    },
                )
                .stops(3),
                theme,
                cx,
            ),
                    self.choice_row(
                "sidebar-gesture",
                "Use a gesture to toggle the sidebar",
                "A two-finger swipe sideways shows or hides the sidebar; with Swipe, hold Alt to scroll sideways instead.",
                &[
                    (SidebarGesture::Swipe, "Swipe"),
                    (SidebarGesture::AltSwipe, "Alt-swipe"),
                    (SidebarGesture::Off, "Off"),
                ],
                i.sidebar_gesture,
                |s, v| s.interface.sidebar_gesture = v,
                theme,
                cx,
            ),
                    self.choice_row(
                "tab-icon-color",
                "Use color for tab icons",
                "",
                &[
                    (TabIconColor::Always, "Always"),
                    (TabIconColor::ActivePanes, "Active panes"),
                    (TabIconColor::ActiveTabs, "Active tabs"),
                    (TabIconColor::Never, "Never"),
                ],
                i.tab_icon_color,
                |s, v| s.interface.tab_icon_color = v,
                theme,
                cx,
            ),
                    self.stepper_row(
                "tab-icons",
                "Show tab icons",
                "Up to three down a side and five along the top or bottom.",
                i.tab_icons.to_string(),
                |s| s.interface.tab_icons = s.interface.tab_icons.saturating_sub(1),
                |s| s.interface.tab_icons = (s.interface.tab_icons + 1).min(5),
                theme,
                cx,
            ),
                    ]);
                    rows
                },
                theme,
            ),
            settings_group(
                Some("Panes"),
                vec![
                    self.choice_row(
                "pane-style",
                "Pane style",
                "",
                &[
                    (PaneStyle::Comfortable, "Comfortable"),
                    (PaneStyle::Compact, "Compact"),
                ],
                i.pane_style,
                |s, v| s.interface.pane_style = v,
                theme,
                cx,
            ),
                    self.choice_row(
                "pane-headers",
                "Pane headers",
                "On hover, a header floats over its pane when the pointer comes near the pane's top.",
                &[
                    (PaneHeaders::Always, "Always"),
                    (PaneHeaders::Hover, "On hover"),
                    (PaneHeaders::Hidden, "Hidden"),
                ],
                i.pane_headers,
                |s, v| s.interface.pane_headers = v,
                theme,
                cx,
            ),
                    self.choice_row(
                "minimized-corner", "Minimized floating windows", "",
                &[
                    (crate::settings::MinimizedCorner::TopLeft, "Top left"),
                    (crate::settings::MinimizedCorner::TopRight, "Top right"),
                    (crate::settings::MinimizedCorner::BottomLeft, "Bottom left"),
                    (crate::settings::MinimizedCorner::BottomRight, "Bottom right"),
                ],
                i.minimized_corner, |s, corner| s.interface.minimized_corner = corner, theme, cx,
            ),
                    self.slider_row(
                "active-pane-opacity",
                "Active pane background opacity",
                "The selected pane while this window is focused. Only its default background color becomes transparent.",
                format!("{:.0}%", i.active_pane_opacity * 100.),
                Slider::new(i.active_pane_opacity, |s, f| {
                    s.interface.active_pane_opacity = (f * 20.).round() / 20.
                }),
                theme,
                cx,
            ),
                    self.slider_row(
                "inactive-pane-opacity",
                "Inactive pane background opacity",
                "Other panes, including every pane in an unfocused window. Blur depends on your compositor.",
                format!("{:.0}%", i.inactive_pane_opacity * 100.),
                Slider::new(i.inactive_pane_opacity, |s, f| {
                    s.interface.inactive_pane_opacity = (f * 20.).round() / 20.
                }),
                theme,
                cx,
            ),
                    self.toggle_row(
                "highlight",
                "Highlight active pane edges",
                "",
                |s| s.interface.highlight_active_pane,
                |s, v| s.interface.highlight_active_pane = v,
                theme,
                cx,
            ),
                    self.highlight_color_row(theme, cx),
                    self.slider_row(
                "highlight-opacity",
                "Highlight opacity",
                "",
                format!("{:.0}%", i.highlight_opacity * 100.),
                // Below a fifth the highlight can't be told apart from no highlight.
                Slider::new((i.highlight_opacity - 0.2) / 0.8, |s, f| {
                    s.interface.highlight_opacity = ((0.2 + f * 0.8) * 10.).round() / 10.
                }),
                theme,
                cx,
            ),
                    self.choice_row(
                "highlight-animation",
                "Animate active pane highlight",
                "",
                &[
                    (HighlightAnimation::Fade, "Fade"),
                    (HighlightAnimation::Move, "Move"),
                    (HighlightAnimation::Instant, "Instant"),
                ],
                i.highlight_animation,
                |s, v| s.interface.highlight_animation = v,
                theme,
                cx,
            ),
                    self.choice_row(
                "fade",
                "Fade inactive panes",
                "",
                &[
                    (FadeInactive::Off, "Off"),
                    (FadeInactive::Surface, "Header"),
                    (FadeInactive::Content, "Text"),
                    (FadeInactive::Both, "Both"),
                ],
                i.fade_inactive,
                |s, v| s.interface.fade_inactive = v,
                theme,
                cx,
            ),
                    self.toggle_row(
                "fade-inactive-windows",
                "Fade panes for inactive windows",
                "",
                |s| s.interface.fade_inactive_windows,
                |s, v| s.interface.fade_inactive_windows = v,
                theme,
                cx,
            ),
                ],
                theme,
            ),
            settings_group(
                Some("Splits and Focus"),
                vec![
                    self.toggle_row(
                "focus-follows-mouse",
                "Focus follows mouse",
                "",
                |s| s.interface.focus_follows_mouse,
                |s, v| s.interface.focus_follows_mouse = v,
                theme,
                cx,
            ),
                    self.toggle_row(
                "autobalance-splits",
                "Autobalance splits",
                "Even out a tab's panes when one opens or closes. Dividers you drag or move \
                 with the keyboard stay put until Balance Splits.",
                |s| s.interface.autobalance_splits,
                |s, v| s.interface.autobalance_splits = v,
                theme,
                cx,
            ),
                ],
                theme,
            ),
            settings_group(
                Some("Keyboard and Trackpad"),
                vec![
                    self.toggle_row(
                "trackpad-gestures",
                "Use trackpad gestures",
                "Spread two fingers over a pane to zoom it and pinch to restore it, and swipe for the sidebar.",
                |s| s.interface.trackpad_gestures,
                |s, v| s.interface.trackpad_gestures = v,
                theme,
                cx,
            ),
                    self.toggle_row(
                "cycle-all-hosts",
                "Cycle sessions on all hosts",
                "Next Session and Previous Session move on to other hosts' sessions.",
                |s| s.interface.cycle_all_hosts,
                |s, v| s.interface.cycle_all_hosts = v,
                theme,
                cx,
            ),
                ],
                theme,
            ),
            settings_group(
                Some("Animation"),
                vec![
                    self.choice_row(
                "animation-style",
                "Animation style",
                "",
                &[
                    (AnimationStyle::Snappy, "Snappy"),
                    (AnimationStyle::Natural, "Natural"),
                    (AnimationStyle::Off, "Off"),
                ],
                i.animation,
                |s, v| s.interface.animation = v,
                theme,
                cx,
            ),
                    self.toggle_row(
                "background-status-motion",
                "Animate status in background windows",
                "Working and waiting marks keep moving at a lower frame rate.",
                |s| s.interface.animate_status_in_background,
                |s, v| s.interface.animate_status_in_background = v,
                theme,
                cx,
            ),
                    self.toggle_row(
                "background-redraws",
                "Redraw background windows less often",
                "Terminals in a window in the background update up to three times a second.",
                |s| s.interface.limit_background_redraws,
                |s, v| s.interface.limit_background_redraws = v,
                theme,
                cx,
            ),
                ],
                theme,
            ),
        ]
    }

    fn terminal_section(
        &self,
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = &self.settings.terminal;
        let mut groups = Vec::new();
        let mut heading = Some("Typography");
        let mut rows = vec![
            self.indexed_field_row(
                "font",
                "Terminal font",
                "Empty uses Ghostty's font or fontconfig's monospace. Enter applies.",
                &page.font,
                theme,
                cx,
            ),
            self.font_grid(theme, cx),
            self.font_preview(theme),
        ];
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Padding");
        rows = vec![
            self.stepper_row(
                "padding-x",
                "Padding X",
                "",
                format!("{:.0} px", t.padding_x),
                |s| s.terminal.padding_x = (s.terminal.padding_x - 1.).max(0.),
                |s| s.terminal.padding_x = (s.terminal.padding_x + 1.).min(48.),
                theme,
                cx,
            ),
            self.stepper_row(
                "padding-y",
                "Padding Y",
                "",
                format!("{:.0} px", t.padding_y),
                |s| s.terminal.padding_y = (s.terminal.padding_y - 1.).max(0.),
                |s| s.terminal.padding_y = (s.terminal.padding_y + 1.).min(48.),
                theme,
                cx,
            ),
            self.choice_row(
                "padding-fill",
                "Fill with program colors",
                "Let a full-screen program's background reach into the padding.",
                &[
                    (PaddingFill::Off, "Off"),
                    (PaddingFill::Automatic, "Automatic"),
                    (PaddingFill::Always, "Always"),
                ],
                t.padding_fill,
                |s, v| s.terminal.padding_fill = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "padding-fill-header",
                "Include pane header",
                "",
                |s| s.terminal.padding_fill_header,
                |s, v| s.terminal.padding_fill_header = v,
                theme,
                cx,
            ),
        ];
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Cursor");
        rows = vec![
            self.choice_row(
                "cursor-style",
                "Cursor style",
                "",
                &[
                    (CursorShape::Block, "Block"),
                    (CursorShape::Bar, "Bar"),
                    (CursorShape::Underline, "Underline"),
                ],
                t.cursor_style,
                |s, v| s.terminal.cursor_style = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "force-cursor",
                "Force style",
                "Ignore programs that change the cursor's shape.",
                |s| s.terminal.force_cursor_style,
                |s, v| s.terminal.force_cursor_style = v,
                theme,
                cx,
            ),
            self.choice_row(
                "cursor-blink",
                "Blink speed",
                "",
                &[
                    (BlinkSpeed::Off, "Off"),
                    (BlinkSpeed::Slow, "Slow"),
                    (BlinkSpeed::Normal, "Normal"),
                    (BlinkSpeed::Fast, "Fast"),
                    (BlinkSpeed::Custom, "Custom"),
                ],
                t.cursor_blink,
                |s, v| s.terminal.cursor_blink = v,
                theme,
                cx,
            ),
        ];
        if t.cursor_blink == BlinkSpeed::Custom {
            rows.push(self.stepper_row(
                "blink-interval",
                "Blink interval",
                "",
                format!("{} ms", t.cursor_blink_ms),
                |s| {
                    s.terminal.cursor_blink_ms =
                        s.terminal.cursor_blink_ms.saturating_sub(50).max(100)
                },
                |s| s.terminal.cursor_blink_ms = (s.terminal.cursor_blink_ms + 50).min(5000),
                theme,
                cx,
            ));
        }
        rows.extend(self.cursor_shader_rows(theme, cx));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Selection");
        rows.push(self.toggle_row(
            "copy-on-select",
            "Copy on select",
            "",
            |s| s.terminal.copy_on_select,
            |s, v| s.terminal.copy_on_select = v,
            theme,
            cx,
        ));
        let sel = t.selection;
        rows.push(self.selection_color_row(
            "selection-foreground",
            "Selection foreground",
            "",
            sel.foreground,
            true,
            |s, v| s.terminal.selection.foreground = v,
            theme,
            cx,
        ));
        rows.push(self.selection_color_row(
            "selection-background",
            "Selection background",
            "",
            sel.background,
            false,
            |s, v| s.terminal.selection.background = v,
            theme,
            cx,
        ));
        rows.push(self.toggle_row(
            "selection-rounded",
            "Rounded corners",
            "",
            |s| s.terminal.selection.rounded,
            |s, v| s.terminal.selection.rounded = v,
            theme,
            cx,
        ));
        rows.push(self.toggle_row(
            "copy-animation",
            "Play animation on copy",
            "",
            |s| s.terminal.selection.copy_animation,
            |s, v| s.terminal.selection.copy_animation = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Scrolling");
        rows.push(self.toggle_row(
            "smooth-scrolling",
            "Smooth scrolling",
            "Move through terminal history by pixels instead of whole lines, on a touchpad.",
            |s| s.terminal.smooth_scrolling,
            |s, v| s.terminal.smooth_scrolling = v,
            theme,
            cx,
        ));
        rows.push(self.toggle_row(
            "inertial-scrolling",
            "Inertial scrolling",
            "Keep scrolling after your fingers leave the touchpad, slowing to a stop.",
            |s| s.terminal.inertial_scrolling,
            |s, v| s.terminal.inertial_scrolling = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Resizing");
        rows.push(self.toggle_row(
            "smooth-resizing",
            "Smooth terminal resizing",
            "Reflow terminal text on the frame a pane changes size, without waiting for the server.",
            |s| s.terminal.smooth_resizing,
            |s, v| s.terminal.smooth_resizing = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Keyboard");
        rows.push(self.toggle_row(
            "key-hints",
            "Show key sequence hints",
            "",
            |s| s.terminal.key_hints,
            |s, v| s.terminal.key_hints = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Integrated path browser");
        rows.push(self.toggle_row(
            "recent-paths",
            "Show recently used paths",
            "List the paths you chose most recently first, shared by every session on a host.",
            |s| s.terminal.recent_paths,
            |s, v| s.terminal.recent_paths = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Links");
        rows.push(self.choice_row(
            "app-links",
            "Links that open apps",
            "Whether ctrl+click opens links such as ssh:// that launch another app. Web, mail and file links always open.",
            &[
                (AppLinks::Ask, "Ask"),
                (AppLinks::Always, "Always"),
                (AppLinks::Never, "Never"),
            ],
            t.app_links,
            |s, v| s.terminal.app_links = v,
            theme,
            cx,
        ));
        let trusted = &t.trusted_links;
        rows.push(
            row(
                "trusted-links",
                "Trusted links",
                if trusted.is_empty() {
                    "None yet. Always Open in the link prompt adds one."
                } else {
                    "Links chosen to always open, by app and host."
                },
                theme,
            )
            .into_any_element(),
        );
        for (index, key) in trusted.iter().enumerate() {
            let remove = key.clone();
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .pb(px(6.))
                    .child(div().flex_1().text_size(px(13.)).child(key.clone()))
                    .child(
                        button(format!("trusted-remove-{index}"), "Remove", false, theme).on_click(
                            cx.listener(move |ws, _, _, cx| {
                                let remove = remove.clone();
                                ws.update_settings(
                                    move |s| s.terminal.trusted_links.retain(|k| *k != remove),
                                    cx,
                                )
                            }),
                        ),
                    )
                    .into_any_element(),
            );
        }
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Titles");
        rows.push(self.toggle_row(
            "prefer-generated-titles",
            "Prefer generated titles",
            "Show the running program and its directory instead of titles that shells set.",
            |s| s.terminal.prefer_generated_titles,
            |s, v| s.terminal.prefer_generated_titles = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Provider");
        let providers: &[(TerminalProvider, &'static str)] = if cfg!(target_os = "linux") {
            &[
                (TerminalProvider::Ghostty, "Ghostty"),
                (TerminalProvider::Foot, "Foot"),
            ]
        } else {
            &[(TerminalProvider::Ghostty, "Ghostty")]
        };
        let provider_detail = if cfg!(target_os = "linux") {
            "Ghostty uses built-in ghostty-vt; Foot starts a private foot --server over Wayland and foot's socket protocol."
        } else {
            "Terminal provider server (Ghostty). Foot is available on Linux."
        };
        rows.push(self.choice_row(
            "provider",
            "Provider",
            provider_detail,
            providers,
            t.provider,
            |s, v| s.terminal.provider = v,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Shell");
        rows.push(self.indexed_field_row(
            "startup-command",
            "Startup command",
            "The program and arguments new terminals on this computer run, or empty for the login shell. Enter applies.",
            &page.startup,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Advanced font");
        rows.push(self.stepper_row(
            "character-spacing",
            "Character spacing",
            "",
            signed_px(t.character_spacing),
            |s| s.terminal.character_spacing = (s.terminal.character_spacing - 1.).max(-4.),
            |s| s.terminal.character_spacing = (s.terminal.character_spacing + 1.).min(16.),
            theme,
            cx,
        ));
        rows.push(self.toggle_row(
            "ligatures",
            "Ligatures",
            "Join characters like -> and != into single symbols.",
            |s| s.terminal.ligatures,
            |s, v| s.terminal.ligatures = v,
            theme,
            cx,
        ));
        rows.push(self.choice_row(
            "text-styles",
            "Render bold and italic",
            "",
            &[
                (TextStyles::Both, "Both"),
                (TextStyles::BoldOnly, "Bold"),
                (TextStyles::ItalicOnly, "Italic"),
                (TextStyles::Neither, "Neither"),
            ],
            t.text_styles,
            |s, v| s.terminal.text_styles = v,
            theme,
            cx,
        ));
        rows.push(self.choice_row(
            "font-smoothing",
            "Font smoothing",
            "Applies to all text in Rexia. Subpixel suits standard-resolution displays with RGB stripes.",
            &[
                (FontSmoothing::Grayscale, "Grayscale"),
                (FontSmoothing::Subpixel, "Subpixel"),
            ],
            t.font_smoothing,
            |s, v| s.terminal.font_smoothing = v,
            theme,
            cx,
        ));
        rows.push(self.indexed_field_row(
            "fallback-fonts",
            "Fallback fonts",
            "For characters the terminal font lacks, in order, separated by commas. Enter applies.",
            &page.fallbacks,
            theme,
            cx,
        ));
        groups.push((heading, std::mem::take(&mut rows)));
        heading = Some("Colors");
        rows.push(self.toggle_row(
            "improve-contrast",
            "Improve text contrast",
            "Lift text that's too faint to read against its background.",
            |s| s.terminal.improve_contrast,
            |s, v| s.terminal.improve_contrast = v,
            theme,
            cx,
        ));
        rows.push(self.toggle_row(
            "theme-palette",
            "Force theme palette for text",
            "Draw program colors as the nearest theme color, readable on its background.",
            |s| s.terminal.theme_palette,
            |s, v| s.terminal.theme_palette = v,
            theme,
            cx,
        ));
        groups.push((heading, rows));
        groups
            .into_iter()
            .map(|(heading, rows)| settings_group(heading, rows, theme))
            .collect()
    }

    /// The theme's selection color, the accent, (for text) the program's own colors, or one
    /// of the 16 terminal colors, as swatches.
    #[allow(clippy::too_many_arguments)]
    fn selection_color_row(
        &self,
        id: &'static str,
        title: &str,
        detail: &str,
        current: SelectionColor,
        keep: bool,
        set: fn(&mut Settings, SelectionColor),
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut named = vec![
            (SelectionColor::Theme, "Theme"),
            (SelectionColor::Accent, "Accent"),
        ];
        if keep {
            named.push((SelectionColor::Keep, "Keep program colors"));
        }
        let named = named.into_iter().fold(
            Segmented::new(id, self.settings.interface.animation, theme),
            |control, (value, label)| {
                control.option(
                    label,
                    value == current,
                    cx.listener(move |ws, _, _, cx| ws.update_settings(|s| set(s, value), cx)),
                )
            },
        );
        let swatches = (0..16u8).map(|index| {
            let chosen = current == SelectionColor::Palette(index);
            div()
                .id(SharedString::from(format!("{id}-swatch-{index}")))
                .size(px(14.))
                .rounded(theme.radius_small())
                .bg(crate::ui::theme::color(
                    theme.terminal.ansi[usize::from(index)],
                ))
                .cursor_pointer()
                .when(chosen, |d| d.border_2().border_color(theme.text))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_settings(|s| set(s, SelectionColor::Palette(index)), cx)
                }))
        });
        row(id, title, detail, theme)
            .children(self.reset_setting_control(id, theme, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_end()
                    .gap(px(6.))
                    .child(named)
                    .child(div().grid().grid_cols(8).gap(px(3.)).children(swatches)),
            )
            .into_any_element()
    }

    /// Accent, the terminal text color, or one of the 16 terminal colors, as swatches.
    fn highlight_color_row(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.interface.highlight_color;
        let named = [
            (HighlightColor::Accent, "Accent"),
            (HighlightColor::Text, "Text"),
        ];
        let named = named.into_iter().fold(
            Segmented::new("highlight-color", self.settings.interface.animation, theme),
            |control, (value, label)| {
                control.option(
                    label,
                    value == current,
                    cx.listener(move |ws, _, _, cx| {
                        ws.update_settings(|s| s.interface.highlight_color = value, cx)
                    }),
                )
            },
        );
        let swatches = (0..16u8).map(|index| {
            let chosen = current == HighlightColor::Palette(index);
            div()
                .id(SharedString::from(format!("highlight-swatch-{index}")))
                .size(px(14.))
                .rounded(theme.radius_small())
                .bg(crate::ui::theme::color(
                    theme.terminal.ansi[usize::from(index)],
                ))
                .cursor_pointer()
                .when(chosen, |d| d.border_2().border_color(theme.text))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_settings(
                        |s| s.interface.highlight_color = HighlightColor::Palette(index),
                        cx,
                    )
                }))
        });
        row("highlight-color", "Highlight color", "", theme)
            .children(self.reset_setting_control("highlight-color", theme, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_end()
                    .gap(px(6.))
                    .child(named)
                    .child(div().grid().grid_cols(8).gap(px(3.)).children(swatches)),
            )
            .into_any_element()
    }

    /// A small picture of the window: click where notices should float.
    fn notice_position_row(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.notifications.notice_position;
        let cell = |position: NoticePosition| {
            let chosen = position == current;
            div()
                .id(SharedString::from(format!("notice-{}", position.label())))
                .flex()
                .flex_1()
                .p(px(3.))
                .cursor_pointer()
                .when(position.top(), |d| d.items_start())
                .when(!position.top(), |d| d.items_end())
                .map(|d| match position.column() {
                    0 => d.justify_start(),
                    2 => d.justify_end(),
                    _ => d.justify_center(),
                })
                .child(
                    div()
                        .w(px(26.))
                        .h(px(8.))
                        .rounded(theme.radius_small())
                        .when(chosen, |d| d.bg(theme.primary))
                        .when(!chosen, |d| {
                            d.bg(theme.overlay(0.1)).hover(|d| d.bg(theme.overlay(0.2)))
                        }),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_settings(|s| s.notifications.notice_position = position, cx)
                }))
        };
        let half = |positions: &[NoticePosition]| {
            div()
                .flex()
                .flex_1()
                .children(positions.iter().map(|p| cell(*p)))
        };
        row(
            "notice-position",
            "Notification position",
            current.label(),
            theme,
        )
        .children(self.reset_setting_control("notice-position", theme, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(132.))
                .h(px(80.))
                .rounded(theme.radius_small())
                .bg(theme.background)
                .when(theme.card_borders, |d| {
                    d.border(theme.border_width).border_color(theme.border)
                })
                .child(half(&NoticePosition::ALL[..3]))
                .child(half(&NoticePosition::ALL[3..])),
        )
        .into_any_element()
    }

    fn notifications_section(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let n = &self.settings.notifications;
        let in_app = vec![self.notice_position_row(theme, cx)];
        let updates = self.update_rows(theme, cx);
        let mut activity = vec![
            self.toggle_row(
                "activity-tabs",
                "Show activity in tabs",
                "",
                |s| s.notifications.activity_in_tabs,
                |s, v| s.notifications.activity_in_tabs = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "badge",
                "Badge launcher icon",
                "In docks that support it.",
                |s| s.notifications.badge,
                |s, v| s.notifications.badge = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "sounds",
                "Play sounds",
                "",
                |s| s.notifications.sounds,
                |s, v| s.notifications.sounds = v,
                theme,
                cx,
            ),
        ];
        let system = vec![
            self.toggle_row(
                "system-notifications",
                "Show desktop notifications",
                "",
                |s| s.notifications.system_notifications,
                |s, v| s.notifications.system_notifications = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "terminal-notifications",
                "Terminal notifications",
                "Let programs send desktop notifications with OSC 9 and OSC 777.",
                |s| s.notifications.terminal_notifications,
                |s, v| s.notifications.terminal_notifications = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "tailscale-sign-in",
                "Tailscale sign-in",
                "",
                |s| s.notifications.tailscale_sign_in,
                |s, v| s.notifications.tailscale_sign_in = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "tailscale-approval",
                "Tailscale device approval",
                "",
                |s| s.notifications.tailscale_approval,
                |s, v| s.notifications.tailscale_approval = v,
                theme,
                cx,
            ),
            self.toggle_row(
                "tailscale-failures",
                "Tailscale failures",
                "",
                |s| s.notifications.tailscale_failures,
                |s, v| s.notifications.tailscale_failures = v,
                theme,
                cx,
            ),
        ];

        let volume = n.sound_volume;
        activity.push(
            row("volume", "Sound volume", "", theme)
                .children(self.reset_setting_control("volume", theme, cx))
                .child(
                    segment("volume-test", "Test", false, theme).on_click(move |_, _, _| {
                        sound::play(Cue::Done, volume);
                    }),
                )
                .child(self.slider(
                    "volume",
                    Slider::new(volume, |s, f| {
                        s.notifications.sound_volume = (f * 20.).round() / 20.
                    }),
                    theme,
                    cx,
                ))
                .child(
                    div()
                        .w(px(36.))
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(format!("{:.0}%", volume * 100.)),
                )
                .into_any_element(),
        );
        // What each reported state does: its tab mark, a notification, a sound.
        let column = |text: &'static str| {
            div()
                .w(px(56.))
                .flex()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme.text_muted)
                .child(text)
        };
        let mut states = vec![
            div()
                .flex()
                .items_center()
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(theme.overlay(0.06))
                .child(div().flex_1())
                .child(column("Tabs"))
                .child(column("Notify"))
                .child(column("Sound"))
                .into_any_element(),
        ];
        for (state, title) in [
            (ProgramState::Working, "Working"),
            (ProgramState::Blocked, "Blocked"),
            (ProgramState::Error, "Error"),
            (ProgramState::Done, "Done"),
        ] {
            let current = n.for_state(state);
            let cell = |field: usize, on: bool| {
                div()
                    .id(SharedString::from(format!("state-{title}-{field}")))
                    .w(px(56.))
                    .flex()
                    .justify_center()
                    .cursor_pointer()
                    .child(switch(on, theme))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.update_settings(
                            |s| {
                                let a = state_mut(s, state);
                                match field {
                                    0 => a.tabs = !a.tabs,
                                    1 => a.notify = !a.notify,
                                    _ => a.sound = !a.sound,
                                }
                            },
                            cx,
                        )
                    }))
            };
            states.push(
                row(format!("state-{title}"), title, "", theme)
                    .children(self.reset_setting_control(&format!("state-{title}"), theme, cx))
                    .child(cell(0, current.tabs))
                    .child(cell(1, current.notify))
                    .child(cell(2, current.sound))
                    .into_any_element(),
            );
        }
        vec![
            settings_group(Some("In-App Notifications"), in_app, theme),
            settings_group(Some("Program Activity"), activity, theme),
            settings_group(Some("Each State"), states, theme),
            settings_group(Some("System Notifications"), system, theme),
            settings_group(Some("Updates"), updates, theme),
        ]
    }

    fn hosts_section(
        &self,
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let client = vec![
            self.indexed_field_row(
                "client-label",
                "Client label",
                "Names this computer in `rex client ls`. Enter applies.",
                &page.label,
                theme,
                cx,
            ),
            self.toggle_row(
                "remote-control",
                "Remote Control",
                "Lets `rex do` and other clients on any connected host perform Rexia's \
                 actions, such as pasting your clipboard or changing settings.",
                |s| s.remote_control,
                |s, on| s.remote_control = on,
                theme,
                cx,
            ),
        ];
        let mut hosts = Vec::new();
        // While a host is dragged, the rows show the order it would drop into.
        let mut order: Vec<usize> = (0..self.hosts.len()).collect();
        if let Some((from, over)) = self.host_drag {
            let dragged = order.remove(from);
            order.insert(over.min(order.len()), dragged);
        }
        for index in order {
            let host = &self.hosts[index];
            let model = host.handle.snapshot();
            let status = match &model.connection {
                crate::rex::host::Connection::Connected => "Connected".to_owned(),
                crate::rex::host::Connection::Connecting => "Connecting…".to_owned(),
                crate::rex::host::Connection::Disconnected(reason) => reason.clone(),
            };
            let endpoint = if host.config.is_local() {
                "This computer".to_owned()
            } else {
                host.config.endpoint.clone()
            };
            let parsed = crate::rex::endpoint::Endpoint::parse(&host.config.endpoint).ok();
            let declined = parsed
                .as_ref()
                .is_some_and(|e| crate::rex::askpass::is_declined(&e.to_string()));
            let unencrypted = parsed.as_ref().is_some_and(|e| e.is_unencrypted());
            let detail = if declined {
                format!("{endpoint} · {status} · You declined ssh's question; Retry asks again.")
            } else if unencrypted {
                format!(
                    "{endpoint} · {status} · Not encrypted: anyone on the network can read \
                     and change what it sends. Use https, ssh or the tailnet."
                )
            } else {
                format!("{endpoint} · {status}")
            };
            let id = host.config.id.clone();
            let has_icon = self.settings.host_icons.contains_key(&id);
            let preview = self.host_icon(&id, false).unwrap_or_else(|| {
                icon("server")
                    .size(px(16.))
                    .text_color(theme.text_muted)
                    .into_any_element()
            });
            let choose_id = id.clone();
            let forward_host = id.clone();
            let dragged = self.host_drag.is_some_and(|(from, _)| from == index);
            let grip = div()
                .id(SharedString::from(format!("host-grip-{index}")))
                .flex()
                .items_center()
                .justify_center()
                .w(px(16.))
                .h(px(24.))
                .relative()
                .cursor_grab()
                .child(
                    icon("grip-vertical")
                        .size(px(14.))
                        .text_color(theme.text_muted),
                )
                .child(self.track_bounds(format!("host-grip:{index}"), cx))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |ws, _, _, cx| {
                        cx.stop_propagation();
                        ws.commit_settings_fields(cx);
                        ws.host_drag = Some((index, index));
                        cx.notify();
                    }),
                );
            let leading = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(grip)
                .child(preview)
                .into_any_element();
            let mut line = row_with(
                format!("host-{index}"),
                Some(leading),
                &host.config.label,
                &detail,
                theme,
            )
            .relative()
            .when(dragged, |d| d.bg(theme.overlay(0.08)))
            .child(self.track_bounds(format!("settings-host:{index}"), cx))
            .child(
                button(format!("host-forwards-{index}"), "Forwards…", false, theme).on_click(
                    cx.listener(move |ws, _, window, cx| {
                        ws.commit_settings_fields(cx);
                        ws.open_host_list(
                            super::ListKind::Forwards,
                            Some(forward_host.clone()),
                            window,
                            cx,
                        );
                    }),
                ),
            )
            .child(
                button(
                    format!("host-icon-{index}"),
                    if has_icon {
                        "Change Icon…"
                    } else {
                        "Choose Icon…"
                    },
                    false,
                    theme,
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.choose_host_icon(choose_id.clone(), window, cx)
                })),
            )
            .when(has_icon, |line| {
                line.child(
                    button(
                        format!("host-icon-clear-{index}"),
                        "Clear Icon",
                        false,
                        theme,
                    )
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.update_settings(
                            |settings| {
                                settings.host_icons.remove(&id);
                            },
                            cx,
                        )
                    })),
                )
            });
            if matches!(
                model.connection,
                crate::rex::host::Connection::Disconnected(_)
            ) {
                line = line.child(
                    button(format!("host-retry-{index}"), "Retry", false, theme)
                        .on_click(cx.listener(move |ws, _, _, cx| ws.retry_host(index, cx))),
                );
            }
            if let Some(id) = host.server_id.clone() {
                let label = host.config.label.clone();
                line = line.child(
                    button(format!("host-edit-{index}"), "Edit…", false, theme).on_click(
                        cx.listener({
                            let id = id.clone();
                            move |ws, _, window, cx| {
                                ws.commit_settings_fields(cx);
                                ws.open_edit_host(index, id.clone(), window, cx);
                            }
                        }),
                    ),
                );
                line = line.child(
                    button(format!("host-remove-{index}"), "Remove", false, theme).on_click(
                        cx.listener(move |ws, _, window, cx| {
                            ws.commit_settings_fields(cx);
                            ws.open_confirm(
                                format!("Remove {label}?"),
                                "Every device that uses this home server stops listing it. Its sessions keep running.".into(),
                                "Remove Host".into(),
                                super::Confirm::RemoveHost { id: id.clone() },
                                cx,
                            );
                            window.focus(&ws.focus, cx);
                        }),
                    ),
                );
            }
            hosts.push(line.into_any_element());
        }
        hosts.push(
            div()
                .flex()
                .justify_end()
                .px(px(12.))
                .py(px(8.))
                .child(
                    button("host-add", "Add Remote Host…", false, theme).on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.commit_settings_fields(cx);
                            ws.open_add_host(window, cx);
                        },
                    )),
                )
                .into_any_element(),
        );
        vec![
            settings_group(Some("Client Info"), client, theme),
            settings_group(Some("Remote Hosts"), hosts, theme),
            settings_group(Some("SSH"), self.ssh_rows(page, theme, cx), theme),
        ]
    }

    pub(super) fn render_settings(
        &self,
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = |rows| vec![settings_group(None, rows, theme)];
        let rows = if !page.search.read(cx).text().trim().is_empty() || page.setting_group.is_some()
        {
            card(self.settings_search_rows(page, theme, cx))
        } else if page.setting_target.is_some() {
            card(self.setting_editor_rows(page, theme, cx))
        } else {
            match page.section {
                Section::Interface => self.interface_section(theme, cx),
                Section::Themes => self.themes_section(page, theme, cx),
                Section::Terminal => self.terminal_section(page, theme, cx),
                Section::Notifications => self.notifications_section(theme, cx),
                Section::Hosts => self.hosts_section(page, theme, cx),
                Section::Server => card(self.server_section(theme, cx)),
                Section::Integrations => self.integrations_section(theme, cx),
                Section::Developer => self.developer_section(page, theme, cx),
                Section::Shortcuts => {
                    let filter = page.shortcut_filter.read(cx).text().to_owned();
                    let mut rows = vec![
                        div()
                            .pt(px(10.))
                            .child(page.shortcut_filter.clone())
                            .into_any_element(),
                    ];
                    rows.extend(card(self.shortcuts_section(&filter, theme, cx)));
                    rows
                }
            }
        };
        let searching = !page.search.read(cx).text().is_empty();
        let nav_row = |section: Section, label: SharedString, detail: Option<SharedString>| {
            let chosen = section == page.section && !searching;
            div()
                .id(SharedString::from(format!("settings-{}", section.title())))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(6.))
                .h(px(if detail.is_some() { 38. } else { 28. }))
                .rounded(theme.radius())
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(theme.text)
                .when(chosen, |d| d.bg(theme.overlay(0.09)))
                .when(!chosen, |d| d.hover(|d| d.bg(theme.overlay(0.05))))
                .child(section_tile(section, theme))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(label)
                        .children(detail.map(|detail| {
                            div()
                                .text_size(px(11.))
                                .text_color(theme.text_muted)
                                .child(detail)
                        })),
                )
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.show_settings_section(section, window, cx)
                }))
        };
        let server_state = match &self.session_host().handle.snapshot().connection {
            crate::rex::host::Connection::Connected => "Running",
            crate::rex::host::Connection::Connecting => "Connecting…",
            crate::rex::host::Connection::Disconnected(_) => "Not running",
        };
        let mut nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(210.))
            .h_full()
            .px(px(10.))
            .pt(px(12.))
            .gap(px(2.))
            .bg(theme.sidebar)
            .border_r(theme.border_width)
            .border_color(theme.overlay(0.08))
            .child(div().pb(px(8.)).child(page.search.clone()))
            .child(nav_row(
                Section::Server,
                "Server".into(),
                Some(server_state.into()),
            ));
        for group in Section::GROUPS {
            nav = nav.child(div().h(px(10.)));
            for section in *group {
                nav = nav.child(nav_row(*section, section.title().into(), None));
            }
        }
        div()
            .flex()
            .size_full()
            .on_mouse_move(cx.listener(|ws, event: &gpui::MouseMoveEvent, _, cx| {
                if let Some((from, over)) = ws.host_drag {
                    if event.pressed_button != Some(gpui::MouseButton::Left) {
                        ws.host_drag = None;
                    } else {
                        let target = ws.host_drop_index(from, event.position.y);
                        if target != over {
                            ws.host_drag = Some((from, target));
                        }
                    }
                    cx.notify();
                }
                if let Some(drag) = ws.slider_drag {
                    if event.pressed_button == Some(gpui::MouseButton::Left) {
                        ws.slide_to(drag, event.position.x, cx);
                    } else {
                        ws.slider_drag = None;
                    }
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|ws, _, _, cx| {
                    ws.slider_drag = None;
                    if let Some((from, over)) = ws.host_drag.take() {
                        ws.move_host(from, over as isize - from as isize, cx);
                        cx.notify();
                    }
                }),
            )
            .child(nav)
            .child(
                div()
                    .id("settings-content")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(22.))
                    .pt(px(14.))
                    .pb(px(22.))
                    .overflow_y_scroll()
                    // Rows keep their height and the page scrolls, rather than squeezing
                    // them into the panel.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .pb(px(2.))
                                    .child(if searching {
                                        "Search results"
                                    } else {
                                        page.section.title()
                                    }),
                            )
                            .children(rows),
                    ),
            )
            .into_any_element()
    }
}
