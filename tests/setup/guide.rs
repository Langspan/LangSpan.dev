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

fn terminal_settings(slave: &OwnedFd) -> String {
    if cfg!(target_os = "macos") {
        readable(slave, Duration::ZERO);
    }
    format!("{:?}", termios::tcgetattr(slave).unwrap())
}

/// A step that sends what Ctrl-C sends; the test terminal controls no session.
pub(super) const CTRL_C: &str = "\u{3}";

pub(super) fn drive_inline(mut command: Process, rows: u16, steps: &[(&str, &str)]) -> String {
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
    let mut shown = String::new();
    let mut raw = Vec::new();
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
        raw.extend_from_slice(&buffer[..read]);
        shown = support::terminal::plain(&raw);
        while let Some((&(needle, keys), rest)) = steps.split_first() {
            if !shown.contains(needle) {
                break;
            }
            steps = rest;
            if keys == CTRL_C {
                let pid = rustix::process::Pid::from_child(&child);
                rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();
                continue;
            }
            master.write_all(keys.as_bytes()).unwrap();
        }
    };
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let status = child.wait().unwrap();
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

pub(super) fn inline_terminal(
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

include!("../critical_flows/guide.rs");

/// Bare `langspan` on a terminal, with no coordinator to answer.
fn bare(base: &Base) -> String {
    let started = Instant::now();
    let shown = inline_run(&base.home(), &base.0, &[], &[]);
    assert!(started.elapsed() < Duration::from_secs(5));
    shown
}

const PREVIEW: &str = "LangSpan is not set up yet.";
const APPLY: &str = "To set this up, run: langspan setup";

fn set_up(base: &Base) {
    let home = base.home();
    let args = ["setup", "--hosts", "claude-code", "--yes", "--home"];
    let installed = base.run(&[&args[..], &[home.to_str().unwrap()]].concat(), None);
    assert!(installed.status.success(), "{}", text(&installed));
}

#[test]
fn bare_langspan_shows_the_plan_and_changes_nothing_before_setup() {
    let base = Base::new();
    let before = base.snapshot();
    let shown = bare(&base);
    for fact in [
        PREVIEW,
        "Claude Code",
        ".claude/settings.json",
        "statusline",
        APPLY,
    ] {
        assert!(shown.contains(fact), "{fact}\n{shown}");
    }
    assert_eq!(base.snapshot(), before);
}

#[test]
fn bare_langspan_is_a_short_status_once_an_agent_is_set_up() {
    let base = Base::new();
    set_up(&base);
    let before = base.snapshot_of_setup();
    let shown = bare(&base);
    assert!(shown.contains("Connected: Claude Code"), "{shown}");
    assert!(shown.contains("langspan watch"), "{shown}");
    assert!(!shown.contains(PREVIEW), "{shown}");
    assert_eq!(base.snapshot_of_setup(), before);
}

#[test]
fn setup_keeps_a_status_line_the_person_already_has() {
    let base = Base::new();
    let settings = base.home().join(".claude/settings.json");
    fs::write(
        &settings,
        r#"{"statusLine":{"type":"command","command":"my-line"}}"#,
    )
    .unwrap();
    set_up(&base);
    let written: serde_json::Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    assert_eq!(written["statusLine"]["command"], "my-line", "{written}");
    assert!(written["hooks"]["SessionStart"].is_array(), "{written}");
}

#[test]
fn bare_langspan_counts_an_enabled_claude_plugin_as_connected() {
    let base = Base::new();
    let settings = base.home().join(".claude/settings.json");
    let enabled = r#"{"enabledPlugins":{"langspan@langspan":true}}"#;
    fs::write(&settings, enabled).unwrap();
    let shown = bare(&base);
    assert!(shown.contains("Connected: Claude Code"), "{shown}");
    assert!(!shown.contains(PREVIEW), "{shown}");
    assert_eq!(fs::read_to_string(&settings).unwrap(), enabled);
}

#[test]
fn bare_langspan_shows_the_plan_when_the_claude_plugin_is_turned_off() {
    let base = Base::new();
    let settings = base.home().join(".claude/settings.json");
    let disabled = r#"{"enabledPlugins":{"langspan@langspan":false}}"#;
    fs::write(&settings, disabled).unwrap();
    let shown = bare(&base);
    assert!(shown.contains(PREVIEW), "{shown}");
    assert_eq!(fs::read_to_string(&settings).unwrap(), disabled);
}

#[test]
fn bare_langspan_shows_the_plan_when_the_saved_settings_name_a_missing_langspan() {
    let base = Base::new();
    set_up(&base);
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
    let shown = bare(&base);
    assert!(shown.contains(PREVIEW), "{shown}");
    assert!(
        fs::read_to_string(base.home().join(".claude/settings.json"))
            .unwrap()
            .contains("/nonexistent/langspan")
    );
}

#[test]
fn bare_langspan_shows_the_plan_when_the_settings_are_another_coordinators() {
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
    let shown = bare(&base);
    assert!(shown.contains(PREVIEW), "{shown}");
}

#[test]
fn setup_for_grok_alone_leaves_claude_unchanged_and_reads_as_connected() {
    let base = Base::new();
    fs::create_dir(base.home().join(".grok")).unwrap();
    let claude = base.home().join(".claude/settings.json");
    let bytes = b"{\r\n  \"theme\": \"dark\",\r\n  \"keep\": true\r\n}\r\n";
    fs::write(&claude, bytes).unwrap();
    let home = base.home();
    let args = ["setup", "--hosts", "", "--grok", "yes", "--yes", "--home"];
    let installed = base.run(&[&args[..], &[home.to_str().unwrap()]].concat(), None);
    assert!(installed.status.success(), "{}", text(&installed));
    assert!(home.join(".grok/hooks/langspan.json").is_file());
    let shown = bare(&base);
    assert!(shown.contains("Connected: Grok Build"), "{shown}");
    assert!(shown.contains("Not connected: Claude Code"), "{shown}");
    assert_eq!(fs::read(&claude).unwrap(), bytes);
}

#[test]
fn bare_langspan_leaves_a_coordinator_that_never_answers() {
    let base = Base(support::socket_fits(support::scratch_dir(
        "ls-bare-stalled",
    )));
    fs::create_dir_all(base.home().join(".claude")).unwrap();
    fs::write(
        base.home().join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    let state = base.home().join(".local/state/langspan");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    support::private_dir(&state);
    let socket = state.join("daemon.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(socket, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let shown = bare(&base);
    assert!(shown.contains("did not answer"), "{shown}");
    assert!(shown.contains("langspan doctor"), "{shown}");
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
        "Run `langspan setup`: it shows its plan, then asks once."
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

fn repository(base: &Base, args: &[&str]) -> std::process::Output {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &base.home())
        .current_dir(base.0.join("repo"))
        .env_remove(langspan::ipc::autostart::ENV)
        .args(["setup", "repository"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// `langspan setup repository` as an agent runs it: no terminal, one flag
/// to write what the plan showed.
#[test]
fn setup_repository_without_a_terminal_shows_its_plan_and_writes_it_only_with_yes() {
    let base = Base(support::socket_fits(support::scratch_dir("ls-setup-repo")));
    fs::create_dir_all(base.home().join(".claude")).unwrap();
    let root = base.0.join("repo");
    fs::create_dir(&root).unwrap();
    support::git(&root, &["init", "-q", "-b", "main"]);
    let policy = root.join(".langspan/land.json");
    let refuses = |args: &[&str], why: &str| {
        let output = repository(&base, args);
        let shown = text(&output);
        assert!(!output.status.success() && shown.contains(why), "{shown}");
        assert!(!policy.exists());
    };
    let shows = |args: &[&str], facts: &[&str]| {
        let output = repository(&base, args);
        let shown = text(&output);
        assert!(output.status.success(), "{shown}");
        for fact in facts {
            assert!(shown.contains(fact), "{fact}\n{shown}");
        }
        shown
    };

    let needs = "Landing needs a Git remote and at least one commit. Everything else works";
    shows(&[], &["Workspace", needs]);
    shows(
        &["--state-dir", base.0.join("s").to_str().unwrap()],
        &[needs],
    );
    support::git(&root, &["remote", "add", "origin", "."]);
    shows(&["--yes"], &["(registered)", needs]);
    support::git(&root, &["commit", "-q", "--allow-empty", "-m", "initial"]);
    shows(
        &[],
        &["Nothing was changed", "--onto BRANCH", "--check COMMAND"],
    );
    refuses(
        &["--onto", "trunk", "--check", "make"],
        "Branch trunk exists neither",
    );
    support::git(&root, &["branch", "trunk"]);
    refuses(&["--remote", "team"], "team is not a Git remote here");
    refuses(
        &["--yes", "--onto", "trunk"],
        "No landing policy was written",
    );
    let chosen = ["--onto", "trunk", "--check", "make check"];
    let shown = shows(
        &chosen,
        &["Landing check  make check", "Nothing was changed"],
    );
    assert!(
        shown.contains(
            "langspan setup repository --remote 'origin' --onto 'trunk' --check 'make check' --yes"
        ),
        "{shown}"
    );
    assert!(!policy.exists());

    let approved = [&chosen[..], &["--yes"]].concat();
    shows(&approved, &["(registered)", "Created .langspan/land.json"]);
    let written: serde_json::Value = serde_json::from_slice(&fs::read(&policy).unwrap()).unwrap();
    assert_eq!(
        (&written["onto"], &written["gate"]),
        (&"trunk".into(), &serde_json::json!(["make", "check"]))
    );
    let listed = text(&base.run(&["workspace", "list"], None));
    assert!(
        listed.contains(fs::canonicalize(&root).unwrap().to_str().unwrap()),
        "{listed}"
    );
    shows(&approved, &["already has a landing policy"]);
}

/// On a terminal it asks once; anything but yes writes nothing.
#[test]
fn setup_repository_asks_once_on_a_terminal() {
    let base = Base::new();
    let root = &base.0;
    support::git(root, &["init", "-q", "-b", "main"]);
    support::git(root, &["commit", "-q", "--allow-empty", "-m", "initial"]);
    support::git(root, &["branch", "trunk"]);
    support::git(root, &["remote", "add", "origin", "."]);
    let policy = root.join(".langspan/land.json");
    for (answer, written) in [("n\n", false), ("y\n", true)] {
        let mut command =
            inline_terminal(&base.home(), root, env!("CARGO_BIN_EXE_langspan"), "xterm");
        command.args(["setup", "repository", "--onto", "trunk", "--check", "make"]);
        drive_inline(command, 32, &[("Create this landing policy?", answer)]);
        assert_eq!(policy.exists(), written, "{answer}");
    }
}

/// Landing on the branch releases come from is asked about on its own.
#[test]
fn setup_repository_needs_a_separate_yes_for_the_release_branch() {
    let base = Base(support::socket_fits(support::scratch_dir("ls-setup-rel")));
    fs::create_dir_all(base.home().join(".claude")).unwrap();
    let root = base.0.join("repo");
    fs::create_dir(&root).unwrap();
    support::git(&root, &["init", "-q", "-b", "main"]);
    support::git(&root, &["commit", "-q", "--allow-empty", "-m", "initial"]);
    support::git(&root, &["remote", "add", "origin", "."]);
    support::git(&root, &["fetch", "-q", "origin"]);
    let head = ["symbolic-ref", "refs/remotes/origin/HEAD"];
    support::git(&root, &[&head[..], &["refs/remotes/origin/main"]].concat());
    let policy = root.join(".langspan/land.json");
    let chosen = ["--onto", "main", "--check", "make"];

    let refused = repository(&base, &[&chosen[..], &["--yes"]].concat());
    assert!(!refused.status.success(), "{}", text(&refused));
    let said = String::from_utf8_lossy(&refused.stderr).into_owned();
    assert!(said.contains("add --release-branch"), "{said}");
    let plan = text(&repository(&base, &chosen));
    assert!(
        plan.contains("--check 'make' --release-branch --yes"),
        "{plan}"
    );
    assert!(!policy.exists());

    const RELEASE: &str = "Use the release branch for landings?";
    const CREATE: &str = "Create this landing policy?";
    let refuse: &[_] = &[(RELEASE, "n\n")];
    let accept: &[_] = &[(RELEASE, "y\n"), (CREATE, "y\n")];
    for (steps, written) in [(refuse, false), (accept, true)] {
        let binary = env!("CARGO_BIN_EXE_langspan");
        let mut command = inline_terminal(&base.home(), &root, binary, "xterm");
        command.args(["setup", "repository"]).args(chosen);
        drive_inline(command, 32, steps);
        assert_eq!(policy.exists(), written, "{steps:?}");
    }
}
