#![cfg(unix)]

use rustix::termios::{self, LocalModes};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};
use support::terminal;
use tui_grid::Grid;

mod support;
#[path = "support/tui_grid.rs"]
mod tui_grid;

#[test]
#[ignore = "leads the real binary's terminal session"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}

#[test]
fn invalid_utf8_argument_reports_usage_error() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let scene = Scene::new(&[], Repo::Plain);
    for prefix in [&["status", "--mine", "--session"][..], &["--json"], &[]] {
        let output = scene
            .command(prefix)
            .arg(OsStr::from_bytes(&[0xff]))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["level"], "error");
        assert!(error["message"].as_str().unwrap().contains("UTF-8"));
    }
}

#[test]
fn rt_grok_path() {
    let root = support::scratch_dir("rt-grok");
    let home = root.join("home");
    let repo = root.join("repo");
    let bin = root.join("bin");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&repo).unwrap();
    support::git(&repo, &["init", "--quiet"]);
    support::fake_services(&bin);
    support::write_executable(
        bin.join("launchctl"),
        include_bytes!("../docs/assets/recordings/launchctl.sh"),
    );
    for host in ["claude", "codex", "grok", "agy"] {
        support::write_executable(bin.join(host), "#!/bin/sh\nexit 0\n");
    }
    for (rows, cols) in [(24, 80), (40, 120), (15, 60)] {
        let mut command = Command::new(support::langspan_executable());
        command
            .current_dir(&repo)
            .env("HOME", &home)
            .env("LANGSPAN_STATE_DIR", support::socket_fits(root.join("st")))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("TERM", "xterm-256color")
            .env("PATH", support::launch_path(&bin));
        let mut tui = tui_grid::Grid::open(&command, rows, cols);
        tui.see("Say what you want built, or / for commands");
        tui.session.send(b"ship grok\r");
        tui.see("Start a swarm on");
        let found = tui.parser.screen().contents();
        drop(tui);

        command.arg("setup");
        let mut cli = support::terminal::Session::lead_as("session", &command, true, rows, cols);
        cli.send(b"n\n");
        assert!(!cli.pump(Duration::from_secs(15)), "setup did not exit");
        let plan = cli.flat();
        assert!(cli.child.child().wait().unwrap().success(), "{plan}");
        assert!(
            ["Claude Code", "Codex", "Grok Build", "Antigravity"]
                .iter()
                .all(|host| found.contains(host))
                && plan.contains(".grok/hooks/langspan.json would be created"),
            "{cols}x{rows}\n{found}\n{plan}"
        );
        assert!(!home.join(".grok").exists());
    }
    fs::remove_dir_all(root).unwrap();
}

const SIZES: [(u16, u16); 2] = [(24, 80), (40, 120)];
const FIRST_RUN: [(u16, u16); 3] = [(24, 80), (40, 120), (15, 60)];
const HOSTS: [&str; 4] = ["claude", "codex", "grok", "agy"];
const PROMPT: &str = "│ > Say what you want built";
const GOAL: &str = "ship the feature";
const DIALOG: &str = "Start a swarm on";
const NO_HOSTS: &str = "No AI coding tools found";
const KEYS: &str = "Tab complete";

#[derive(Clone, Copy)]
enum Repo {
    Commit,
    Empty,
    Plain,
}

struct Scene {
    root: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    bin: PathBuf,
    state: PathBuf,
    env: Vec<(&'static str, String)>,
}

impl Scene {
    fn new(hosts: &[&str], repo: Repo) -> Self {
        let root = support::scratch_dir("rtj");
        let scene = Self {
            home: root.join("home"),
            repo: root.join("repo"),
            bin: root.join("bin"),
            state: support::socket_fits(root.join("s")),
            env: Vec::new(),
            root,
        };
        for dir in [&scene.home, &scene.repo, &scene.state] {
            support::private_dir(dir);
        }
        support::fake_services(&scene.bin);
        support::write_executable(
            scene.bin.join("launchctl"),
            include_bytes!("../docs/assets/recordings/launchctl.sh"),
        );
        for host in hosts {
            support::write_executable(scene.bin.join(host), "#!/bin/sh\necho 1.0.0\n");
        }
        match repo {
            Repo::Commit => {
                support::git_fixed_date(&scene.repo, &["init", "-q"]);
                support::git_fixed_date(&scene.repo, &["commit", "--allow-empty", "-qm", "init"]);
            }
            Repo::Empty => {
                support::git_fixed_date(&scene.repo, &["init", "-q"]);
            }
            Repo::Plain => {}
        }
        scene
    }

