#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use support::terminal;

mod support;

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
            .env("TERM", "xterm-256color")
            .env("PATH", support::launch_path(&bin));
        let mut bare = support::terminal::Session::lead_as("session", &command, true, rows, cols);
        assert!(!bare.pump(Duration::from_secs(15)), "it waited for input");
        let found = bare.flat();
        assert!(bare.child.child().wait().unwrap().success(), "{found}");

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

const HOSTS: [&str; 4] = ["claude", "codex", "grok", "agy"];
const GOAL: &str = "ship the feature";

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
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color");
        for (key, value) in &self.env {
            command.env(key, value);
        }
        command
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

fn swarm_scene() -> (Scene, support::Owned) {
    let scene = Scene::new(&["claude"], Repo::Commit);
    let daemon = support::coordinator(&scene.state);
    let setup = cli(&scene, &["install", "--hosts", "claude-code", "--apply"]);
    assert!(setup.status.success(), "{setup:?}");
    assert!(scene.connected(), "{setup:?}");
    (scene, daemon)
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
    let output = cli(&scene, &["swarm", "start", "--lead", "claude-code"]);
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(error.contains("tmux is required"), "{error}");
}

#[test]
fn swarm_start_gives_the_goal_to_the_lead_in_the_open_tmux() {
    swarm_in_tmux(Some(GOAL));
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
    let server = TmuxServer::start(&scene, &program);
    let found = server.run(&["display-message", "-p", "-t", "outer:", PANE]);
    let (socket, pane) = found.split_once('|').unwrap();
    scene.env = vec![("TMUX", socket.to_owned()), ("TMUX_PANE", pane.to_owned())];
    let mut args = vec![
        "swarm",
        "start",
        "--lead",
        "claude-code",
        "--with",
        "claude-code",
    ];
    args.extend(goal.into_iter().flat_map(|goal| ["--goal", goal]));
    let output = cli(&scene, &args);
    let calls = fs::read_to_string(scene.home.join("tmux.log")).unwrap_or_default();
    let windows = server.run(&["list-windows", "-t", "outer:", "-F", "#{window_name}"]);
    assert!(
        output.status.success() && windows.lines().any(|name| name == "LangSpan"),
        "{output:?}\n{windows}\ntmux calls:\n{calls}"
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

const PANE: &str = "#{socket_path},#{pid},#{session_id}|#{pane_id}";

struct TmuxServer {
    program: PathBuf,
    env: Vec<(&'static str, std::ffi::OsString)>,
}

impl TmuxServer {
    fn start(scene: &Scene, program: &Path) -> Self {
        let dir = scene.root.join("t");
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
        server.run(&["new-session", "-d", "-s", "outer", "-x", "120", "-y", "40"]);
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
fn bare_langspan_is_help_in_a_pipe_and_plain_text_on_a_dumb_terminal() {
    let scene = Scene::new(&HOSTS, Repo::Commit);
    let (piped, help) = (cli(&scene, &[]), cli(&scene, &["--help"]));
    assert!(piped.status.success(), "{piped:?}");
    assert!(
        !help.stdout.is_empty() && piped.stdout == help.stdout,
        "{piped:?}"
    );
    let scene = scene.with("TERM", "dumb");
    let mut tty = terminal::Session::lead_as("session", &scene.command(&[]), true, 24, 80);
    assert!(!tty.pump(Duration::from_secs(15)), "it waited for input");
    assert!(tty.child.child().wait().unwrap().success());
    let shown = String::from_utf8_lossy(&tty.out).into_owned();
    assert!(shown.contains("LangSpan is not set up yet."), "{shown}");
    assert!(shown.contains("run: langspan setup"), "{shown}");
    assert!(!shown.contains('\x1b'), "{shown}");
    assert!(!scene.connected());
}

#[test]
fn setup_with_a_read_only_home_fails_and_names_the_directory() {
    let scene = Scene::new(&["claude"], Repo::Commit);
    fs::set_permissions(&scene.home, fs::Permissions::from_mode(0o500)).unwrap();
    let output = cli(&scene, &["setup", "--hosts", "claude-code", "--yes"]);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{output:?}");
    assert!(said.contains(scene.home.to_str().unwrap()), "{output:?}");
    assert!(!scene.connected());
}

#[test]
fn a_followed_swarm_view_says_when_the_coordinator_goes_away() {
    let scene = Scene::new(&[], Repo::Commit);
    let daemon = support::coordinator(&scene.state);
    let command = scene.command(&["swarm", "view", "--follow"]);
    let mut view = terminal::Session::lead_as("session", &command, true, 24, 80);
    support::wait_until("the followed view", Duration::from_secs(10), || {
        view.pump(Duration::from_millis(50));
        view.flat().contains("No swarm is running here.")
    });
    assert!(!view.flat().contains("Not up to date"), "{}", view.flat());
    drop(daemon);
    support::wait_until("the lost coordinator", Duration::from_secs(20), || {
        view.pump(Duration::from_millis(50));
        view.flat().contains("Not up to date")
    });
    assert!(!view.exited());
}

#[test]
fn a_followed_swarm_view_ends_when_its_terminal_closes() {
    let scene = Scene::new(&[], Repo::Commit);
    let down = cli(&scene, &["swarm", "view", "--follow"]);
    assert!(!down.status.success(), "{down:?}");
    let _daemon = support::coordinator(&scene.state);
    let command = scene.command(&["swarm", "view", "--follow"]);
    let mut view = terminal::Session::lead_as("session", &command, true, 24, 80);
    support::wait_until("the followed view", Duration::from_secs(10), || {
        view.pump(Duration::from_millis(50));
        view.flat().contains("No swarm is running here.")
    });
    let terminal::Session {
        master, mut child, ..
    } = view;
    drop(master);
    support::wait_until("the view to end", Duration::from_secs(10), || {
        child.child().try_wait().unwrap().is_some()
    });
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
