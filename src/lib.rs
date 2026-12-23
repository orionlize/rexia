//! rexia: a GPUI client for Rex.
pub mod app;
pub mod compositor_blur;
#[cfg(target_os = "linux")]
pub mod foot;
pub mod git_branch;
pub mod keymap;
pub mod noctalia;
pub mod notify;
pub mod panes;
pub mod quick_look;
pub mod rex;
pub mod settings;
pub mod settings_index;
pub mod sound;
pub mod themes;
pub mod ui;
pub mod update;