    fn with(mut self, key: &'static str, value: &str) -> Self {
        self.env.push((key, value.to_owned()));
        self
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(support::langspan_executable());
        command
            .args(args)
            .current_dir(&self.repo)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", support::launch_path(&self.bin))
            .env("LANGSPAN_STATE_DIR", &self.state)
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_NO_ANIMATION", "1")
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color");
        for (key, value) in &self.env {
            command.env(key, value);
        }
        command
    }

    fn open(&self, args: &[&str], (rows, cols): (u16, u16)) -> Grid {
        Grid::open(&self.command(args), rows, cols)
    }

    fn tui(&self, size: (u16, u16)) -> Grid {
        self.open(&[], size)
    }

    fn prompt(&self, size: (u16, u16)) -> Grid {
        let mut grid = self.tui(size);
        grid.see(PROMPT);
        for help in [true, false] {
            let mut tries = 0;
            loop {
                grid.session.send(b"?");
                if watch(&mut grid, Duration::from_secs(2), |s| {
                    s.contains(KEYS) == help
                }) {
                    break;
                }
                tries += 1;
                assert!(tries < 5, "the prompt never took a key\n{}", shown(&grid));
            }
        }
        grid
    }

    fn dialog(&self, size: (u16, u16)) -> Grid {
        let mut grid = self.prompt(size);
        type_line(&mut grid, GOAL);
        grid.see(DIALOG);
        grid
    }

    fn connected(&self) -> bool {
        self.home.join(".claude/settings.json").exists()
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        for dir in [&self.home, &self.state] {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[track_caller]
fn closed(grid: &mut Grid, needle: &str) {
    let gone = watch(grid, Duration::from_secs(15), |shown| {
        !shown.contains(needle)
    });
    assert!(gone, "{needle} still shown after 15 s\n{}", shown(grid));
}

fn shown(grid: &Grid) -> String {
    grid.parser.screen().contents()
}

fn type_line(grid: &mut Grid, line: &str) {
    grid.session.send(line.as_bytes());
    grid.session.send(b"\r");
}

fn feed(grid: &mut Grid, mut bytes: &[u8]) {
    const ASK: &[u8] = b"\x1b[6n";
    while let Some(at) = bytes.windows(ASK.len()).position(|w| w == ASK) {
        grid.parser.process(&bytes[..at + ASK.len()]);
        let (y, x) = grid.parser.screen().cursor_position();
        grid.session
            .send(format!("\x1b[{};{}R", y + 1, x + 1).as_bytes());
        bytes = &bytes[at + ASK.len()..];
    }
    grid.parser.process(bytes);
}

fn watch(grid: &mut Grid, within: Duration, ready: impl Fn(&str) -> bool) -> bool {
    let deadline = Instant::now() + within;
    while !ready(&shown(grid)) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !terminal::readable(&grid.session.master, left) {
            return false;
        }
        match terminal::read_chunk(&mut grid.session.master) {
            Some(bytes) => feed(grid, &bytes),
            None => return false,
        }
    }
    true
}

#[track_caller]
fn finish(grid: &mut Grid) -> ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero() && terminal::readable(&grid.session.master, left),
            "still running after 15 s\n{}",
            shown(grid)
        );
        match terminal::read_chunk(&mut grid.session.master) {
            Some(bytes) => feed(grid, &bytes),
            None => break,
        }
    }
    let status = grid.session.child.child().wait().unwrap();
    let screen = grid.parser.screen();
    assert!(
        !screen.alternate_screen(),
        "alt screen left on\n{}",
        shown(grid)
    );
    let modes = termios::tcgetattr(&grid.session.master)
        .unwrap()
        .local_modes;
    assert!(
        modes.contains(LocalModes::ICANON | LocalModes::ECHO),
        "terminal left raw: {modes:?}\n{}",
        shown(grid)
    );
    let text = shown(grid);
    assert!(!text.contains("panicked"), "{text}");
    status
}

#[track_caller]
fn quits(mut grid: Grid, keys: &[u8]) -> String {
    grid.session.send(keys);
    let status = finish(&mut grid);
    let text = shown(&grid);
    assert!(status.success(), "{status}\n{text}");
    text
}

