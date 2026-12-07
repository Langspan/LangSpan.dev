//! `langspan live` on a real pseudo-terminal. Unix only: it uses Python's pty.
#![cfg(unix)]

mod support;

use std::process::Command;

/// A closed window or SSH session must end Live, not leave it spinning.
#[test]
fn live_exits_when_its_terminal_closes() {
    exercise_terminal("hangup");
}

#[test]
fn a_partial_key_allows_live_to_redraw_at_its_new_size() {
    exercise_terminal("partial-key");
}

#[test]
fn quitting_picker_with_hanging_version_probe_returns_promptly() {
    exercise_terminal("picker-quit");
}

fn exercise_terminal(mode: &str) {
    let state = support::scratch_path("live-hangup");
    support::private_dir(&state);
    let out = Command::new("python3")
        .args(["-I", "-B", "-c", include_str!("live_terminal/hangup.py")])
        .arg(mode)
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .args(["--state-dir", state.to_str().unwrap(), "live"])
        .env("LANGSPAN_AUTOSTART", "off")
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&state);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
