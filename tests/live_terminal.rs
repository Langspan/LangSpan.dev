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
        .args(["--state-dir", state.to_str().unwrap(), "swarm", "view"])
        .env("LANGSPAN_AUTOSTART", "off");
    hangup::drive(mode, live, &state);
    daemon.stop();
    let _ = std::fs::remove_dir_all(&state);
}

fn exercise_terminal(mode: &str) {
    let state = support::scratch_dir("ls-live-hangup");
    let home = state.join("home");
    configure_agent(&home);
    if mode == "picker-quit" {
        for host in ["claude", "codex"] {
            support::write_prewarmed_executable(
                state.join(host),
                "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\necho $$ > \"$PROBE_PID\"\nexec /bin/sleep 120\n",
            );
        }
    }
    let mut live = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut live, &home)
        .arg("--state-dir")
        .arg(&state)
        .env("LANGSPAN_AUTOSTART", "off");
    if mode == "picker-quit" {
        live.args(["swarm", "view"]);
    } else {
        live.arg("live");
    }
    hangup::drive(mode, live, &state);
    let _ = std::fs::remove_dir_all(&state);
}

fn configure_agent(home: &std::path::Path) {
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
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
fn langspan_live_opens_onboarding_then_the_workspace() {
    let home = support::scratch_dir("ls-live-alias");
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .args(["live", "--state-dir"])
        .arg(&home);
    let shown = scripted(
        &mut command,
        &[("No AI coding tools found", "\r"), ("1 Progress", "q")],
    );
    assert!(shown.contains("2 Map"), "{shown}");
    assert!(!shown.contains("Overview"), "{shown}");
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

#[test]
fn workspace_freshness_expires_while_navigation_keys_keep_arriving() {
    let home = support::socket_fits(support::scratch_dir("ls-nav"));
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let mut daemon = spawn_daemon(&home, &home.join(".local/state/langspan"));
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let mut session = support::terminal::Session::lead(&command, 24, 80);
    let mut wait_for = |expected: &str, navigate: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.flat().contains(expected) {
            assert!(Instant::now() < deadline, "missing {expected}");
            let offset = session.out.len().saturating_sub(3);
            assert!(session.pump(Duration::from_millis(25)));
            if session.out[offset..].windows(4).any(|w| w == b"\x1b[6n") {
                session.send(b"\x1b[1;1R");
            }
            if navigate {
                session.send(b"k");
            }
        }
        session.out.clear();
    };
    wait_for("All clear", false);
    daemon.stop();
    wait_for("state is unavailable", true);
    session.send(b"q");
    drop(session);
    let _ = std::fs::remove_dir_all(&home);
}

fn scripted_size(command: &Command, rows: u16, cols: u16, steps: &[(&str, &str)]) -> String {
    let mut session = support::terminal::Session::lead(command, rows, cols);
    let mut shown = String::new();
    let mut cursor = 0usize;
    let mut answered = 0usize;
    for (needle, keys) in steps {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Some(rel) = session.out[answered..]
                .windows(4)
                .position(|w| w == b"\x1b[6n")
            {
                answered += rel + 4;
                session.send(b"\x1b[1;1R");
            }
            if shown[cursor..].contains(needle) {
                cursor = shown.len();
                if !keys.is_empty() {
                    session.send(keys.as_bytes());
                }
                break;
            }
            if Instant::now() > deadline {
                panic!("did not see {needle:?} after offset {cursor}\n{shown}");
            }
            let alive = session.pump(Duration::from_millis(200));
            shown = support::terminal::plain(&session.out);
            if !alive && !shown[cursor..].contains(needle) {
                panic!("process exited before seeing {needle:?} after offset {cursor}\n{shown}");
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.exited() && Instant::now() < deadline {
        session.pump(Duration::from_millis(100));
    }
    support::terminal::plain(&session.out)
}

fn scripted_size_either(
    command: &Command,
    rows: u16,
    cols: u16,
    first: (&str, &str),
    later: &[(&str, &str)],
) -> String {
    let mut session = support::terminal::Session::lead(command, rows, cols);
    let mut shown = String::new();
    let mut cursor = 0usize;
    let mut answered = 0usize;
    let stages = [std::slice::from_ref(&first), later];
    for choices in stages {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Some(rel) = session.out[answered..]
                .windows(4)
                .position(|w| w == b"\x1b[6n")
            {
                answered += rel + 4;
                session.send(b"\x1b[1;1R");
            }
            if let Some((_, keys)) = choices
                .iter()
                .find(|choice| shown[cursor..].contains(choice.0))
            {
                cursor = shown.len();
                if !keys.is_empty() {
                    session.send(keys.as_bytes());
                }
                break;
            }
            if Instant::now() > deadline {
                panic!("did not see {choices:?} after offset {cursor}\n{shown}");
            }
            let alive = session.pump(Duration::from_millis(200));
            shown = support::terminal::plain(&session.out);
            if !alive
                && choices
                    .iter()
                    .all(|choice| !shown[cursor..].contains(choice.0))
            {
                panic!("process exited before seeing {choices:?} after offset {cursor}\n{shown}");
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.exited() && Instant::now() < deadline {
        session.pump(Duration::from_millis(100));
    }
    support::terminal::plain(&session.out)
}

fn spawn_daemon(home: &std::path::Path, state: &std::path::Path) -> support::Owned {
    let mut daemon_cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut daemon_cmd, home);
    daemon_cmd
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut daemon = support::Owned::spawn(&mut daemon_cmd);
    support::wait_for("test daemon", support::DAEMON_START_HANG, || {
        if state.join("daemon.sock").exists() {
            Ok(())
        } else if daemon.child().try_wait().unwrap().is_some() {
            Err("daemon exited before creating socket".into())
        } else {
            Err("socket not ready yet".into())
        }
    });
    daemon
}

fn run_cli(home: &std::path::Path, state: &std::path::Path, args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cmd, home)
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["--state-dir", state.to_str().unwrap()])
        .args(args);
    cmd.output().unwrap()
}

#[test]
fn bare_langspan_grok_only_install_leaves_unchecked_claude_unchanged_and_reopens_workspace() {
    let base = support::scratch_dir("ls-bare-grok-only");
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".grok")).unwrap();
    let claude_path = home.join(".claude/settings.json");
    let claude_bytes = b"{\r\n  \"theme\": \"dark\",\r\n  \"keep\": true\r\n}\r\n";
    std::fs::write(&claude_path, claude_bytes).unwrap();
    let mut first = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut first, &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted_size(
        &first,
        24,
        80,
        &[
            ("Found your AI tools", " \r"),
            ("Open workspace", "\r"),
            ("1 Progress", "q"),
        ],
    );
    assert!(shown.contains("1 Progress"), "{shown}");
    assert!(
        home.join(".grok/hooks/langspan.json").is_file(),
        "grok hooks were not written"
    );
    assert_eq!(std::fs::read(&claude_path).unwrap(), claude_bytes);

    let mut reopen = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut reopen, &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let reopened = scripted_size(&reopen, 24, 80, &[("1 Progress", "q")]);
    assert!(reopened.contains("1 Progress"), "{reopened}");
    assert!(!reopened.contains("Found your AI tools"), "{reopened}");
    assert_eq!(std::fs::read(&claude_path).unwrap(), claude_bytes);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bare_langspan_reopens_a_grok_only_home_without_onboarding() {
    let base = support::scratch_dir("ls-grok-reopen");
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".grok")).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    scripted_size(
        &command,
        24,
        80,
        &[
            ("Found your AI tools", "\r"),
            ("Open workspace", "\r"),
            ("1 Progress", "q"),
        ],
    );
    assert!(home.join(".grok/hooks/langspan.json").is_file());
    let reopened = scripted_size(&command, 24, 80, &[("1 Progress", "q")]);
    assert!(!reopened.contains("Found your AI tools"), "{reopened}");
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn bare_langspan_grok_only_marks_connected_only_after_its_hooks_are_written() {
    let base = support::scratch_dir("ls-grok-card");
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".grok")).unwrap();
    std::fs::write(home.join(".grok/hooks"), b"not-a-directory").unwrap();
    let mut blocked = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut blocked, &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let blocked_screen = scripted_size_either(
        &blocked,
        24,
        80,
        ("Found your AI tools", "\r"),
        &[("Found your AI tools", "q"), ("✓ Connected", "q")],
    );
    assert!(!home.join(".grok/hooks/langspan.json").is_file());
    assert!(!blocked_screen.contains("✓ Connected"), "{blocked_screen}");

    std::fs::remove_file(home.join(".grok/hooks")).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .current_dir(&base)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted_size(
        &command,
        24,
        80,
        &[("Found your AI tools", "\r"), ("Open workspace", "q")],
    );
    let hooks = std::fs::read_to_string(home.join(".grok/hooks/langspan.json")).unwrap_or_default();
    assert!(
        hooks.contains("langspan-managed:grok:v1"),
        "grok hooks were not written\n{shown}"
    );
    assert!(shown.contains("✓ Connected"), "{shown}");
    assert!(shown.contains("○ Ready"), "{shown}");
    assert!(!shown.contains("✓ Ready"), "{shown}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bare_langspan_shows_occupied_workspace_and_contested_root_on_map_at_80x24() {
    let base = support::socket_fits(support::scratch_dir("ls-bare-occupied"));
    let home = base.join("home");
    let repo = base.join("repo");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/lib.rs"), "pub fn tick() {}\n").unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    let repo_canon = std::fs::canonicalize(&repo).unwrap();
    let state = home.join(".local/state/langspan");
    let mut daemon = spawn_daemon(&home, &state);

    let ws = run_cli(
        &home,
        &state,
        &[
            "workspace",
            "add",
            "w1",
            repo_canon.to_str().unwrap(),
            "--request-id",
            "r-ws",
        ],
    );
    assert!(
        ws.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ws.stdout),
        String::from_utf8_lossy(&ws.stderr)
    );
    let s1 = run_cli(
        &home,
        &state,
        &[
            "session",
            "start",
            "claude-code.aaaaaaaa",
            "w1",
            "--request-id",
            "r-s1",
        ],
    );
    assert!(
        s1.status.success(),
        "{}",
        String::from_utf8_lossy(&s1.stderr)
    );
    let s2 = run_cli(
        &home,
        &state,
        &[
            "session",
            "start",
            "codex.bbbbbbbb",
            "w1",
            "--request-id",
            "r-s2",
        ],
    );
    assert!(
        s2.status.success(),
        "{}",
        String::from_utf8_lossy(&s2.stderr)
    );
    let a1 = run_cli(
        &home,
        &state,
        &[
            "admit",
            "claude-code.aaaaaaaa",
            "src/lib.rs",
            "--ttl-ms",
            "60000",
            "--request-id",
            "r-a1",
        ],
    );
    assert!(
        a1.status.success(),
        "{}",
        String::from_utf8_lossy(&a1.stderr)
    );
    let a2 = run_cli(
        &home,
        &state,
        &[
            "admit",
            "codex.bbbbbbbb",
            "src/lib.rs",
            "--request-id",
            "r-a2",
        ],
    );
    assert!(
        !a2.status.success(),
        "expected conflict denial for second session"
    );

    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .current_dir(&repo_canon)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted_size(
        &command,
        24,
        80,
        &[
            ("⏎ details", "2"),
            ("same file", "k\r"),
            ("waits until it finishes", "\x1b"),
            ("[● Claude Code] src/lib.rs · editing", "q"),
        ],
    );
    daemon.stop();
    assert!(shown.contains("Claude Code"), "{shown}");
    assert!(shown.contains("Codex"), "{shown}");
    assert!(shown.contains("src/lib.rs"), "{shown}");
    assert!(shown.contains("2 Map ·1"), "{shown}");
    assert!(shown.contains("(paused · waiting)"), "{shown}");
    assert!(shown.contains("waits until it finishes"), "{shown}");
    assert!(shown.contains("waiting         ◐ Codex"), "{shown}");
    assert!(shown.contains("lease           src/lib.rs"), "{shown}");
    assert!(
        !shown.contains("Agent details are not available yet"),
        "{shown}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bare_langspan_transitions_to_unavailable_on_coordinator_loss_and_recovers() {
    let base = support::socket_fits(support::scratch_dir("ls-bare-loss"));
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let state = home.join(".local/state/langspan");
    let mut daemon = spawn_daemon(&home, &state);

    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let mut session = support::terminal::Session::lead(&command, 24, 80);

    let wait_for_text = |session: &mut support::terminal::Session,
                         cursor: &mut usize,
                         needle: &str,
                         timeout: Duration|
     -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let shown = support::terminal::plain(&session.out);
            if shown[*cursor..].contains(needle) {
                let slice = shown[*cursor..].to_owned();
                *cursor = shown.len();
                return slice;
            }
            if Instant::now() > deadline {
                panic!("did not see {needle:?} after offset {cursor}\n{shown}");
            }
            let alive = session.pump(Duration::from_millis(200));
            let shown = support::terminal::plain(&session.out);
            if !alive && !shown[*cursor..].contains(needle) {
                panic!("process exited before seeing {needle:?}\n{shown}");
            }
        }
    };

    let mut cursor = 0usize;
    let initial = wait_for_text(
        &mut session,
        &mut cursor,
        "All clear",
        Duration::from_secs(15),
    );
    assert!(!initial.contains("state is unavailable"), "{initial}");

    daemon.stop();
    let lost = wait_for_text(
        &mut session,
        &mut cursor,
        "state is unavailable",
        Duration::from_secs(12),
    );
    assert!(lost.contains("state is unavailable"), "{lost}");

    let mut daemon2 = spawn_daemon(&home, &state);
    let recovered = wait_for_text(
        &mut session,
        &mut cursor,
        "Today: 0 shipped",
        Duration::from_secs(12),
    );
    assert!(recovered.contains("Today: 0 shipped"), "{recovered}");
    assert!(recovered.contains("All cl"), "{recovered}");

    session.send(b"q");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.exited() && Instant::now() < deadline {
        session.pump(Duration::from_millis(100));
    }
    daemon2.stop();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bare_langspan_threshold_renders_workspace_at_58x14_and_59x15_and_falls_back_below() {
    let home = support::scratch_dir("ls-bare-threshold");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    for (rows, cols) in [(14, 58), (15, 59)] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &home)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .arg("--home")
            .arg(&home);
        let shown = scripted_size(&command, rows, cols, &[("1 Progress", "q")]);
        assert!(shown.contains("1 Progress"), "{cols}x{rows}:\n{shown}");
        assert!(
            !shown.contains("Terminal too small"),
            "{cols}x{rows}:\n{shown}"
        );
    }
    let mut small = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut small, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let shown = scripted_size(&small, 14, 57, &[("Terminal too small", "q")]);
    assert!(shown.contains("Terminal too small"), "{shown}");
    assert!(!shown.contains("Choose agents"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}