#[track_caller]
fn leave(mut grid: Grid) -> String {
    grid.session.send(b"\x1b");
    grid.see(PROMPT);
    quits(grid, b"/quit\r")
}

fn resize(grid: &mut Grid, rows: u16, cols: u16) {
    let size = termios::Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    termios::tcsetwinsize(&grid.session.master, size).unwrap();
    grid.parser.screen_mut().set_size(rows, cols);
}

#[test]
fn first_run_with_no_hosts() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in FIRST_RUN {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, GOAL);
        grid.see(NO_HOSTS);
        assert!(!shown(&grid).contains(DIALOG), "{}", shown(&grid));
        leave(grid);
    }
}

#[test]
fn first_run_with_one_host() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    for size in FIRST_RUN {
        let mut grid = scene.dialog(size);
        assert!(
            shown(&grid).contains("Found Claude Code"),
            "{}",
            shown(&grid)
        );
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
    assert!(!scene.connected());
}

#[test]
fn first_run_with_all_four_hosts() {
    let scene = Scene::new(&HOSTS, Repo::Commit);
    for size in FIRST_RUN {
        let mut grid = scene.dialog(size);
        let text = shown(&grid);
        for host in ["Claude Code", "Codex", "Grok Build", "Antigravity"] {
            assert!(text.contains(host), "{host} missing at {size:?}\n{text}");
        }
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
}

#[test]
fn first_run_outside_a_git_repository() {
    let scene = Scene::new(&[], Repo::Plain);
    for size in FIRST_RUN {
        let grid = scene.prompt(size);
        quits(grid, b"/quit\r");
    }
    assert!(!scene.repo.join(".git").exists());
}

#[test]
fn first_run_in_a_repository_with_no_commits() {
    let scene = Scene::new(&[], Repo::Empty);
    for size in FIRST_RUN {
        let grid = scene.prompt(size);
        quits(grid, b"/quit\r");
    }
}

#[test]
fn first_run_with_a_read_only_home() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    fs::set_permissions(&scene.home, fs::Permissions::from_mode(0o500)).unwrap();
    for size in FIRST_RUN {
        let mut grid = scene.dialog(size);
        grid.session.send(b"\r");
        grid.see("Could not connect");
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
    assert!(!scene.connected());
}

#[test]
#[ignore = "RT-RO-HOME-PATH"]
fn first_run_with_a_read_only_home_names_the_directory() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    fs::set_permissions(&scene.home, fs::Permissions::from_mode(0o500)).unwrap();
    let home = scene.home.display().to_string();
    for size in FIRST_RUN {
        let mut grid = scene.dialog(size);
        grid.session.send(b"\r");
        grid.see("Could not connect");
        let text = shown(&grid).split_whitespace().collect::<String>();
        assert!(
            text.contains(&home.split_whitespace().collect::<String>()),
            "{text}"
        );
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
}

#[test]
fn first_run_with_a_read_only_state_directory() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    fs::set_permissions(&scene.state, fs::Permissions::from_mode(0o500)).unwrap();
    for size in FIRST_RUN {
        let mut grid = scene.dialog(size);
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
}

#[test]
fn onboarding_approve_connects_the_host() {
    for size in SIZES {
        let scene = Scene::new(&["claude"], Repo::Commit);
        fs::write(scene.home.join(".claude.json"), "{}").unwrap();
        let mut grid = scene.dialog(size);
        grid.session.send(b"\r");
        grid.until("the connect result", |s| {
            s.contains("Connected") || s.contains("Could not connect")
        });
        assert!(
            shown(&grid).contains("Connected Claude Code") && scene.connected(),
            "{}",
            shown(&grid)
        );
        leave(grid);
    }
}

#[test]
fn onboarding_3_picks_only_the_first_host_and_waits_for_enter() {
    for size in SIZES {
        let scene = Scene::new(&["claude"], Repo::Commit);
        let mut grid = scene.dialog(size);
        grid.session.send(b"3");
        grid.see("❯ 3. Only Claude Code");
        assert!(shown(&grid).contains(DIALOG), "{}", shown(&grid));
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        grid.see(GOAL);
        leave(grid);
        assert!(!scene.connected());
    }
}

#[test]
fn onboarding_dismiss_with_esc() {
    for size in SIZES {
        let scene = Scene::new(&["claude"], Repo::Commit);
        let mut grid = scene.dialog(size);
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        grid.see(GOAL);
        grid.session.send(b"\x1b");
        grid.see(PROMPT);
        quits(grid, b"/quit\r");
        assert!(!scene.connected());
    }
}

#[test]
fn onboarding_ctrl_c_twice_exits_without_connecting() {
    for size in SIZES {
        let scene = Scene::new(&["claude"], Repo::Commit);
        let grid = scene.dialog(size);
        quits(grid, b"\x03\x03");
        assert!(!scene.connected());
    }
}

#[test]
fn onboarding_then_the_first_goal_starts_a_swarm() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/swarm ship the feature");
        grid.see("Could not start a swarm");
        quits(grid, b"/quit\r");
    }
}

