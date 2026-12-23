//! The GPUI interface.
pub mod actions;
pub mod activity;
pub mod components;
pub mod cursor_trail;
pub mod fonts;
#[cfg(target_os = "linux")]
pub mod foot_pane;
pub mod fuzzy;
pub mod icons;
pub mod input;
pub mod keys;
pub mod program_icons;
pub mod scroll_momentum;
mod sprites;
pub mod terminal;
pub mod text_color;
pub mod theme;
pub mod titles;
pub mod workspace;
