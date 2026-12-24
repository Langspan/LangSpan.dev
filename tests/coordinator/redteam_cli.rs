#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
use support::terminal;

use crate::support;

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
        include_str!("../../docs/assets/recordings/launchctl.sh"),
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
            include_str!("../../docs/assets/recordings/launchctl.sh"),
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
            .env("LANGSPAN_TEST_TOOL_DIRS", "")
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

#[test]
fn bare_langspan_is_help_in_a_pipe_and_on_a_dumb_terminal() {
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
    assert!(
        shown.contains("Usage: langspan [--state-dir DIR]"),
        "{shown}"
    );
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
fn a_check_in_flight_ends_when_the_coordinator_dies() {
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
    let started = scene.root.join("started");
    let script = "touch \"$1\" && exec /bin/sleep 90";
    let mut check = support::Owned::spawn(
        scene
            .command(&[
                "integrate",
                "check",
                "ws1",
                "--onto",
                "main",
                "--name",
                "test",
            ])
            .args(["feat", "--", "/bin/sh", "-c", script, "sh"])
            .arg(&started)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
    );
    support::wait_until("the check to start", Duration::from_secs(30), || {
        started.exists()
    });
    daemon.stop();
    support::wait_until("the check to end", Duration::from_secs(10), || {
        check.child().try_wait().unwrap().is_some()
    });
    assert!(!check.child().wait().unwrap().success());
    let mut said = String::new();
    let mut stderr = check.child().stderr.take().unwrap();
    std::io::Read::read_to_string(&mut stderr, &mut said).unwrap();
    assert!(said.contains("coordination unavailable"), "{said}");
}

fn cli(scene: &Scene, args: &[&str]) -> std::process::Output {
    let mut command = scene.command(args);
    command.stdin(Stdio::null());
    support::run_step(&args.join(" "), Duration::from_secs(15), command)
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
