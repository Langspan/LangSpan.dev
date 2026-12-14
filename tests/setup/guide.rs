use super::{Base, Duration, Instant, Output, Process, Write, fs, support, text};
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process};
use rustix::{pty, termios};
use std::io::Read;
use std::ops::{Deref, DerefMut};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::process::Child;

pub(super) fn guide(base: &Base, answers: &str, explicit_home: bool) -> String {
    terminal_output(
        base,
        &["setup", "--interactive"],
        answers,
        explicit_home,
        false,
    )
}

/// `langspan ARGS` on a terminal with no size, too small for the inline guide.
fn terminal_output(
    base: &Base,
    args: &[&str],
    answers: &str,
    explicit_home: bool,
    color: bool,
) -> String {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &base.home());
    command
        .current_dir(&base.0)
        .env("TERM", "xterm-256color")
        .env("LC_ALL", "C.UTF-8")
        .args(args);
    if color {
        command
            .env_remove("NO_COLOR")
            .env("COLORTERM", "truecolor")
            .env("LANGSPAN_NO_ANIMATION", "1");
    } else {
        command.env("NO_COLOR", "1");
    }
    if explicit_home {
        command.arg("--home").arg(base.home());
    }
    let output = answer_on_terminal(command, answers);
    assert!(output.status.success(), "{}", text(&output));
    text(&output)
}

fn pty_pair() -> (fs::File, OwnedFd) {
    let master = pty::openpt(pty::OpenptFlags::RDWR | pty::OpenptFlags::NOCTTY).unwrap();
    rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC).unwrap();
    pty::grantpt(&master).unwrap();
    pty::unlockpt(&master).unwrap();
    let name = pty::ptsname(&master, Vec::new()).unwrap();
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    (fs::File::from(master), slave)
}

fn readable(fd: &impl AsFd, timeout: Duration) -> bool {
    let timeout = Timespec::try_from(timeout).unwrap();
    loop {
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        match rustix::event::poll(&mut fds, Some(&timeout)) {
            Ok(ready) => return ready > 0,
            Err(Errno::INTR) => {}
            Err(error) => panic!("{error}"),
        }
    }
}

fn read_chunk(master: &mut fs::File, buffer: &mut [u8]) -> usize {
    match master.read(buffer) {
        Ok(read) => read,
        Err(error) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => 0,
        Err(error) => panic!("{error}"),
    }
}

struct Reaped(Child);

