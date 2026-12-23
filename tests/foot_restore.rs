//! An idle, previously attached Rex session must paint without waiting for new output.
#![cfg(target_os = "linux")]

use ghostty_vt::{Terminal, TerminalOptions, snapshot};
use rexia::{
    foot::{FootColors, FootPaneConfig, FootServer},
    rex::stream::TerminalState,
};
use std::{
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn foot_renders_an_idle_session_regardless_of_attach_order() {
    if Command::new("foot").arg("--version").output().is_err() {
        return;
    }
    let mut terminal = Terminal::new(TerminalOptions {
        cols: 40,
        rows: 8,
        ..Default::default()
    })
    .unwrap();
    terminal.vt_write(b"\x1b[38;2;0;255;0mSAVED SESSION\x1b[0m");
    let snapshot = snapshot::encode(&terminal).unwrap();
    let server = FootServer::start().unwrap();
    let mut restored = TerminalState::new(42).unwrap();
    restored.feed(&snapshot).unwrap();
    assert_saved_text(&server, restored, None);
    assert_saved_text(&server, TerminalState::new(43).unwrap(), Some(&snapshot));
}

fn assert_saved_text(
    server: &FootServer,
    mut state: TerminalState,
    pending_snapshot: Option<&[u8]>,
) {
    let (wake, events) = flume::bounded(1);
    let mut pane = server
        .open_pane_with_command(
            FootPaneConfig {
                cwd: "/tmp".into(),
                width: 480,
                height: 240,
                scale: 1,
                font: "monospace:pixelsize=16".into(),
                padding: (8, 6),
                colors: FootColors {
                    foreground: 0xffffff,
                    background: 0,
                    cursor: 0xffffff,
                    ansi: [0; 16],
                    dark: true,
                },
            },
            vec![env!("CARGO_BIN_EXE_rexia").into()],
            true,
            Some(wake),
        )
        .unwrap();
    state.set_raw_tap(Some(pane.vt_sender())).unwrap();
    if let Some(snapshot) = pending_snapshot {
        state.feed(snapshot).unwrap();
    }

    // Only the saved text is green. A blank first frame or a cursor isn't enough.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        events
            .recv_deadline(deadline)
            .expect("no saved text from foot");
        if let Some((Some(frame), _)) = pane.poll_frame() {
            let pixels = frame.image.as_bytes(0).unwrap();
            let green = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[1] > 100 && p[0] < 50 && p[2] < 50)
                .count();
            if green > 40 {
                break;
            }
        }
    }
}
