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
    let shown = onboard_then_quit(&command);
    assert!(has(&shown, "No agents yet"), "{shown}");
    assert!(!has(&shown, "Choose agents"), "{shown}");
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
    let shown = scripted(&mut command, &[(READY, QUIT)]);
    assert!(
        has(&shown, "background service stopped · /doctor"),
        "{shown}"
    );
    assert!(!has(&shown, "conflicts prevented"), "{shown}");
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
    let shown = scripted(
        &mut command,
        &[("no agents yet · 0 conflicts prevented", QUIT)],
    );
    daemon.stop();
    assert!(
        has(&shown, "no agents yet · 0 conflicts prevented"),
        "{shown}"
    );
    assert!(!has(&shown, "background service stopped"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}

fn shows_within(
    session: &mut support::terminal::Session,
    answered: &mut usize,
    needle: &str,
    within: Duration,
) -> bool {
    let deadline = Instant::now() + within;
    loop {
        while let Some(rel) = session.out[*answered..]
            .windows(4)
            .position(|w| w == b"\x1b[6n")
        {
            *answered += rel + 4;
            session.send(b"\x1b[1;1R");
        }
        if has(&support::terminal::plain(&session.out), needle) {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !support::terminal::readable(&session.master, left) {
            return false;
        }
        let Some(chunk) = support::terminal::read_chunk(&mut session.master) else {
            return false;
        };
        session.out.extend(chunk);
    }
}

#[test]
fn prompt_wait_recognizes_already_readable_output_in_its_last_poll() {
    let mut command = Command::new("sh");
    command.args(["-c", "printf ready; read -r line"]);
    let mut session = support::terminal::Session::lead(&command, 24, 80);
    assert!(support::terminal::readable(
        &session.master,
        Duration::from_secs(4)
    ));
    assert!(shows_within(
        &mut session,
        &mut 0,
        "ready",
        Duration::from_millis(40)
    ));
}

#[test]
fn a_coordinator_that_never_answers_leaves_the_prompt_and_ctrl_c_responsive() {
    use std::os::unix::fs::PermissionsExt;

    let home = support::socket_fits(support::scratch_dir("ls-bare-stalled"));
    configure_agent(&home);
    let state = home.join(".local/state/langspan");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    support::private_dir(&state);
    let socket = state.join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("--home")
        .arg(&home);
    let mut session = support::terminal::Session::lead(&command, 24, 80);
    let mut answered = 0;
    let shown = |session: &support::terminal::Session| support::terminal::plain(&session.out);
    assert!(
        shows_within(&mut session, &mut answered, READY, Duration::from_secs(4)),
        "{}",
        shown(&session)
    );
    assert!(
        support::terminal::readable(&listener, Duration::from_secs(1)),
        "the prompt never connected to the stalled coordinator"
    );
    let _unanswered = listener.accept().unwrap();
    session.send(b"/");
    assert!(
        shows_within(
            &mut session,
            &mut answered,
            "why an agent is waiting",
            Duration::from_secs(1)
        ),
        "typing waited on the coordinator\n{}",
        shown(&session)
    );
    session.send(QUIT.as_bytes());
    let quit = Instant::now();
    support::wait_for("Ctrl+C to end the prompt", Duration::from_secs(5), || {
        session.pump(Duration::from_millis(50));
        if session.exited() {
            Ok(())
        } else {
            Err(shown(&session))
        }
    });
    assert!(
        quit.elapsed() < Duration::from_secs(1),
        "Ctrl+C waited on the coordinator for {:?}\n{}",
        quit.elapsed(),
        shown(&session)
    );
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
    let shown = onboard_then_quit(&command);
    assert!(has(&shown, "No agents yet"), "{shown}");
    assert!(!has(&shown, "Overview"), "{shown}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Onboards with no AI tools, dismisses the notice, and quits only once the
/// prompt is back and the screen, not just the byte stream, shows the hint.
fn onboard_then_quit(command: &Command) -> String {
    scripted_screen(
        command,
        24,
        80,
        &[
            ("Say what you want built", "test goal\r"),
            ("No AI coding tools found", "\r\x1b"),
            ("Say what you want built, or / for commands", QUIT),
        ],
        Some(READY),
    )
}

const READY: &str = "? for shortcuts";
const QUIT: &str = "\x03\x03";

fn quit_prompt(steps: &[(&str, &str)]) {
    quit_prompt_size(30, 100, steps);
}

fn quit_prompt_size(rows: u16, cols: u16, steps: &[(&str, &str)]) {
    let home = support::scratch_dir("ls-prompt-quit");
    configure_agent(&home);
    let mut shell = Command::new("sh");
    support::in_home(&mut shell, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("TERM", "xterm-256color")
        .args([
            "-c",
            r#"
            before=$(stty -g) || exit 1
            "$1" --home "$2" || { echo "exit status $?" >&2; exit 1; }
            echo shell-ready >&2
            read -r word || exit 1
            after=$(stty -g) || exit 1
            test "$after" = "$before" || { echo "before $before after $after" >&2; exit 1; }
            echo "received-$word" >&2
        "#,
            "shell",
            env!("CARGO_BIN_EXE_langspan"),
        ])
        .arg(&home);
    let mut steps = steps.to_vec();
    steps.extend([("shell-ready", "usable\r"), ("received-usable", "")]);
    scripted_size(&shell, rows, cols, &steps);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn prompt_quit_command_restores_shell() {
    quit_prompt(&[(READY, "/quit\r")]);
}

#[test]
fn prompt_quit_exit_alias_restores_shell() {
    quit_prompt(&[(READY, "/exit\r")]);
}

#[test]
fn prompt_quit_ctrl_d_restores_shell_only_on_empty_input() {
    quit_prompt(&[(READY, "a\x04"), ("a", "\x7f\x04")]);
}

#[test]
fn prompt_quit_ctrl_d_preserves_the_draft_for_the_next_keystroke() {
    quit_prompt(&[(READY, "abc\x04x"), ("abcx", "\x7f\x7f\x7f\x7f\x04")]);
}

#[test]
fn prompt_ctrl_c_twice_restores_shell_at_80x24_and_120x40() {
    for (rows, cols) in [(24, 80), (40, 120)] {
        quit_prompt_size(rows, cols, &[(READY, "\x03"), (EXIT_HINT, "\x03")]);
    }
}

const EXIT_HINT: &str = "Press Ctrl-C again to exit";

fn exit_hint_visible(output: &[u8], rows: u16, cols: u16) -> bool {
    let mut terminal = vt100::Parser::new(rows, cols, 0);
    terminal.process(output);
    terminal.screen().contents().contains(EXIT_HINT)
}

#[test]
fn exit_hint_survives_a_redraw_that_skips_the_hyphen() {
    let partial = b"          -\rPress Ctrl\x1b[1C";
    let frame = [partial.as_slice(), b"C again to exit"].concat();
    assert!(!exit_hint_visible(partial, 24, 80));
    assert!(!has(&support::terminal::plain(&frame), EXIT_HINT));
    assert!(exit_hint_visible(&frame, 24, 80));
}

#[test]
fn prompt_quit_listed_in_help() {
    quit_prompt(&[
        (READY, "/"),
        ("/quit", "help\r"),
        ("/quit exit LangSpan Enter run", QUIT),
    ]);
}

#[test]
fn prompt_quit_listed_in_slash_menu() {
    quit_prompt(&[(READY, "/"), ("/quit", QUIT)]);
}

fn has(shown: &str, text: &str) -> bool {
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    squash(shown).contains(&squash(text))
}

fn scripted(command: &mut Command, steps: &[(&str, &str)]) -> String {
    scripted_size(command, 24, 80, steps)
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
    let mut screen = vt100::Parser::new(24, 80, 0);
    let mut wait_for = |session: &mut support::terminal::Session,
                        expected: &str,
                        navigate: bool,
                        on_screen: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        screen.process(&session.out);
        let mut fed = session.out.len();
        while !session.flat().contains(expected)
            && !(on_screen && screen.screen().contents().contains(expected))
        {
            assert!(
                Instant::now() < deadline,
                "missing {expected}\n{}",
                screen.screen().contents()
            );
            let offset = session.out.len().saturating_sub(3);
            assert!(session.pump(Duration::from_millis(25)));
            screen.process(&session.out[fed..]);
            fed = session.out.len();
            if session.out[offset..].windows(4).any(|w| w == b"\x1b[6n") {
                session.send(b"\x1b[1;1R");
            }
            if navigate {
                session.send(b"\x1b[B");
            }
        }
        session.out.clear();
    };
    wait_for(&mut session, "0 conflicts prevented", false, false);
    session.send(b"/");
    wait_for(&mut session, "/quit", false, false);
    wait_for(&mut session, "❯", true, false);
    session.send(b"\x1b");
    daemon.stop();
    wait_for(
        &mut session,
        "background service stopped · /doctor",
        true,
        true,
    );
    session.send(QUIT.as_bytes());
    drop(session);
    let _ = std::fs::remove_dir_all(&home);
}

fn scripted_size(command: &Command, rows: u16, cols: u16, steps: &[(&str, &str)]) -> String {
    scripted_screen(command, rows, cols, steps, None)
}

/// Like `scripted_size`, but before the last step's keys the reconstructed
/// screen must show `on_screen`: text the renderer may leave unsent because
/// its cells did not change.
fn scripted_screen(
    command: &Command,
    rows: u16,
    cols: u16,
    steps: &[(&str, &str)],
    on_screen: Option<&str>,
) -> String {
    let mut session = support::terminal::Session::lead(command, rows, cols);
    let mut screen = vt100::Parser::new(rows, cols, 0);
    let mut fed = 0usize;
    let mut shown = String::new();
    let mut cursor = 0usize;
    let mut answered = 0usize;
    for (step, (needle, keys)) in steps.iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Some(rel) = session.out[answered..]
                .windows(4)
                .position(|w| w == b"\x1b[6n")
            {
                answered += rel + 4;
                session.send(b"\x1b[1;1R");
            }
            let matched = if *needle == EXIT_HINT {
                exit_hint_visible(&session.out, rows, cols)
            } else {
                has(&shown[cursor..], needle)
            };
            if matched {
                if let Some(text) = on_screen.filter(|_| step + 1 == steps.len()) {
                    screen.process(&session.out[fed..]);
                    fed = session.out.len();
                    let current = screen.screen().contents();
                    if !has(&current, text) {
                        assert!(
                            Instant::now() < deadline,
                            "screen did not show {text:?} after {needle:?}\n{current}"
                        );
                        session.pump(Duration::from_millis(200));
                        continue;
                    }
                }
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
            if !alive && !has(&shown[cursor..], needle) {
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
                .find(|choice| has(&shown[cursor..], choice.0))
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
                    .all(|choice| !has(&shown[cursor..], choice.0))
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
            ("Say what you want built", "test goal\r"),
            ("Start a swarm on", "2\r"),
            ("Space toggle", " \r"),
            ("Connected Grok Build", "\x1b"),
            ("Say what you want built", QUIT),
        ],
    );
    assert!(has(&shown, "◆ Connected Grok Build"), "{shown}");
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
    let reopened = scripted_size(&reopen, 24, 80, &[(READY, QUIT)]);
    assert!(has(&reopened, READY), "{reopened}");
    assert!(!has(&reopened, "Start a swarm on"), "{reopened}");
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
            ("Say what you want built", "test goal\r\r"),
            ("Connected Grok Build", "\x1b"),
            ("Say what you want built", QUIT),
        ],
    );
    assert!(home.join(".grok/hooks/langspan.json").is_file());
    let reopened = scripted_size(&command, 24, 80, &[(READY, QUIT)]);
    assert!(!has(&reopened, "Start a swarm on"), "{reopened}");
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
        ("Say what you want built", "test goal\r\r"),
        &[("Could not connect", QUIT), ("Connected Grok Build", QUIT)],
    );
    assert!(!home.join(".grok/hooks/langspan.json").is_file());
    assert!(
        !has(&blocked_screen, "◆ Connected Grok Build"),
        "{blocked_screen}"
    );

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
        &[
            ("Say what you want built", "test goal\r\r"),
            ("Connected Grok Build", QUIT),
        ],
    );
    let hooks = std::fs::read_to_string(home.join(".grok/hooks/langspan.json")).unwrap_or_default();
    assert!(
        hooks.contains("langspan-managed:grok:v1"),
        "grok hooks were not written\n{shown}"
    );
    assert!(has(&shown, "◆ Connected Grok Build"), "{shown}");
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
            ("◐ Codex waiting", "/why Codex\r"),
            ("It resumes when that edit finishes", QUIT),
        ],
    );
    daemon.stop();
    assert!(has(&shown, "> /why Codex"), "{shown}");
    assert!(has(&shown, "● Claude Code lib.rs"), "{shown}");
    assert!(has(&shown, "◐ Codex waiting"), "{shown}");
    assert!(!has(&shown, "No agent named"), "{shown}");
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

    let mut answered = 0usize;
    let mut screen = vt100::Parser::new(24, 80, 0);
    let mut fed = 0usize;
    let mut wait_for_text =
        |session: &mut support::terminal::Session, needle: &str, timeout: Duration| -> String {
            let deadline = Instant::now() + timeout;
            loop {
                while let Some(rel) = session.out[answered..]
                    .windows(4)
                    .position(|w| w == b"\x1b[6n")
                {
                    answered += rel + 4;
                    session.send(b"\x1b[1;1R");
                }
                screen.process(&session.out[fed..]);
                fed = session.out.len();
                let shown = screen.screen().contents();
                if has(&shown, needle) {
                    return shown;
                }
                if Instant::now() > deadline {
                    panic!("screen did not show {needle:?}\n{shown}");
                }
                if !session.pump(Duration::from_millis(200)) {
                    screen.process(&session.out[fed..]);
                    fed = session.out.len();
                    let shown = screen.screen().contents();
                    assert!(
                        has(&shown, needle),
                        "exited before showing {needle:?}\n{shown}"
                    );
                }
            }
        };

    let initial = wait_for_text(
        &mut session,
        "no agents yet · 0 conflicts prevented",
        Duration::from_secs(15),
    );
    assert!(!has(&initial, "background service stopped"), "{initial}");

    daemon.stop();
    let lost = wait_for_text(
        &mut session,
        "background service stopped · /doctor",
        Duration::from_secs(12),
    );
    assert!(!has(&lost, "conflicts prevented"), "{lost}");

    let mut daemon2 = spawn_daemon(&home, &state);
    let recovered = wait_for_text(
        &mut session,
        "no agents yet · 0 conflicts prevented",
        Duration::from_secs(12),
    );
    assert!(
        !has(&recovered, "background service stopped"),
        "{recovered}"
    );

    session.send(QUIT.as_bytes());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.exited() && Instant::now() < deadline {
        session.pump(Duration::from_millis(100));
    }
    daemon2.stop();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bare_langspan_draws_the_inline_screen_at_small_sizes() {
    let home = support::scratch_dir("ls-bare-threshold");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    for (rows, cols) in [(14, 57), (14, 58), (15, 59)] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &home)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm-256color")
            .arg("--home")
            .arg(&home);
        let shown = scripted_size(&command, rows, cols, &[(READY, QUIT)]);
        assert!(has(&shown, READY), "{cols}x{rows}:\n{shown}");
        assert!(!has(&shown, "Choose agents"), "{cols}x{rows}:\n{shown}");
    }
    let _ = std::fs::remove_dir_all(&home);
}