#[test]
fn the_first_typed_goal_opens_the_swarm_dialog() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.dialog(size);
        assert!(
            shown(&grid).contains("Start a swarm on \"ship the feature\"?"),
            "{}",
            shown(&grid)
        );
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
}

fn swarm_scene() -> (Scene, support::Owned) {
    let scene = Scene::new(&["claude"], Repo::Commit);
    let daemon = support::coordinator(&scene.state);
    let setup = cli(&scene, &["install", "--hosts", "claude-code", "--apply"]);
    assert!(setup.status.success(), "{setup:?}");
    assert!(scene.connected(), "{setup:?}");
    (scene, daemon)
}

fn start_swarm(scene: &Scene, size: (u16, u16), goal: Option<&str>) -> Grid {
    let mut grid = scene.open(&["swarm", "view"], size);
    grid.see("Swarm control");
    grid.session.send(b"n");
    grid.see("Lead: Claude Code");
    let member = match goal {
        Some(goal) => {
            grid.session.send(goal.as_bytes());
            grid.see(goal);
            "Member 2: Claude Code"
        }
        None => "Member 1: Claude Code",
    };
    grid.session.send(b"\x1b[C");
    grid.see(member);
    grid.session.send(b"\r");
    grid
}

#[test]
fn swarm_start_goal_host_pick_enter() {
    swarm_in_tmux(Some(GOAL));
}

#[test]
fn swarm_start_without_tmux() {
    let (scene, _daemon) = swarm_scene();
    let git = [
        "/usr/bin/git",
        "/bin/git",
        "/usr/local/bin/git",
        "/opt/homebrew/bin/git",
    ]
    .into_iter()
    .find(|git| Path::new(git).exists())
    .unwrap();
    std::os::unix::fs::symlink(git, scene.bin.join("git")).unwrap();
    let only_bin = scene.bin.display().to_string();
    let scene = scene.with("PATH", &only_bin);
    for size in SIZES {
        let mut grid = scene.open(&["swarm", "view"], size);
        grid.see("Swarm control");
        grid.session.send(b"n");
        grid.see("tmux is required to start a swarm");
        grid.session.send(b"\x1b");
        closed(&mut grid, "tmux is required");
        let text = quits(grid, b"q");
        assert!(!text.contains("Lead:"), "{text}");
    }
}

#[test]
fn swarm_start_with_a_tmux_server_running() {
    swarm_in_tmux(None);
}

fn real_tmux() -> Option<PathBuf> {
    let path = std::env::var_os("PATH");
    let found = langspan::tmux::resolve_program("tmux", path.as_deref()).filter(|tmux| {
        let mut probe = Command::new(tmux);
        probe.arg("-V");
        let out = support::run_step("tmux -V", Duration::from_secs(5), probe);
        langspan::tmux::parse_version(&String::from_utf8_lossy(&out.stdout))
            .is_ok_and(|v| v.is_supported())
    });
    if found.is_none() {
        assert!(
            std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_none_or(|v| v != "1"),
            "LANGSPAN_REQUIRE_TOOLS=1 needs tmux 3.2 or later"
        );
        eprintln!("skipped: tmux 3.2 or later is not available");
    }
    found
}

