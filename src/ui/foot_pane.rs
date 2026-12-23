//! GPUI adapter binding one `TerminalPane` to a `foot --server` terminal instance.
use crate::{
    foot::{FootColors, FootPaneConfig, FootPaneHandle, shared_server, wayland::PaneSurfaceStore},
    rex::host::{HostCommand, HostHandle, PaneHandle},
    ui::{fonts::TerminalFont, theme::Theme},
};
use gpui::{Pixels, Point, RenderImage};
use std::sync::Arc;

pub(super) struct FootPane {
    handle: Option<FootPaneHandle>,
    error: Option<String>,
    pending_image: Option<Arc<RenderImage>>,
    last_px: Option<(u32, u32)>,
    last_scale: Option<f32>,
    last_dark: Option<bool>,
    last_focused: Option<bool>,
    last_reported: Option<(u16, u16)>,
    surface_origin: Point<Pixels>,
    surface_scale: f32,
    left_pressed: bool,
    copy_after_seq: Option<u64>,
    pending_copy: Option<String>,
    wake_tx: flume::Sender<()>,
    wake_rx: flume::Receiver<()>,
    pane_handle: Option<PaneHandle>,
    presented_image: Option<Arc<RenderImage>>,
}

impl FootPane {
    pub fn new() -> Self {
        let (wake_tx, wake_rx) = flume::bounded(1);
        Self {
            handle: None,
            error: None,
            pending_image: None,
            last_px: None,
            last_scale: None,
            last_dark: None,
            last_focused: None,
            last_reported: None,
            surface_origin: Point::default(),
            surface_scale: 1.,
            left_pressed: false,
            copy_after_seq: None,
            pending_copy: None,
            wake_tx,
            wake_rx,
            pane_handle: None,
            presented_image: None,
        }
    }

    pub fn wake_rx(&self) -> flume::Receiver<()> {
        self.wake_rx.clone()
    }

    // Hidden panes keep receiving commits. Only images handed to GPUI need
    // atlas cleanup, so superseded pending frames can be dropped immediately.
    fn queue_image(&mut self, image: Arc<RenderImage>) {
        self.pending_image = Some(image);
    }

