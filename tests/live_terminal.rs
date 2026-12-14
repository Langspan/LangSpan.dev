//! `langspan live` on a real pseudo-terminal. Unix only: it uses a Unix pty.
#![cfg(unix)]

#[path = "support/hangup.rs"]
mod hangup;
mod support;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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
    let mut live = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut live, &home)
        .args(["--state-dir", state.to_str().unwrap(), "live"])
        .env("LANGSPAN_AUTOSTART", "off");
    hangup::drive(mode, live, &state);
    daemon.stop();
    let _ = std::fs::remove_dir_all(&state);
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
    let mut live = Command::new(env!("CARGO_BIN_EXE_langspan"));
    live.args(["--state-dir", state.to_str().unwrap(), "live"])
        .env("LANGSPAN_AUTOSTART", "off");
    hangup::drive(mode, live, &state);
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
#[ignore = "leads a terminal session for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("no {role} stand-in here"));
}

#[test]
fn bare_langspan_opens_onboarding_then_the_workspace() {
    let home = support::scratch_dir("ls-bare-tui");
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted(
        &mut command,
        &[
            ("No AI coding tools found", "\r"),
            ("1 Progress", "q"),
            ("2 Map", ""),
        ],
    );
    assert!(shown.contains("2 Map"), "{shown}");
    assert!(!shown.contains("Choose agents"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn bare_langspan_says_when_workspace_state_is_unavailable() {
    let home = support::scratch_dir("ls-bare-unavailable");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted(&mut command, &[("1 Progress", "q")]);
    assert!(shown.contains("Workspace state is unavailable"), "{shown}");
    assert!(!shown.contains("All clear"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn bare_langspan_shows_the_coordinator_summary_when_it_answers() {
    let home = support::scratch_dir("ls-bare-approval");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let state = home.join(".local/state/langspan");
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
    support::wait_for("approval daemon", support::DAEMON_START_HANG, || {
        if state.join("daemon.sock").exists() {
            Ok(())
        } else if daemon.child().try_wait().unwrap().is_some() {
            Err("daemon exited before creating socket".into())
        } else {
            Err("socket not ready yet".into())
        }
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted(&mut command, &[("1 Progress", "q")]);
    daemon.stop();
    assert!(shown.contains("All clear"), "{shown}");
    assert!(!shown.contains("Workspace state is unavailable"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn langspan_live_keeps_the_old_section_tabs() {
    let home = support::scratch_dir("ls-live-stays");
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .args(["live", "--state-dir"])
        .arg(&home);
    let shown = scripted(&mut command, &[("Overview", "q")]);
    assert!(shown.contains("Overview"), "{shown}");
    assert!(!shown.contains("No AI coding tools found"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}

fn scripted(command: &mut Command, steps: &[(&str, &str)]) -> String {
    let (mut master, slave) = support::terminal::pair(24, 80);
    let mut child = command
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave.try_clone().unwrap()))
        .spawn()
        .unwrap();
    drop(slave);
    let mut raw = Vec::new();
    let mut shown = String::new();
    for (needle, keys) in steps {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if shown.contains(needle) {
                if !keys.is_empty() {
                    support::terminal::send(&mut master, keys.as_bytes());
                }
                break;
            }
            let running = child.try_wait().unwrap().is_none();
            if Instant::now() > deadline
                || !running && !support::terminal::readable(&master, Duration::ZERO)
            {
                panic!("did not see {needle:?}\n{shown}");
            }
            if !support::terminal::readable(&master, Duration::from_millis(200)) {
                continue;
            }
            if let Some(chunk) = support::terminal::read_chunk(&mut master) {
                raw.extend_from_slice(&chunk);
                shown = support::terminal::plain(&raw);
            }
        }
    }
    let _ = child.wait();
    shown
}