fn swarm_in_tmux(goal: Option<&str>) {
    let Some(program) = real_tmux() else {
        return;
    };
    for size in SIZES {
        let (mut scene, _daemon) = swarm_scene();
        let wrapper = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$HOME/tmux.log\"\nexec '{}' \"$@\"\n",
            program.display()
        );
        support::write_executable(scene.bin.join("tmux"), wrapper);
        support::write_executable(
            scene.bin.join("claude"),
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$HOME/host-argv\"\necho 1.0.0\n",
        );
        let server = TmuxServer::start(&scene, &program, size);
        let found = server.run(&["display-message", "-p", "-t", "outer:", PANE]);
        let (socket, pane) = found.split_once('|').unwrap();
        scene.env = vec![("TMUX", socket.to_owned()), ("TMUX_PANE", pane.to_owned())];
        let _client = server.attach(size);
        let mut grid = start_swarm(&scene, size, goal);
        let status = finish(&mut grid);
        let calls = fs::read_to_string(scene.home.join("tmux.log")).unwrap_or_default();
        let windows = server.run(&["list-windows", "-t", "outer:", "-F", "#{window_name}"]);
        assert!(
            status.success() && windows.lines().any(|name| name == "LangSpan"),
            "{status}\n{windows}\n{}\ntmux calls:\n{calls}",
            shown(&grid)
        );
        assert!(
            !calls.is_empty() && !calls.lines().any(|call| call.split(' ').any(|a| a == "-L")),
            "{calls}"
        );
        if let Some(goal) = goal {
            let argv = scene.home.join("host-argv");
            support::wait_until("the lead to get the goal", Duration::from_secs(15), || {
                fs::read_to_string(&argv).is_ok_and(|log| log.lines().any(|arg| arg == goal))
            });
        }
        let tags = server.run(&[
            "list-panes",
            "-t",
            "outer:LangSpan",
            "-F",
            "#{@langspan-swarm}",
        ]);
        assert!(
            tags.lines().filter(|tag| !tag.is_empty()).count() >= 2,
            "{tags}"
        );
    }
}

const PANE: &str = "#{socket_path},#{pid},#{session_id}|#{pane_id}";

struct TmuxServer {
    program: PathBuf,
    env: Vec<(&'static str, std::ffi::OsString)>,
}

impl TmuxServer {
    fn start(scene: &Scene, program: &Path, (rows, cols): (u16, u16)) -> Self {
        let dir = scene.root.join(format!("t{cols}"));
        support::private_dir(&dir);
        let server = Self {
            program: program.to_owned(),
            env: vec![
                ("HOME", scene.home.clone().into()),
                ("PATH", support::launch_path(&scene.bin)),
                ("TMUX_TMPDIR", dir.into()),
                ("TERM", "xterm-256color".into()),
                ("LANGSPAN_STATE_DIR", scene.state.clone().into()),
                ("LANGSPAN_AUTOSTART", "off".into()),
            ],
        };
        let (rows, cols) = (rows.to_string(), cols.to_string());
        server.run(&["new-session", "-d", "-s", "outer", "-x", &cols, "-y", &rows]);
        server
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .env_clear()
            .envs(self.env.iter().cloned())
            .args(["-L", "rtj", "-f", "/dev/null"])
            .args(args);
        command
    }

    fn attach(&self, (rows, cols): (u16, u16)) -> Grid {
        let mut client = Grid::open(&self.command(&["attach", "-t", "outer"]), rows, cols);
        client.see("[outer]");
        client
    }

    fn output(&self, args: &[&str]) -> std::process::Output {
        let mut command = self.command(args);
        command.stdin(Stdio::null());
        support::run_step(&format!("tmux {args:?}"), Duration::from_secs(15), command)
    }

    #[track_caller]
    fn run(&self, args: &[&str]) -> String {
        let out = self.output(args);
        assert!(out.status.success(), "tmux {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }
}

impl Drop for TmuxServer {
    fn drop(&mut self) {
        let _ = self.output(&["kill-server"]);
    }
}

#[test]
fn every_slash_command_once() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/help");
        grid.see("Tab complete");
        grid.session.send(b"\x1b");
        for (command, answer) in [
            ("/why", "Usage: /why"),
            ("/swarm", "Usage: /swarm"),
            ("/status", "/status"),
            ("/stop", "/stop"),
            ("/doctor", "/doctor"),
            ("/connect", "/connect"),
        ] {
            type_line(&mut grid, command);
            grid.see(answer);
            assert!(
                !shown(&grid).contains("Unknown command"),
                "{}",
                shown(&grid)
            );
        }
        quits(grid, b"/quit\r");
        let mut grid = scene.prompt(size);
        grid.see(PROMPT);
        quits(grid, b"/exit\r");
    }
}

#[test]
#[ignore = "RT-TUI-JSON-ERROR"]
fn slash_command_errors_read_as_sentences() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/status");
        grid.see("coordination unavailable");
        let text = quits(grid, b"/quit\r");
        assert!(!text.contains("{\"level\""), "{text}");
    }
}