    /// Return the previous atlas image for eviction when a new one replaces it.
    pub fn present(&mut self) -> Option<Arc<RenderImage>> {
        let next = self.pending_image.take()?;
        if self
            .presented_image
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &next))
        {
            return None;
        }
        self.presented_image.replace(next)
    }

    pub fn image(&self) -> Option<Arc<RenderImage>> {
        self.presented_image.clone()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Pull any newly committed `Arc<RenderImage>` and PTY size updates right away when
    /// woken by the compositor, so the very next GPUI frame paints the latest pixels.
    pub fn drain_events(
        &mut self,
        host: &HostHandle,
        session_id: &str,
        block_id: &str,
        cell_px: (u16, u16),
    ) -> bool {
        let Some(handle) = self.handle.as_mut() else {
            return false;
        };
        let mut changed = false;
        if let Some((seq, text)) = handle.poll_selection()
            && let Some(after) = self.copy_after_seq
            && seq > after
            && let Some(text) = text
            && !text.is_empty()
        {
            self.copy_after_seq = None;
            self.pending_copy = Some(text);
            changed = true;
        }
        if let Some((cols, rows)) = handle.take_size()
            && self.last_reported != Some((cols, rows))
        {
            self.last_reported = Some((cols, rows));
            host.send(HostCommand::Resize {
                session_id: session_id.to_owned(),
                block_id: block_id.to_owned(),
                cols,
                rows,
                cell_width: cell_px.0.max(1),
                cell_height: cell_px.1.max(1),
            });
        }
        if let Some((frame, closed)) = handle.poll_frame() {
            if closed && self.error.is_none() {
                self.error = Some(if frame.is_none() {
                    "Foot failed to start the terminal".into()
                } else {
                    "Foot surface closed".into()
                });
                changed = true;
            }
            if let Some(frame) = frame {
                self.queue_image(frame.image);
                changed = true;
            }
        }
        changed
    }

    /// Ensure the `foot --server` instance is running and sized to `(width_px, height_px)`.
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        width_px: u32,
        height_px: u32,
        scale: f32,
        font: &TerminalFont,
        padding: (Pixels, Pixels),
        theme: &Theme,
        focused: bool,
        host: &HostHandle,
        session_id: &str,
        block_id: &str,
        cell_px: (u16, u16),
    ) -> bool {
        let width_px = width_px.max(32);
        let height_px = height_px.max(32);
        let scale = scale.max(1.);
        let mut changed = false;

        // Our embedded Wayland compositor runs at wl_output scale = 1 in device pixels so
        // integer and fractional DPI scales match GPUI exactly with zero cross-pane scale
        // pollution. If the window moves to a monitor with a different scale factor, reopen
        // the foot pane so font/padding pixelsize match the new DPI and restore from Rex.
        if self
            .last_scale
            .is_some_and(|prev| (prev - scale).abs() > 0.01)
        {
            if let Some(pane) = self.pane_handle.take() {
                pane.set_raw_tap(None);
            }
            drop(self.handle.take());
            self.last_px = None;
            self.last_scale = None;
            self.last_reported = None;
            self.left_pressed = false;
            self.copy_after_seq = None;
            self.pending_copy = None;
            self.error = None;
            changed = true;
        }

        if self.handle.is_none() && self.error.is_none() {
            let colors = FootColors {
                foreground: theme.terminal.foreground,
                background: theme.terminal.background,
                cursor: theme.terminal.cursor,
                ansi: theme.terminal.ansi,
                dark: theme.dark,
            };
            let font_px = (font.pixels() * scale).max(6.);
            let font_spec = format!("{}:pixelsize={font_px:.2}", font.family);
            let pad = (
                (f32::from(padding.0) * scale).round().max(0.) as u32,
                (f32::from(padding.1) * scale).round().max(0.) as u32,
            );
            let config = FootPaneConfig {
                cwd: std::env::var("HOME").unwrap_or_else(|_| "/".into()),
                width: width_px,
                height: height_px,
                scale: 1,
                font: font_spec,
                padding: pad,
                colors,
            };
            match shared_server().and_then(|server| server.open_pane(config, self.wake_tx.clone()))
            {
                Ok(handle) => {
                    self.last_px = Some((width_px, height_px));
                    self.last_scale = Some(scale);
                    self.last_dark = Some(theme.dark);
                    self.last_focused = Some(focused);
                    handle.set_focused(focused);
                    self.handle = Some(handle);
                    changed = true;
                }
                Err(error) => {
                    self.error = Some(format!("{error:#}"));
                    changed = true;
                }
            }
        }

        if let Some(handle) = self.handle.as_ref() {
            if self.pane_handle.is_none()
                && let Some(pane) = host.pane(block_id)
            {
                pane.set_raw_tap(Some(handle.vt_sender()));
                self.pane_handle = Some(pane);
            }
            if self.last_px != Some((width_px, height_px)) {
                self.last_px = Some((width_px, height_px));
                handle.resize(width_px, height_px, 1);
            }
            if self.last_dark != Some(theme.dark) {
                self.last_dark = Some(theme.dark);
                handle.set_dark_theme(theme.dark);
            }
            if self.last_focused != Some(focused) {
                self.last_focused = Some(focused);
                handle.set_focused(focused);
            }
        }
        if self.drain_events(host, session_id, block_id, cell_px) {
            changed = true;
        }
        changed
    }

    pub fn set_focused(&mut self, focused: bool) {
        if self.last_focused != Some(focused)
            && let Some(handle) = &self.handle
        {
            self.last_focused = Some(focused);
            handle.set_focused(focused);
        }
    }

    pub fn set_surface_origin(&mut self, origin: Point<Pixels>, scale: f32) {
        self.surface_origin = origin;
        self.surface_scale = scale.max(1.);
    }

    pub fn surface_scale(&self) -> f64 {
        f64::from(self.surface_scale.max(1.))
    }

    pub fn send_pointer_motion_at(&self, position: Point<Pixels>) {
        let scale = self.surface_scale();
        let rel = position - self.surface_origin;
        self.send_pointer_motion(
            f64::from(f32::from(rel.x)) * scale,
            f64::from(f32::from(rel.y)) * scale,
        );
    }

    pub fn set_left_pressed(&mut self, pressed: bool) {
        self.left_pressed = pressed;
    }

    pub fn take_left_pressed(&mut self) -> bool {
        std::mem::replace(&mut self.left_pressed, false)
    }

    pub fn disarm_copy_on_select(&mut self) {
        self.copy_after_seq = None;
    }

    pub fn arm_copy_on_select(&mut self) {
        if let Some(handle) = &self.handle {
            self.copy_after_seq = Some(handle.selection_seq());
        }
    }

    pub fn take_pending_copy(&mut self) -> Option<String> {
        self.pending_copy.take()
    }

    pub fn selection_source(&self) -> Option<(Arc<PaneSurfaceStore>, String)> {
        self.handle.as_ref().map(FootPaneHandle::selection_source)
    }

    pub fn send_pointer_motion(&self, x: f64, y: f64) {
        if let Some(handle) = &self.handle {
            handle.send_pointer_motion(x, y);
        }
    }

    pub fn send_pointer_button(&self, button: u32, pressed: bool) {
        if let Some(handle) = &self.handle {
            handle.send_pointer_button(button, pressed);
        }
    }

    pub fn send_pointer_axis(&self, vertical: f64, horizontal: f64) {
        if let Some(handle) = &self.handle {
            handle.send_pointer_axis(vertical, horizontal);
        }
    }
}

impl Drop for FootPane {
    fn drop(&mut self) {
        if let Some(pane) = self.pane_handle.take() {
            pane.set_raw_tap(None);
        }
        drop(self.handle.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_pane_releases_skipped_frames_before_next_render() {
        let mut pane = FootPane::new();
        let frame = || {
            Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(8, 8),
            )]))
        };
        let first = frame();
        pane.queue_image(first.clone());
        assert!(pane.present().is_none());
        let mut previous = std::sync::Weak::new();
        for _ in 0..1000 {
            let next = frame();
            pane.queue_image(next.clone());
            assert!(previous.upgrade().is_none());
            previous = Arc::downgrade(&next);
        }
        assert!(Arc::ptr_eq(&pane.present().unwrap(), &first));
        let latest = previous.upgrade().unwrap();
        assert!(Arc::ptr_eq(&pane.image().unwrap(), &latest));
        pane.queue_image(latest);
        assert!(pane.present().is_none());
    }
}
