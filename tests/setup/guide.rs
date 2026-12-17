use super::{Base, Duration, Instant, Output, Process, Write, fs, support, text};
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::{pty, termios};
use std::io::Read;
use std::ops::{Deref, DerefMut};
use std::os::fd::{AsFd, OwnedFd};
use std::process::Child;

fn terminal_output(base: &Base, args: &[&str]) -> String {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &base.home());
    command
        .current_dir(&base.0)
        .env("TERM", "xterm-256color")
        .env("LC_ALL", "C.UTF-8")
        .args(args);
    command.env("NO_COLOR", "1");
    let output = answer_on_terminal(command);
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

fn answer_on_terminal(mut command: Process) -> Output {
    let (mut master, slave) = pty_pair();
    let mut attrs = termios::tcgetattr(&slave).unwrap();
    attrs.local_modes.remove(termios::LocalModes::ECHO);
    termios::tcsetattr(&slave, termios::OptionalActions::Now, &attrs).unwrap();
    let mut child = spawn_on(&mut command, &slave);
    drop(command);
    drop(slave);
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

#[test]
fn inline_driver_keeps_text_that_scrolls_off_in_one_write() {
    let mut command = Process::new("printf");
    command.arg("first\\nsecond\\nthird\\n");
    let shown = drive_inline(command, 2, &[]);
    assert!(shown.contains("first"), "{shown}");
}

fn drive_inline(mut command: Process, rows: u16, steps: &[(&str, &str)]) -> String {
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
    let mut steps = steps;
    let mut parser = vt100::Parser::new(rows, 96, 0);
    let mut query = [0; 4];
    let mut frames = Vec::new();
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
        let mut bytes = buffer[..read].iter().copied().peekable();
        while let Some(byte) = bytes.next() {
            parser.process(&[byte]);
            query.rotate_left(1);
            query[3] = byte;
            if &query == b"\x1b[6n" {
                let (row, col) = parser.screen().cursor_position();
                write!(master, "\x1b[{};{}R", row + 1, col + 1).unwrap();
            }
            if bytes.peek().is_some_and(|next| !next.is_ascii_control()) {
                continue;
            }
            let frame = parser.screen().contents();
            while let Some((&(needle, keys), rest)) = steps.split_first() {
                if !frame.contains(needle) {
                    break;
                }
                steps = rest;
                master.write_all(keys.as_bytes()).unwrap();
                if !keys.is_empty() {
                    break;
                }
            }
            if frames.last() != Some(&frame) {
                frames.push(frame);
            }
        }
    };
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let status = child.wait().unwrap();
    let shown = frames.join("\n");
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
    assert!(status.success(), "{status}: {shown}");
    shown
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
    drive_inline(command, rows, steps)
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

const INTERFACE: &str = "? for shortcuts";
const QUIT: &str = "\x03\x03";

#[test]
fn inline_driver_recognizes_a_prompt_completed_by_a_partial_redraw() {
    let mut command = Process::new("printf");
    command.arg("pending\\rs");
    let shown = drive_inline(command, 10, &[("sending", "")]);
    assert!(shown.contains("sending"), "{shown}");
}

#[test]
fn bare_langspan_shows_plain_help_on_a_text_only_terminal() {
    let home = support::scratch_dir("ls-text-terminal");
    for term in ["dumb", ""] {
        let shown = run_at_size(&home, &home, &[], &[], term, 32);
        assert!(shown.contains("Usage: langspan"), "{shown}");
        assert!(!shown.contains(INTERFACE), "{shown}");
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn bare_langspan_lands_in_the_interface_after_the_guide() {
    let base = Base::new();
    let shown = inline_run(
        &base.home(),
        &base.0,
        &[],
        &[
            ("Connect them?", "\r"),
            ("⏺ Connected", ""),
            (INTERFACE, QUIT),
        ],
    );
    assert!(
        base.home().join(".claude/settings.json").is_file(),
        "{shown}"
    );
    let (guide, interface) = shown.split_once("⏺ Connected").expect(&shown);
    assert!(!guide.contains("More actions"), "{shown}");
    assert!(interface.contains("LangSpan"), "{shown}");
    assert!(interface.contains(INTERFACE), "{shown}");
    assert!(interface.contains("No agents yet"), "{shown}");
}

#[test]
fn bare_langspan_opens_the_interface_once_an_agent_is_set_up() {
    let base = Base::new();
    let installed = base.run(
        &[
            "setup",
            "--hosts",
            "claude-code",
            "--home",
            base.home().to_str().unwrap(),
            "--yes",
        ],
        None,
    );
    assert!(installed.status.success(), "{}", text(&installed));
    let setup = || {
        let mut files = base.snapshot_of_setup();
        files.retain(|(path, _)| !path.ends_with("live.log"));
        files
    };
    let before = setup();
    let shown = inline_run(&base.home(), &base.0, &[], &[(INTERFACE, QUIT)]);
    let (guide, _) = shown.split_once(INTERFACE).expect(&shown);
    assert!(!guide.contains("Choose agents"), "{shown}");
    assert!(!guide.contains("Review changes"), "{shown}");
    assert!(!shown.contains("Connect them?"), "{shown}");
    assert_eq!(setup(), before);
}

#[test]
fn bare_langspan_opens_the_interface_when_the_claude_plugin_is_enabled() {
    let base = Base::new();
    fs::write(
        base.home().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let shown = inline_run(&base.home(), &base.0, &[], &[(INTERFACE, QUIT)]);
    let (guide, _) = shown.split_once(INTERFACE).expect(&shown);
    assert!(!guide.contains("Choose agents"), "{shown}");
    assert!(!shown.contains("Connect them?"), "{shown}");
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
    let bare = inline_run(&base.home(), &base.0, &[], &[("Connect them?", QUIT)]);
    assert!(bare.contains("Connect them?"), "{bare}");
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
    let installed = base.run(
        &[
            "setup",
            "--hosts",
            "claude-code",
            "--home",
            base.home().to_str().unwrap(),
            "--yes",
        ],
        None,
    );
    assert!(installed.status.success(), "{}", text(&installed));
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
    let bare = inline_run(&base.home(), &base.0, &[], &[("Connect them?", QUIT)]);
    assert!(bare.contains("Connect them?"), "{bare}");
    assert!(bare.contains(INTERFACE), "{bare}");
    assert!(!bare.contains("Choose agents"), "{bare}");
    assert!(
        fs::read_to_string(base.home().join(".claude/settings.json"))
            .unwrap()
            .contains("/nonexistent/langspan")
    );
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
    let bare = inline_run(&base.home(), &base.0, &[], &[("Connect them?", QUIT)]);
    assert!(bare.contains("Connect them?"), "{bare}");
    assert!(bare.contains(INTERFACE), "{bare}");
    assert!(!bare.contains("Choose agents"), "{bare}");
}

#[test]
fn bare_langspan_in_a_small_terminal_opens_the_tui_without_applying() {
    let base = Base::new();
    let before = base.snapshot_of_setup();
    let shown = run_at_size(
        &base.home(),
        &base.0,
        &[],
        &[("Connect them?", QUIT)],
        "xterm-256color",
        10,
    );
    assert!(shown.contains("Connect them?"), "{shown}");
    assert_eq!(base.snapshot_of_setup(), before);
}

#[test]
fn interactive_alias_leaves_the_browser_closed() {
    let home = support::scratch_dir("ls-menu");
    fs::create_dir(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let receipt = home.join("opened");
    support::write_executable(home.join(opener), "#!/bin/sh\n: > \"$HOME/opened\"\n");
    let mut command = inline_terminal(&home, &home, env!("CARGO_BIN_EXE_langspan"), "xterm");
    command
        .env("PATH", &home)
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["setup", "--interactive", "--home"])
        .arg(&home);
    let shown = drive_inline(command, 32, &[]);
    assert!(!receipt.exists());
    fs::remove_dir_all(home).unwrap();
    assert!(!shown.to_lowercase().contains("browser"), "{shown}");
    assert!(!shown.contains("dashboard_ready"), "{shown}");
}

#[test]
fn interactive_alias_exits_on_a_terminal_without_waiting_for_input() {
    let base = Base::new();
    let before = base.snapshot();
    let shown = terminal_output(&base, &["setup", "--interactive"]);
    assert_eq!(
        shown.trim_end(),
        "For TUI onboarding, run `langspan` in a terminal."
    );
    assert_eq!(base.snapshot(), before);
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
    let shown = terminal_output(&base, &["setup", "repository"]);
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
    let shown = terminal_output(&base, &["setup", "repository"]);
    assert!(
        shown.contains("Quarantine     .langspan/flaky.json"),
        "{shown}"
    );
    assert!(!shown.contains(r#""quarantine": "#), "{shown}");
}