#[test]
fn unknown_slash_command() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/bogus");
        grid.see("Unknown command /bogus");
        quits(grid, b"/quit\r");
    }
}

#[test]
fn slash_commands_with_arguments() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/why nobody");
        grid.see("No agent named nobody");
        type_line(&mut grid, "/stop codex");
        grid.see("Usage: /stop");
        type_line(&mut grid, "/swarm add dark mode");
        grid.see("Could not start a swarm");
        quits(grid, b"/quit\r");
    }
}

#[test]
#[ignore = "RT-QUIT-ARGS"]
fn quit_and_exit_with_arguments_leave() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let grid = scene.prompt(size);
        quits(grid, b"/quit now\r");
        let grid = scene.prompt(size);
        quits(grid, b"/exit please\r");
    }
}

#[test]
#[ignore = "RT-PASTE-DROPPED"]
fn pasted_multi_line_goal_reaches_the_input() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        grid.session.send(b"/swarm ");
        grid.session
            .send(b"\x1b[200~fix the login\nkeep the tests\nship it\x1b[201~");
        grid.see("fix the login");
        leave(grid);
    }
}

#[test]
fn ctrl_c_twice_exits_mid_command() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        grid.session.send(b"/swarm half typed goal");
        grid.see("half typed goal");
        grid.session.send(b"\x03");
        grid.see("Ctrl-C again");
        quits(grid, b"\x03");
    }
}

#[test]
fn ctrl_d_exits_only_on_an_empty_line() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        grid.session.send(b"/status\x04");
        grid.see("/status");
        assert!(!grid.session.exited(), "{}", shown(&grid));
        grid.session.send(b"\x1b");
        grid.see(PROMPT);
        quits(grid, b"\x04");
    }
}

#[test]
fn esc_clears_a_half_typed_command() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        grid.session.send(b"/doc");
        grid.see("> /doc");
        grid.session.send(b"\x1b");
        closed(&mut grid, "> /doc");
        quits(grid, b"/exit\r");
    }
}

#[test]
fn quit_while_a_command_runs() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/doctor");
        quits(grid, b"/quit\r");
    }
}

#[test]
fn quit_and_exit_typed_in_the_dialog_leave_without_connecting() {
    for line in ["/quit\r", "/exit\r"] {
        for size in SIZES {
            let scene = Scene::new(&["claude"], Repo::Commit);
            let grid = scene.dialog(size);
            quits(grid, line.as_bytes());
            assert!(!scene.connected());
        }
    }
}

#[test]
fn resize_during_the_dialog() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    for (rows, cols) in SIZES {
        let mut grid = scene.dialog((rows, cols));
        for (r, c) in [(15, 60), (40, 120), (rows, cols)] {
            resize(&mut grid, r, c);
            let edge = format!("╰{}╯", "─".repeat(usize::from(c) - 2));
            let drawn = watch(&mut grid, Duration::from_secs(15), |s| {
                s.contains(DIALOG) && s.lines().any(|l| l == edge) && s.contains("Esc to go back")
            });
            assert!(drawn, "dialog not redrawn at {r}x{c}\n{}", shown(&grid));
        }
        grid.session.send(b"\x1b");
        closed(&mut grid, DIALOG);
        leave(grid);
    }
    assert!(!scene.connected());
}

#[test]
fn unicode_emoji_and_rtl_input() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        type_line(&mut grid, "/swarm 修复登录 🐛 שלום مرحبا");
        grid.see("Could not start a swarm");
        let text: String = shown(&grid).split_whitespace().collect();
        for word in ["修复登录", "🐛", "שלום", "مرحبا"] {
            assert!(text.contains(word), "{word} lost\n{}", shown(&grid));
        }
        quits(grid, b"/quit\r");
    }
}