impl Deref for Reaped {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Reaped {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Reaped {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn spawn_on(command: &mut Process, slave: &OwnedFd) -> Reaped {
    Reaped(
        command
            .stdin(slave.try_clone().unwrap())
            .stdout(slave.try_clone().unwrap())
            .stderr(slave.try_clone().unwrap())
            .spawn()
            .unwrap(),
    )
}

fn answer_on_terminal(mut command: Process, answers: &str) -> Output {
    let (mut master, slave) = pty_pair();
    let mut attrs = termios::tcgetattr(&slave).unwrap();
    attrs.local_modes.remove(termios::LocalModes::ECHO);
    termios::tcsetattr(&slave, termios::OptionalActions::Now, &attrs).unwrap();
    let mut child = spawn_on(&mut command, &slave);
    drop(command);
    drop(slave);
    master.write_all(answers.as_bytes()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut stdout = Vec::new();
    let mut buffer = [0; 8192];
    let exited = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || !readable(&master, remaining) {
            break false;
        }
        let read = read_chunk(&mut master, &mut buffer);
        if read == 0 {
            break true;
        }
        stdout.extend_from_slice(&buffer[..read]);
    };
    drop(master);
    if !exited {
        child.kill().unwrap();
    }
    let status = support::wait_for("setup to exit", Duration::from_secs(5), || {
        child.try_wait().unwrap().ok_or_else(|| "running".into())
    });
    assert!(
        exited,
        "guided setup did not exit\n{}",
        String::from_utf8_lossy(&stdout)
    );
    Output {
        status,
        stdout,
        stderr: Vec::new(),
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn terminal_settings(slave: &OwnedFd) -> String {
    if cfg!(target_os = "macos") {
        readable(slave, Duration::ZERO);
    }
    format!("{:?}", termios::tcgetattr(slave).unwrap())
}

fn drive_inline(
    mut command: Process,
    rows: u16,
    steps: &[(&str, &str)],
    expected_status: i32,
) -> String {
    let (mut master, slave) = pty_pair();
    termios::tcsetwinsize(
        &slave,
        termios::Winsize {
            ws_row: rows,
            ws_col: 96,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )
    .unwrap();
    let initial = terminal_settings(&slave);
    let mut steps = steps.to_vec();
    let mut stdout = Vec::new();
    let mut tail = Vec::new();
    let mut queries = Vec::new();
    let mut buffer = vec![0; 65536];
    let mut child = spawn_on(&mut command, &slave);
    drop(command);
    let deadline = Instant::now() + Duration::from_secs(25);
    let timed_out = loop {
        if child.try_wait().unwrap().is_some() && !readable(&master, Duration::ZERO) {
            break false;
        }
        if Instant::now() > deadline {
            break true;
        }
        if !readable(&master, Duration::from_millis(100)) {
            continue;
        }
        let read = read_chunk(&mut master, &mut buffer);
        if read == 0 {
            break false;
        }
        let chunk = &buffer[..read];
        stdout.extend_from_slice(chunk);
        queries.extend_from_slice(chunk);
        while let Some(at) = find(&queries, b"\x1b[6n") {
            queries.drain(..at + 4);
            master.write_all(b"\x1b[15;1R").unwrap();
        }
        queries.drain(..queries.len().saturating_sub(3));
        tail.extend_from_slice(chunk);
        if let Some(&(needle, keys)) = steps.first()
            && let Some(at) = find(&tail, needle.as_bytes())
        {
            steps.remove(0);
            tail.drain(..at + needle.len());
            let signal = match keys {
                "SIGTERM" => Some(Signal::TERM),
                "SIGINT" => Some(Signal::INT),
                "SIGHUP" => Some(Signal::HUP),
                _ => None,
            };
            match signal {
                Some(signal) if child.try_wait().unwrap().is_none() => {
                    kill_process(Pid::from_child(&child), signal).unwrap();
                }
                Some(_) => {}
                None => master.write_all(keys.as_bytes()).unwrap(),
            }
        }
    };
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let status = child.wait().unwrap();
    let shown = String::from_utf8_lossy(&stdout).into_owned();
    assert!(
        !timed_out,
        "guide did not finish; waiting for {:?}\n{shown}",
        steps.first()
    );
    assert!(steps.is_empty(), "{steps:?}\n{shown}");
    assert_eq!(
        terminal_settings(&slave),
        initial,
        "terminal attributes changed\n{shown}"
    );
    drop(slave);
    drop(master);
    let returncode = status.code().unwrap_or_else(|| -status.signal().unwrap());
    assert_eq!(returncode, expected_status, "{shown}");
    shown
}

#[test]
fn color_setup_shows_the_heading_and_quits_without_writing() {
    let base = Base::new();
    let before = base.snapshot();
    let shown = terminal_output(&base, &["setup", "--interactive"], "q\n", true, true);
    let (intro, _) = shown.split_once("Connected agents").expect(&shown);
    assert!(intro.contains("\x1b[1mLangSpan setup\x1b[0m"), "{shown}");
    assert!(!intro.chars().any(|c| "▀▄█".contains(c)), "{shown}");
    assert_eq!(base.snapshot(), before);
}

#[test]
fn a_monochrome_terminal_shows_the_setup_heading_without_color_codes() {
    let base = Base::new();
    let shown = guide(&base, "q\n", true);
    assert!(shown.contains("LangSpan setup"), "{shown}");
    assert!(!shown.contains('\x1b'), "{shown}");
}

#[test]
fn the_file_list_expands_before_approval_and_cancel_writes_nothing() {
    let base = Base::new();
    let before = base.snapshot();
    let shown = guide(&base, "\nyesx\nf\nn\n", true);
    let (summary, details) = shown.split_once("(f lists files)").expect(&shown);
    assert!(summary.contains("Claude Code task skill files"));
    assert!(!summary.contains("langspan-recover/SKILL.md"));
    assert!(details.contains("Enter y to apply, n to cancel, or f to list files."));
    assert_eq!(shown.matches("Apply these changes?").count(), 3);
    assert!(details.contains("langspan-recover/SKILL.md"));
    assert!(details.contains("Apply these changes?"));
    assert_eq!(base.snapshot(), before);
}

#[test]
fn selecting_codex_previews_only_codex_and_cancel_or_eof_writes_nothing() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    for answer in ["n\n", "\u{4}"] {
        let shown = guide(&base, &format!("2\ncodex\n{answer}"), false);
        assert!(shown.contains("Set up Claude Code and Codex"), "{shown}");
        assert!(!shown.to_lowercase().contains("demo"), "{shown}");
        let (_, preview) = shown.split_once("Review changes").expect(&shown);
        let (changes, _) = preview.split_once("[Y/n]").expect(&shown);
        assert!(changes.contains("~/.codex/config.toml"), "{shown}");
        assert!(!shown.contains('\x1b'), "{shown}");
        assert!(shown.contains(".codex/config.toml"), "{shown}");
        assert!(shown.contains(".codex/hooks.json"), "{shown}");
        assert!(!shown.contains(".claude/settings.json"), "{shown}");
        assert_eq!(base.snapshot(), before);
    }
}

#[test]
fn selecting_codex_writes_its_files_and_a_returning_user_can_add_claude() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let claude = base.home().join(".claude/settings.json");
    let codex = base.home().join(".codex/config.toml");
    let shown = guide(&base, "2\ncodex\ny\nn\n", true);
    let config = fs::read_to_string(&codex).expect(&shown);
    assert!(config.contains("langspan"), "{shown}");
    assert!(
        shown
            .split_once("Checking the coordinator...")
            .expect(&shown)
            .1
            .contains("Codex connection")
    );
    let (_, result) = shown.split_once("Codex connection").expect(&shown);
    for field in ["Settings", "Startup hook", "MCP briefing"] {
        assert!(result.contains(field), "{shown}");
    }
    assert!(!shown.contains("Source index languages"), "{shown}");
    assert!(!claude.exists(), "{shown}");
    let shown = guide(&base, "2\nclaude-code\ny\nn\n", true);
    assert!(
        fs::read_to_string(claude)
            .expect(&shown)
            .contains("langspan")
    );
    assert_eq!(fs::read_to_string(codex).unwrap(), config);
}

#[test]
fn a_typo_retries_the_whole_selection_before_previewing_any_files() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "2\nClaude Code,cdoex\n2\nn\n", true);
    let (_, retry) = shown.split_once("Unknown agent").expect(&shown);
    let (_, preview) = retry.split_once("Review changes").expect(&shown);
    assert!(preview.contains(".codex/config.toml"), "{shown}");
    assert!(!preview.contains(".claude/settings.json"), "{shown}");
    assert_eq!(base.snapshot(), before);
}

#[test]
fn claude_without_mcp_settings_shows_how_to_finish_setup() {
    let base = Base::new();
    fs::remove_file(base.home().join(".claude.json")).unwrap();
    fs::remove_file(base.home().join(".claude/.claude.json")).unwrap();
    let shown = guide(&base, "2\nClaude Code\ny\nn\n", true);
    let (_, result) = shown.split_once("Claude Code connection").expect(&shown);
    for message in ["Hooks saved", "Needs setup", "Start Claude Code once"] {
        assert!(result.contains(message), "{shown}");
    }
    assert!(base.home().join(".claude/settings.json").is_file());
    assert!(!base.home().join(".claude.json").exists());
}

#[test]
fn an_empty_home_can_choose_antigravity_or_leave() {
    let base = Base::new();
    fs::remove_dir_all(base.home().join(".claude")).unwrap();
    fs::remove_file(base.home().join(".claude.json")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "antigravity\nn\n", true);
    assert!(!shown.to_lowercase().contains("demo"), "{shown}");
    assert!(shown.contains("No coding agent detected"), "{shown}");
    assert!(
        shown
            .lines()
            .any(|line| line.contains("Antigravity") && line.contains("Not detected")),
        "{shown}"
    );
    assert!(
        shown.contains(".gemini") || shown.contains(".agents") || shown.contains(".antigravity"),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before);
}

#[test]
fn antigravity_is_recommended_from_native_settings_then_recognized_as_configured() {
    let base = Base::new();
    fs::remove_dir_all(base.home().join(".claude")).unwrap();
    fs::create_dir_all(base.home().join(".gemini/antigravity-cli")).unwrap();
    let shown = guide(&base, "\ny\nn\n", true);
    assert!(shown.contains("Set up Antigravity"), "{shown}");
    assert!(shown.contains("Open LangSpan now?"), "{shown}");
    assert!(base.home().join(".gemini/config/hooks.json").is_file());
    assert!(base.home().join(".gemini/config/mcp_config.json").is_file());
    let shown = guide(&base, "q\n", true);
    assert!(
        shown.contains("Antigravity") && shown.contains("Configured"),
        "{shown}"
    );
    assert!(!shown.contains("Set up Antigravity"), "{shown}");
}

#[test]
fn the_guide_leaves_claude_plugin_hooks_in_place() {
    let base = Base::new();
    fs::write(
        base.home().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    let shown = guide(&base, "2\nclaude-code,codex\nn\n", true);
    assert!(shown.contains("Set up Codex"), "{shown}");
    assert!(!shown.contains("Set up Claude Code"), "{shown}");
    assert!(
        shown.contains("already enables the LangSpan plugin"),
        "{shown}"
    );
    assert!(shown.contains(".codex/config.toml"), "{shown}");
    assert!(!shown.contains(".claude/settings.json"), "{shown}");
    assert_eq!(base.snapshot(), before);
}

#[test]
fn enter_previews_detected_agents_and_only_approval_writes_the_settings() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    fs::create_dir(base.home().join(".gemini")).unwrap();
    let before = base.snapshot();
    for answer in ["q\n", "\u{4}", "\nn\n", "\n\u{4}"] {
        let shown = guide(&base, answer, true);
        assert!(shown.contains("Set up Claude Code and Codex"), "{shown}");
        assert!(!shown.contains("Set up Antigravity"), "{shown}");
        assert_eq!(base.snapshot(), before);
        if answer.starts_with('\n') {
            let (_, plan) = shown.split_once("Review changes").expect(&shown);
            for entry in [
                ".claude/settings.json",
                ".codex/hooks.json",
                ".codex/config.toml",
            ] {
                assert!(plan.contains(entry), "{shown}");
            }
            assert!(!plan.contains(".gemini/"), "{shown}");
        } else {
            assert!(!shown.contains("Apply these changes?"), "{shown}");
        }
    }
    let shown = guide(&base, "\ny\nn\n", true);
    assert!(
        shown.contains("Enable the LangSpan status line in Claude Code."),
        "{shown}"
    );
    let settings = fs::read(base.home().join(".claude/settings.json")).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&settings).unwrap();
    assert!(
        value["statusLine"]["command"]
            .as_str()
            .unwrap()
            .contains("statusline")
    );
    for entry in [
        ".codex/config.toml",
        ".codex/hooks.json",
        ".codex/AGENTS.md",
    ] {
        assert!(base.home().join(entry).is_file(), "{shown}");
    }
}

#[test]
fn recommended_setup_keeps_an_existing_claude_status_line() {
    let base = Base::new();
    let path = base.home().join(".claude/settings.json");
    let status = serde_json::json!({"type":"command", "command":"my-status-line"});
    fs::write(&path, serde_json::json!({"statusLine":status}).to_string()).unwrap();
    let shown = guide(&base, "\ny\nn\n", true);
    assert!(
        !shown.contains("Enable the LangSpan status line"),
        "{shown}"
    );
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(value["statusLine"], status);
}

fn native_guide(base: &Base, steps: &[(&str, &str)]) -> String {
    native_guide_in(&base.home(), &base.0, steps)
}

fn native_guide_in(
    home: &std::path::Path,
    cwd: &std::path::Path,
    steps: &[(&str, &str)],
) -> String {
    inline_run(home, cwd, &["setup", "--interactive"], steps)
}

/// Run `langspan ARGS --home HOME` on a sized pseudo-terminal, answering each step.
fn inline_run(
    home: &std::path::Path,
    cwd: &std::path::Path,
    args: &[&str],
    steps: &[(&str, &str)],
) -> String {
    run_at_size(home, cwd, args, steps, "xterm-256color", 32)
}

fn run_at_size(
    home: &std::path::Path,
    cwd: &std::path::Path,
    args: &[&str],
    steps: &[(&str, &str)],
    term: &str,
    rows: u16,
) -> String {
    let mut command = inline_terminal(home, cwd, env!("CARGO_BIN_EXE_langspan"), term);
    if args.is_empty() {
        command.env("LANGSPAN_AUTOSTART", "off");
    }
    command.args(args).arg("--home").arg(home);
    drive_inline(command, rows, steps, 0)
}

fn inline_terminal(
    home: &std::path::Path,
    cwd: &std::path::Path,
    program: &str,
    term: &str,
) -> Process {
    let mut command = Process::new(program);
    support::in_home(&mut command, home)
        .current_dir(cwd)
        .env("TERM", term)
        .env("NO_COLOR", "1")
        .env("LC_ALL", "C.UTF-8");
    command
}

#[derive(Clone, Copy, PartialEq)]
enum DashboardOffer {
    Decline,
    ExplicitHome,
    InheritedHome,
}

fn dashboard_offer(offer: DashboardOffer) {
    use std::path::Path;

    let base = Base::new();
    let home = base.home();
    let config = base.0.join("claude config");
    fs::create_dir(&config).unwrap();
    let explicit = offer != DashboardOffer::InheritedHome;
    let settings = if explicit {
        home.join(".claude")
    } else {
        config.clone()
    };
    fs::write(
        settings.join("settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();

    let opener = base.0.join(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    support::write_executable(
        &opener,
        r#"#!/bin/sh
printf '%s\n' "$PPID" "$HOME" "${CLAUDE_CONFIG_DIR-unset}" "$1" > opened
kill -INT "$PPID"
"#,
    );

    let decline = offer == DashboardOffer::Decline;
    let steps = [
        ("review", " \r"),
        ("Open LangSpan", "j\r"),
        ("browser", "\r"),
        (
            "Open the local dashboard now?",
            if decline { "n\n" } else { "yes\n" },
        ),
    ];
    let mut command = inline_terminal(&home, &base.0, "/bin/sh", "xterm-256color");
    let binary = env!("CARGO_BIN_EXE_langspan");
    command
        .env("CLAUDE_CONFIG_DIR", &config)
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("LANGSPAN_AUTOSTART", "off")
        .args([
            "-c",
            r#"echo $$ > setup.pid; PATH="$PWD" exec "$@""#,
            "setup",
            binary,
            "setup",
            "--interactive",
        ]);
    if explicit {
        command
            .env("HOME", &base.0)
            .env("XDG_STATE_HOME", base.0.join("other state"))
            .arg("--home")
            .arg(&home);
    }
    let dashboard_port = fs::File::open(binary).unwrap();
    dashboard_port.lock().unwrap();
    let expected_status = if decline { 0 } else { -Signal::INT.as_raw() };
    let shown = drive_inline(command, 32, &steps, expected_status);
    let receipt = base.0.join("opened");
    if decline {
        assert!(!receipt.exists());
        assert!(!shown.contains("dashboard_ready"));
        return;
    }
    let opened = fs::read_to_string(receipt).unwrap();
    let fields: Vec<_> = opened.lines().collect();
    let [pid, observed_home, observed_config, redirect] = fields[..] else {
        panic!("unexpected browser opener arguments and environment: {opened:?}");
    };
    assert_eq!(
        pid,
        fs::read_to_string(base.0.join("setup.pid")).unwrap().trim()
    );
    assert_eq!(Path::new(observed_home), home);
    assert_eq!(
        observed_config,
        if explicit {
            "unset"
        } else {
            config.to_str().unwrap()
        }
    );
    assert_eq!(
        Path::new(redirect).parent().unwrap(),
        home.join(".local/state/langspan")
    );
}

#[test]
fn dashboard_handoff_decline_leaves_the_browser_closed() {
    dashboard_offer(DashboardOffer::Decline);
}

#[test]
fn dashboard_handoff_keeps_the_pid_and_uses_the_explicit_home_until_sigint() {
    dashboard_offer(DashboardOffer::ExplicitHome);
}

#[test]
fn dashboard_handoff_keeps_the_pid_and_inherited_environment_until_sigint() {
    dashboard_offer(DashboardOffer::InheritedHome);
}

#[test]
fn compact_setup_names_the_next_step_on_one_line() {
    let base = Base::new();
    let shown = run_at_size(
        &base.home(),
        &base.0,
        &["setup", "--interactive"],
        &[("Choose agents", "q")],
        "xterm-256color",
        24,
    );
    let header = shown
        .lines()
        .find(|line| line.contains("LangSpan"))
        .unwrap();
    assert!(
        header.contains("Connect agents to this checkout."),
        "{header}"
    );
    assert!(header.chars().count() <= 58, "{header}");
}

#[test]
fn text_only_setup_shows_the_setup_heading() {
    let base = Base::new();
    let shown = run_at_size(
        &base.home(),
        &base.0,
        &["setup", "--interactive"],
        &[("to quit) >", "q\n")],
        "dumb",
        30,
    );
    let header = shown
        .lines()
        .find(|line| line.contains("LangSpan"))
        .unwrap();
    assert!(header.contains("LangSpan setup"), "{header}");
}

#[test]
fn inline_picker_can_toggle_agents_and_inspect_the_plan_before_cancelling() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let before = base.snapshot();
    let shown = native_guide(
        &base,
        &[
            ("review", " \r"),
            ("continue", "f"),
            ("continue", "\x1b"),
            ("review", "\r"),
            ("continue", "q"),
        ],
    );
    assert!(!shown.contains("\x1b[1;1H\x1b[J"), "{shown}");
    assert_eq!(shown.matches("Review changes").count(), 2, "{shown}");
    assert!(shown.contains(".codex/hooks.json"), "{shown}");
    assert!(!shown.contains(".claude/settings.json"), "{shown}");
    assert!(shown.contains("Nothing was changed."), "{shown}");
    assert!(!shown.contains("\x1b[?1049h"), "{shown}");
    assert_eq!(base.snapshot(), before);
}

#[test]
fn inline_approval_saves_config_and_offers_the_interface_without_opening_it() {
    let base = Base::new();
    let shown = native_guide(
        &base,
        &[("review", "\r"), ("continue", "\r"), ("continue", "q")],
    );
    assert!(
        base.home().join(".claude/settings.json").is_file(),
        "{shown}"
    );
    assert!(shown.contains("Unchecked"), "{shown}");
    assert!(shown.contains("Open LangSpan"), "{shown}");
    assert!(!shown.contains("\x1b[?1049h"), "{shown}");
}

/// The terminal interface takes the screen over in the alternate buffer.
const INTERFACE: &str = "\x1b[?1049h";

#[test]
fn bare_langspan_lands_in_the_interface_after_the_guide() {
    let base = Base::new();
    let shown = inline_run(
        &base.home(),
        &base.0,
        &[],
        &[
            ("Found your AI tools", "\r"),
            ("Open workspace", "\r"),
            ("1 Progress", "q"),
        ],
    );
    assert!(
        base.home().join(".claude/settings.json").is_file(),
        "{shown}"
    );
    let (guide, interface) = shown.split_once(INTERFACE).expect(&shown);
    assert!(!guide.contains("More actions"), "{shown}");
    assert!(interface.contains("LangSpan"), "{shown}");
    assert!(interface.contains("1 Progress"), "{shown}");
    assert!(interface.contains("2 Map"), "{shown}");
}

#[test]
fn bare_langspan_opens_the_interface_once_an_agent_is_set_up() {
    let base = Base::new();
    native_guide(
        &base,
        &[("review", "\r"), ("continue", "\r"), ("continue", "q")],
    );
    let setup = || {
        let mut files = base.snapshot_of_setup();
        files.retain(|(path, _)| !path.ends_with("live.log"));
        files
    };
    let before = setup();
    let shown = inline_run(&base.home(), &base.0, &[], &[(INTERFACE, "q")]);
    let (guide, interface) = shown.split_once(INTERFACE).expect(&shown);
    assert!(!guide.contains("Choose agents"), "{shown}");
    assert!(!guide.contains("Review changes"), "{shown}");
    assert!(interface.contains("1 Progress"), "{shown}");
    assert_eq!(setup(), before);
    let setup = native_guide(&base, &[("Choose agents", "q")]);
    assert!(!setup.contains(INTERFACE), "{setup}");
}

#[test]
fn bare_langspan_opens_the_interface_when_the_claude_plugin_is_enabled() {
    let base = Base::new();
    fs::write(
        base.home().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let shown = inline_run(&base.home(), &base.0, &[], &[(INTERFACE, "q")]);
    let (guide, interface) = shown.split_once(INTERFACE).expect(&shown);
    assert!(!guide.contains("Choose agents"), "{shown}");
    assert!(interface.contains("1 Progress"), "{shown}");
    assert_eq!(
        fs::read_to_string(base.home().join(".claude/settings.json")).unwrap(),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#
    );
}

#[test]
fn bare_langspan_runs_the_guide_when_the_claude_plugin_is_turned_off() {
    let base = Base::new();
    fs::write(
        base.home().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":false}}"#,
    )
    .unwrap();
    let shown = terminal_output(&base, &[], "q\n", true, false);
    assert!(shown.contains("Choose agents"), "{shown}");
    assert!(!shown.contains(INTERFACE), "{shown}");
    let bare = inline_run(&base.home(), &base.0, &[], &[("Found your AI tools", "q")]);
    assert!(bare.contains("Found your AI tools"), "{bare}");
    assert!(bare.contains(INTERFACE), "{bare}");
    assert!(!bare.contains("Choose agents"), "{bare}");
    assert_eq!(
        fs::read_to_string(base.home().join(".claude/settings.json")).unwrap(),
        r#"{"enabledPlugins":{"langspan@langspan":false}}"#
    );
}

#[test]
fn bare_langspan_runs_the_guide_when_the_saved_settings_name_a_missing_langspan() {
    let base = Base::new();
    native_guide(
        &base,
        &[("review", "\r"), ("continue", "\r"), ("continue", "q")],
    );
    let exe = fs::canonicalize(env!("CARGO_BIN_EXE_langspan")).unwrap();
    let exe = exe.to_str().unwrap();
    let mut moved = 0;
    for file in [".claude/settings.json", ".claude.json"] {
        let path = base.home().join(file);
        let text = fs::read_to_string(&path).unwrap();
        moved += text.matches(exe).count();
        fs::write(&path, text.replace(exe, "/nonexistent/langspan")).unwrap();
    }
    assert!(moved > 0, "the settings do not name {exe}");
    let bare = inline_run(&base.home(), &base.0, &[], &[("Found your AI tools", "q")]);
    assert!(bare.contains("Found your AI tools"), "{bare}");
    assert!(bare.contains(INTERFACE), "{bare}");
    assert!(!bare.contains("Choose agents"), "{bare}");
    assert!(
        fs::read_to_string(base.home().join(".claude/settings.json"))
            .unwrap()
            .contains("/nonexistent/langspan")
    );
    // The menu places each word on its own, so wait for the label's last: "Needs update".
    let shown = native_guide(&base, &[("update", "q")]);
    assert!(shown.contains("Choose agents"), "{shown}");
    assert!(!shown.contains(INTERFACE), "{shown}");
}

#[test]
fn bare_langspan_runs_the_guide_when_the_settings_are_another_coordinators() {
    let base = Base::new();
    let other = base.0.join("other");
    let installed = base.run(
        &[
            "--state-dir",
            other.to_str().unwrap(),
            "install",
            "--hosts",
            "claude-code",
            "--apply",
            "--home",
            base.home().to_str().unwrap(),
        ],
        None,
    );
    assert!(installed.status.success(), "{}", text(&installed));
    let bare = inline_run(&base.home(), &base.0, &[], &[("Found your AI tools", "q")]);
    assert!(bare.contains("Found your AI tools"), "{bare}");
    assert!(bare.contains(INTERFACE), "{bare}");
    assert!(!bare.contains("Choose agents"), "{bare}");
    // The last word of "Uses another coordinator".
    let shown = native_guide(&base, &[("coordinator", "q")]);
    assert!(shown.contains("Choose agents"), "{shown}");
    assert!(!shown.contains(INTERFACE), "{shown}");
}

#[test]
fn bare_langspan_in_a_small_terminal_runs_the_plain_guide_which_asks_first() {
    let base = Base::new();
    let shown = terminal_output(&base, &[], "\ny\nn\n", true, false);
    assert!(shown.contains("Choose agents"), "{shown}");
    assert!(shown.contains("Open LangSpan now? [y/N]"), "{shown}");
    assert!(!shown.contains(INTERFACE), "{shown}");
    assert!(
        base.home().join(".claude/settings.json").is_file(),
        "{shown}"
    );
}

#[test]
fn inline_setup_resumes_a_saved_connection_in_the_same_checkout() {
    let base = Base::new();
    assert!(
        Process::new("git")
            .arg("init")
            .arg("--quiet")
            .arg(&base.0)
            .status()
            .unwrap()
            .success()
    );
    let shown = native_guide(
        &base,
        &[("review", "\r"), ("continue", "\r"), ("continue", "q")],
    );
    assert!(shown.contains("Startup hook Waiting"), "{shown}");
    assert!(shown.contains("MCP briefing Waiting"), "{shown}");
    let before = base.snapshot_of_setup();
    let resumed = native_guide(&base, &[("continue", "\r"), ("continue", "q")]);
    assert!(resumed.contains("Claude Code connection"), "{resumed}");
    assert!(!resumed.contains("Review changes"), "{resumed}");
    assert_eq!(base.snapshot_of_setup(), before);
}

#[test]
fn external_exit_signals_restore_the_inline_menu_without_applying() {
    let base = Base::new();
    let before = base.snapshot();
    for signal in ["SIGTERM", "SIGHUP", "SIGINT"] {
        let shown = native_guide(&base, &[("review", "\r"), ("continue", signal)]);
        assert!(shown.contains("\x1b[?25h"), "{shown}");
        assert_eq!(base.snapshot(), before);
    }
}

#[test]
fn paths_are_escaped_in_the_full_file_preview_and_connection_instructions() {
    let base = Base::new();
    let parent = base.0.join("check\x1b[2J\u{202e}out");
    fs::create_dir(&parent).unwrap();
    assert!(
        Process::new("git")
            .args(["init", "--quiet"])
            .arg(&parent)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(parent.join(".codex")).unwrap();
    let detail = native_guide_in(
        &parent,
        &base.0,
        &[("review", "\r"), ("continue", "f"), ("continue", "q")],
    );
    assert!(!detail.contains("check\x1b[2J"), "{detail}");
    assert!(!detail.contains('\u{202e}'), "{detail}");
    assert!(
        detail.contains(r"check\u{1b}[2J\u{202e}out/.codex/hooks.json"),
        "{detail}"
    );
    let shown = native_guide_in(
        &base.home(),
        &parent,
        &[("review", "\r"), ("continue", "\r"), ("continue", "q")],
    );
    assert!(!shown.contains("check\x1b[2J"), "{shown}");
    assert!(!shown.contains('\u{202e}'), "{shown}");
    assert!(shown.contains(r"check\u{1b}[2J\u{202e}out"), "{shown}");
}

#[test]
fn an_adopted_policy_shows_its_quarantine_or_how_to_add_one() {
    let base = Base::new();
    let root = &base.0;
    support::git(root, &["init", "-q", "-b", "trunk"]);
    fs::write(root.join(".gitignore"), "home/\n").unwrap();
    fs::create_dir(root.join(".langspan")).unwrap();
    let policy = root.join(".langspan/land.json");
    fs::write(&policy, r#"{"version":1,"onto":"trunk","gate":["make"]}"#).unwrap();
    support::git(root, &["add", "."]);
    support::git(root, &["commit", "-q", "-m", "policy"]);
    let shown = terminal_output(&base, &["setup", "repository"], "", false, false);
    assert!(shown.contains("already has a landing policy"), "{shown}");
    assert!(shown.contains("Quarantine     Off"), "{shown}");
    assert!(
        shown.contains(r#""quarantine": ".langspan/quarantine.json""#),
        "{shown}"
    );
    assert!(
        shown
            .lines()
            .any(|line| line.trim() == r#"{"version": 1, "tests": []}"#),
        "{shown}"
    );

    fs::write(
        &policy,
        r#"{"version":1,"onto":"trunk","gate":["make"],"quarantine":".langspan/flaky.json"}"#,
    )
    .unwrap();
    support::git(root, &["commit", "-q", "-am", "quarantine"]);
    let shown = terminal_output(&base, &["setup", "repository"], "", false, false);
    assert!(
        shown.contains("Quarantine     .langspan/flaky.json"),
        "{shown}"
    );
    assert!(!shown.contains(r#""quarantine": "#), "{shown}");
}
