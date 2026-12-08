#![cfg(target_os = "macos")]
//! The local commands open no network connection (roadmap I5, ADR 0025: no
//! self-update, no call the docs do not name). The operating system is what
//! is verified, so this runs a real coordinator and the real binary under
//! `sandbox-exec` with every IP connection, bind and listener, loopback
//! included, denied; Unix sockets and files stay allowed. A command that
//! tried a connection would fail or hang. A control first proves the
//! sandbox blocks a loopback connection a plain process can make.
//!
//! Not run here: `dashboard`, `websocket` and `remote`, which exist to serve
//! on loopback or reach a Git remote, and `land`, `ship` and `catch-up`,
//! which push or fetch.

mod support;

use std::{
    fs,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

const PROFILE: &str = "(version 1)(allow default)(deny network* (remote ip) (local ip))";

fn sandboxed(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.args(["-p", PROFILE]).arg(program);
    command
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn langspan(home: &Path, state: &Path, args: &[&str]) -> Output {
    let mut command = sandboxed(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, home);
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(state)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_sandbox_blocks_a_loopback_connection_a_plain_process_makes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    assert!(
        TcpStream::connect_timeout(&listener.local_addr().unwrap(), Duration::from_secs(5)).is_ok()
    );
    let blocked = sandboxed("/usr/bin/nc")
        .args(["-z", "-w", "3", "127.0.0.1", &port])
        .status()
        .unwrap();
    assert!(
        !blocked.success(),
        "the sandbox let a loopback connection through"
    );
}

#[test]
fn local_commands_work_with_networking_blocked() {
    let base = Dir(fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ls-nonet-{}", std::process::id())));
    let _ = fs::remove_dir_all(&base.0);
    let home = base.0.join("home");
    let state = base.0.join("state");
    let repo = base.0.join("repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&repo).unwrap();
    support::git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    fs::write(repo.join("a.txt"), "one\n").unwrap();

    let mut daemon_command = sandboxed(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut daemon_command, &home);
    daemon_command
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["daemon", "--state-dir"])
        .arg(support::socket_fits(&state))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _daemon = support::Owned::spawn(&mut daemon_command);
    support::daemon_ready(&state);

    let root = repo.to_str().unwrap();
    let calls: Vec<Vec<&str>> = vec![
        vec!["--help"],
        vec!["--version"],
        vec!["status"],
        vec!["status", "--all"],
        vec!["events", "--limit", "5"],
        vec!["events", "verify"],
        vec!["replay"],
        vec!["hosts", "--home", home.to_str().unwrap()],
        vec!["guidance"],
        vec!["workspace", "add", "w", root],
        vec!["workspace", "list"],
        vec!["session", "start", "s", "w"],
        vec!["intent", "set", "s", "a.txt"],
        vec!["admit", "s", "a.txt"],
        vec!["check-write", "s", "a.txt"],
        vec!["brief", "s"],
        vec!["recap", "w"],
        vec!["today", "w"],
        vec!["trail", "w"],
        vec!["policy", "w"],
        vec!["remember", "w", "a note", "a.txt"],
        vec!["recall", "w", "note"],
        vec!["message", "w", "hello"],
        vec!["graph", "map", "w"],
        vec!["check", "status", "w"],
        vec!["intent", "end", "s"],
        vec!["doctor", "--root", root, "--home", home.to_str().unwrap()],
        vec!["setup", "--home", home.to_str().unwrap()],
    ];
    for args in calls {
        let output = langspan(&home, &state, &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        // `doctor` exits 1 for findings and `check-write` or `admit` may
        // refuse by design; only a network failure or a crash is wrong here.
        assert!(
            !stderr.contains("Operation not permitted")
                && !stderr.to_lowercase().contains("network")
                && output.status.code().is_some_and(|code| code < 2),
            "`langspan {}` under a sandbox without networking: {:?}\n{stderr}",
            args.join(" "),
            output.status
        );
    }
}
