//! `langspan live` on a real pseudo-terminal. Unix only: it uses Python's pty.
#![cfg(unix)]

mod support;

use std::process::{Command, Stdio};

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

#[test]
fn no_animation_renders_still_frames_and_keeps_input_responsive() {
    exercise_terminal_with_daemon("no-animation");
}

#[test]
fn input_is_handled_during_active_animation_effects() {
    exercise_terminal_with_daemon("input-during-effect");
}

fn exercise_terminal_with_daemon(mode: &str) {
    let state = support::socket_fits(support::scratch_dir("ls-live-anim"));
    let home = state.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut daemon_cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut daemon_cmd, &home);
    daemon_cmd
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(&state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut daemon = support::Owned::spawn(&mut daemon_cmd);
    support::wait_for(
        "live test daemon socket",
        support::DAEMON_START_HANG,
        || {
            if state.join("daemon.sock").exists() {
                Ok(())
            } else if daemon.child().try_wait().unwrap().is_some() {
                Err("daemon exited before creating socket".into())
            } else {
                Err("socket not ready yet".into())
            }
        },
    );
    let mut live_cmd = Command::new("python3");
    support::in_home(&mut live_cmd, &home);
    let out = live_cmd
        .args(["-I", "-B", "-c", include_str!("live_terminal/hangup.py")])
        .arg(mode)
        .arg(env!("CARGO_BIN_EXE_langspan"))
        .args(["--state-dir", state.to_str().unwrap(), "live"])
        .env("LANGSPAN_AUTOSTART", "off")
        .output()
        .unwrap();
    daemon.stop();
    let _ = std::fs::remove_dir_all(&state);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn exercise_terminal(mode: &str) {
    let state = support::scratch_dir("ls-live-hangup");
    if mode == "picker-quit" {
        for host in ["claude", "codex"] {
            support::write_prewarmed_executable(
                state.join(host),
                "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\necho $$ > \"$PROBE_PID\"\nexec /bin/sleep 120\n",
            );
        }
    }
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