#[test]
fn no_color_draws_without_colors() {
    let scene = Scene::new(&[], Repo::Commit).with("NO_COLOR", "1");
    for size in SIZES {
        let grid = scene.prompt(size);
        let screen = grid.parser.screen();
        let (rows, cols) = screen.size();
        for row in 0..rows {
            for col in 0..cols {
                let cell = screen.cell(row, col).unwrap();
                assert!(
                    cell.fgcolor() == vt100::Color::Default
                        && cell.bgcolor() == vt100::Color::Default,
                    "colored cell at {row},{col}\n{}",
                    shown(&grid)
                );
            }
        }
        quits(grid, b"/quit\r");
    }
}

#[test]
fn term_dumb() {
    let scene = Scene::new(&[], Repo::Commit).with("TERM", "dumb");
    for size in SIZES {
        let text = quits(scene.tui(size), b"");
        assert!(text.contains("Exit codes:"), "{text}");
    }
}

#[test]
fn stdout_piped_to_a_file() {
    let scene = Scene::new(&HOSTS, Repo::Commit);
    let output = cli(&scene, &[]);
    let written = String::from_utf8(output.stdout.clone()).unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        written.contains("Exit codes:") && !written.contains('\x1b'),
        "{written}"
    );
}

#[test]
fn home_exits_quietly_with_a_closed_stdout_pipe() {
    let scene = Scene::new(&[], Repo::Empty);
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = scene
        .command(&[])
        .stdin(Stdio::null())
        .stdout(writer)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {stderr}", output.status);
    assert!(stderr.is_empty(), "{stderr}");
}

fn tui_with_coordinator(
    scene: &Scene,
    size: (u16, u16),
    between: impl FnOnce(&mut Grid, &mut support::Owned),
) {
    let mut daemon = support::coordinator(&scene.state);
    let mut grid = scene.prompt(size);
    between(&mut grid, &mut daemon);
    type_line(&mut grid, "/help");
    grid.see("Tab complete");
    leave(grid);
}

#[test]
fn coordinator_down_at_start() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        let mut grid = scene.prompt(size);
        grid.see("background service stopped");
        quits(grid, b"/quit\r");
    }
}

#[test]
fn mcp_answers_inflight_check_when_coordinator_dies() {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};

    let scene = Scene::new(&[], Repo::Commit);
    support::git(&scene.repo, &["branch", "-M", "main"]);
    support::git(&scene.repo, &["remote", "add", "origin", "."]);
    support::git(&scene.repo, &["checkout", "-qb", "feat"]);
    fs::write(scene.repo.join("feature"), "feature").unwrap();
    support::git(&scene.repo, &["add", "feature"]);
    support::git_fixed_date(&scene.repo, &["commit", "-qm", "feature"]);
    support::git(&scene.repo, &["checkout", "-q", "main"]);
    let mut daemon = support::coordinator(&scene.state);
    assert!(
        cli(
            &scene,
            &[
                "workspace",
                "add",
                "ws1",
                scene.repo.to_str().unwrap(),
                "--request-id",
                "ws"
            ]
        )
        .status
        .success()
    );
    let mut mcp = support::Owned::spawn(
        scene
            .command(&["mcp"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let mut input = mcp.child().stdin.take().unwrap();
    let mut output = BufReader::new(mcp.child().stdout.take().unwrap());
    let reply = |output: &mut BufReader<std::process::ChildStdout>| {
        assert!(
            terminal::readable(output.get_ref(), Duration::from_secs(10)),
            "MCP did not answer in 10 s"
        );
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
    }})).unwrap();
    assert_eq!(reply(&mut output)["id"], 0);
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    let started = scene.root.join("started");
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"langspan_integrate_check","arguments":{"request_id":"inflight","workspace_id":"ws1",
        "onto":"main","name":"test","branches":["feat"],"command":["/bin/sh","-c","touch \"$1\" && exec /bin/sleep 90","sh",started],"timeout_s":120}
    }})).unwrap();
    support::wait_until(
        "integration command started",
        Duration::from_secs(30),
        || {
            if terminal::readable(output.get_ref(), Duration::ZERO) {
                panic!(
                    "check returned before coordinator death: {}",
                    reply(&mut output)
                );
            }
            started.exists()
        },
    );
    daemon.stop();
    let answer = reply(&mut output);
    assert_eq!(answer["id"], 1, "{answer}");
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    assert!(
        answer.to_string().contains("coordination unavailable"),
        "{answer}"
    );
    writeln!(input, "{}", json!({"jsonrpc":"2.0","id":2,"method":"ping"})).unwrap();
    assert_eq!(
        reply(&mut output),
        json!({"jsonrpc":"2.0","id":2,"result":{}})
    );
    drop(input);
    support::wait_until("MCP exit after EOF", Duration::from_secs(30), || {
        mcp.child().try_wait().unwrap().is_some()
    });
    assert!(mcp.child().wait().unwrap().success());
}

#[test]
fn coordinator_killed_mid_session() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        tui_with_coordinator(&scene, size, |grid, daemon| {
            daemon.stop();
            type_line(grid, "/status");
            grid.see("/status");
        });
    }
}

#[test]
fn coordinator_restarted_mid_session() {
    let scene = Scene::new(&[], Repo::Commit);
    for size in SIZES {
        tui_with_coordinator(&scene, size, |grid, daemon| {
            daemon.stop();
            *daemon = support::coordinator(&scene.state);
            type_line(grid, "/status");
            grid.see("/status");
        });
    }
}

#[test]
fn two_tuis_on_one_workspace() {
    let scene = Scene::new(&[], Repo::Commit);
    let _daemon = support::coordinator(&scene.state);
    for size in SIZES {
        let first = scene.prompt(size);
        let mut second = scene.prompt(size);
        type_line(&mut second, "/status");
        second.see("/status");
        quits(second, b"/quit\r");
        quits(first, b"/quit\r");
    }
}

fn cli(scene: &Scene, args: &[&str]) -> std::process::Output {
    let mut command = scene.command(args);
    command.stdin(Stdio::null());
    support::run_step(&args.join(" "), Duration::from_secs(15), command)
}

fn command_paths(scene: &Scene) -> Vec<Vec<String>> {
    let help = cli(scene, &["--help"]);
    assert!(help.status.success(), "{help:?}");
    let mut paths: Vec<Vec<String>> = Vec::new();
    for line in String::from_utf8(help.stdout).unwrap().lines() {
        let Some(rest) = line.strip_prefix("  ") else {
            continue;
        };
        let mut words = rest.split_whitespace();
        let Some(first) = words
            .next()
            .filter(|w| w.starts_with(|c: char| c.is_ascii_lowercase()))
        else {
            continue;
        };
        let mut path = vec![first.to_owned()];
        if let Some(second) = words
            .next()
            .filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        {
            path.push(second.to_owned());
        }
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    assert!(paths.len() > 20, "{paths:?}");
    paths
}

#[test]
fn cli_every_subcommand_help_exits_0() {
    let scene = Scene::new(&[], Repo::Commit);
    for path in command_paths(&scene) {
        if path[0] == "hook" {
            continue;
        }
        let mut args: Vec<&str> = path.iter().map(String::as_str).collect();
        args.push("--help");
        let output = cli(&scene, &args);
        assert!(
            output.status.success() && !output.stdout.is_empty(),
            "{args:?}: {output:?}"
        );
    }
}

#[test]
#[ignore = "RT-HOOK-HELP-JSON"]
fn cli_hook_help_exits_0() {
    let scene = Scene::new(&[], Repo::Commit);
    for args in [&["hook", "--help"][..], &["hook", "claude-code", "--help"]] {
        let output = cli(&scene, args);
        assert!(
            output.status.success() && !output.stdout.is_empty(),
            "{args:?}: {output:?}"
        );
    }
}

#[test]
fn cli_bad_flag_exits_non_zero_with_a_message() {
    let scene = Scene::new(&[], Repo::Commit);
    for (args, message) in [
        (&["--bogus"][..], "unknown option --bogus"),
        (&["doctor", "--bogus"], "unknown option --bogus"),
        (&["swarm", "start"], "swarm start requires --lead HOST"),
    ] {
        let output = cli(&scene, args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(message),
            "{args:?}: {output:?}"
        );
    }
}

#[test]
fn cli_json_piped_parses() {
    let scene = Scene::new(&[], Repo::Commit);
    let down = cli(&scene, &["statusline", "--json"]);
    let _daemon = support::coordinator(&scene.state);
    let up = cli(&scene, &["status", "--json"]);
    for output in [down, up] {
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout)
            .unwrap_or_else(|e| panic!("{e}: {output:?}"));
    }
}
