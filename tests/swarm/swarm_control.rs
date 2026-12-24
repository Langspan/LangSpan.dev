#![cfg(unix)]
//! The swarm's control pane in real tmux (ADR 0063 item 10, slice 2 P8):
//! `langspan swarm view --follow` runs in the control pane of a swarm started
//! with a real coordinator and a fake `claude`. A member waiting on a
//! permission prompt is named in the window's title and name, and
//! `langspan swarm attach` moves focus to its pane.
//!
//! tmux runs with `TMUX_TMPDIR` in the test's own directory and `TMUX`
//! unset; dropping the fixture kills the private server.

use crate::support;

use langspan::{
    protocol::Request,
    swarm::{self, Env, StartRequest},
    tmux::{TmuxEnv, parse_version, private_socket_name},
};
use langspan_core::{Command, Outcome, SwarmMemberState, WaitKind};
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    time::Duration,
};

/// tmux 3.2 or later; skipped without it unless `LANGSPAN_REQUIRE_TOOLS=1`.
fn require_tmux() -> bool {
    let found = Process::new("tmux")
        .arg("-V")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| parse_version(&String::from_utf8_lossy(&out.stdout)).ok())
        .is_some_and(|v| v.is_supported());
    if !found {
        assert!(
            std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_none_or(|v| v != "1"),
            "LANGSPAN_REQUIRE_TOOLS=1 needs tmux 3.2 or later"
        );
        eprintln!("skipped: tmux 3.2 or later is not available");
    }
    found
}

const FAKE_HOST_HOOK_BUDGET_MS: u64 = 15_000;

struct Fixture {
    base: PathBuf,
    daemon: Option<support::Owned>,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("lsc");
        for dir in ["home", "bin", "tools", "t"] {
            fs::create_dir(base.join(dir)).unwrap();
        }
        let tmux =
            langspan::tmux::resolve_program("tmux", std::env::var_os("PATH").as_deref()).unwrap();
        std::os::unix::fs::symlink(tmux, base.join("bin/tmux")).unwrap();
        let mut fixture = Self { base, daemon: None };
        let root = fixture.root();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("README.md"), "demo\n").unwrap();
        support::git_fixed_date(&root, &["init", "--quiet", "-b", "main"]);
        support::git_fixed_date(&root, &["add", "."]);
        support::git_fixed_date(&root, &["commit", "--quiet", "-m", "init"]);
        let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut daemon, &fixture.home())
            .env("PATH", fixture.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(fixture.state()))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut daemon = support::Owned::spawn(&mut daemon);
        support::daemon_started(&fixture.state(), &mut daemon);
        fixture.daemon = Some(daemon);
        fixture
    }
    fn root(&self) -> PathBuf {
        self.base.join("work")
    }
    fn state(&self) -> PathBuf {
        self.base.join("state")
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn path(&self) -> OsString {
        support::launch_path(&self.base.join("bin"))
    }
    fn env(&self) -> Env {
        Env {
            tmux: TmuxEnv {
                tmux: None,
                tmux_pane: None,
                tmux_tmpdir: Some(self.base.join("t")),
                home: Some(self.home()),
                path: Some(self.path()),
                #[cfg(debug_assertions)]
                call_timeout: None,
            },
            swarm: None,
            home: Some(self.home()),
            look: false,
            signed_in: Vec::new(),
            version_answers: Env::current().version_answers,
        }
    }

    /// Claude Code's user-level hooks for this state directory, and a fake
    /// `claude` that sends the recorded SessionStart through them, then the
    /// recorded PermissionRequest through the swarm's settings file on a
    /// `permission` line.
    fn install(&self) {
        fs::write(self.home().join(".claude.json"), "{}").unwrap();
        let mut install = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let output = support::in_home(&mut install, &self.home())
            .env("PATH", self.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(["install", "--hosts", "claude-code", "--apply", "--home"])
            .arg(self.home())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let settings: Value =
            serde_json::from_slice(&fs::read(self.home().join(".claude/settings.json")).unwrap())
                .unwrap();
        let start = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        fs::write(self.base.join("session-start.cmd"), start).unwrap();
        for (name, recorded) in [
            ("session-start", "session-start"),
            ("permission", "permission-request-bash"),
        ] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fixtures/claude-code-2.1.336-swarm")
                .join(format!("{recorded}.json"));
            let mut body: Value = serde_json::from_str(
                &fs::read_to_string(path)
                    .unwrap()
                    .replace("/work/demo", self.root().to_str().unwrap()),
            )
            .unwrap();
            body["session_id"] = "@SESSION@".into();
            fs::write(self.base.join(format!("{name}.json")), body.to_string()).unwrap();
        }
        let base = self.base.to_str().unwrap();
        let script = format!(
            r#"#!/bin/sh
[ "$1" = --version ] && {{ echo '2.1.337 (Claude Code)'; exit; }}
[ "$1" = auth ] && exit
session=""
settings=""
while [ $# -gt 0 ]; do
  case "$1" in
    --session-id) session="$2"; shift ;;
    --settings) settings="$2"; shift ;;
  esac
  shift
done
send() {{
  sed "s/@SESSION@/$session/" "{base}/$1.json" | LANGSPAN_TEST_HOST_PID= LANGSPAN_AUTOSTART=off LANGSPAN_TEST_HOOK_BUDGET_MS={FAKE_HOST_HOOK_BUDGET_MS} sh -c "$2" >> "{base}/hooks.log" 2>&1
}}
send session-start "$(cat "{base}/session-start.cmd")"
while read -r line; do
  case "$line" in
    permission) send permission "$(cat "{base}/permission.cmd")" ;;
  esac
done
"#
        );
        let path = self.base.join("bin/claude");
        support::write_executable(&path, script);
    }

    fn tmux(&self, args: &[&str]) -> String {
        let out = Process::new("tmux")
            .env("PATH", self.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-L", &private_socket_name(&self.state())])
            .args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", self.base.join("t"))
            .env("HOME", self.home())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "tmux {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }

    fn swarm(&self) -> Option<langspan_core::Swarm> {
        let request = Request::new("dashboard", Command::Dashboard);
        match langspan::ipc::client::call(&self.state(), &request)
            .unwrap()
            .outcome
        {
            Outcome::Dashboard { dashboard } => {
                dashboard.swarms.into_iter().next().map(|v| v.swarm)
            }
            other => panic!("{other:?}"),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = Process::new("tmux")
            .env("PATH", self.path())
            .args(["-L", &private_socket_name(&self.state()), "kill-server"])
            .env("TMUX_TMPDIR", self.base.join("t"))
            .env_remove("TMUX")
            .output();
        if let Some(mut daemon) = self.daemon.take() {
            daemon.stop();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn fixtures_in_one_process_have_independent_directories() {
    if !require_tmux() {
        return;
    }
    let first = Fixture::new();
    let second = Fixture::new();
    assert_ne!(first.base, second.base);
    drop(first);
    assert!(second.root().is_dir());
}

#[test]
fn the_control_pane_names_who_waits_and_attach_moves_focus_to_its_pane() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install();
    let workspace = langspan::hook::user_workspace_id(&fixture.root());
    let launched = swarm::start_with(
        &StartRequest {
            state_dir: &fixture.state(),
            workspace_id: &workspace,
            root: &fixture.root(),
            exe: Path::new(env!("CARGO_BIN_EXE_langspan")),
            lead: "claude-code",
            with: &["claude-code".into()],
            size: (160, 48),
        },
        &fixture.env(),
    )
    .unwrap();
    support::wait_until("both members join", Duration::from_secs(10), || {
        fixture.swarm().is_some_and(|s| {
            s.members
                .iter()
                .all(|m| m.state == SwarmMemberState::Joined)
        })
    });
    let settings: Value = serde_json::from_slice(&fs::read(&launched.settings).unwrap()).unwrap();
    fs::write(
        fixture.base.join("permission.cmd"),
        settings["hooks"]["PermissionRequest"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let window = &launched.window_id;
    let active = || fixture.tmux(&["display-message", "-p", "-t", window, "#{pane_id}"]);
    let title = || fixture.tmux(&["display-message", "-p", "-t", window, "#{@langspan_title}"]);
    let name = || fixture.tmux(&["display-message", "-p", "-t", window, "#{window_name}"]);

    let worker = &launched.members[1];
    fixture.tmux(&["send-keys", "-t", &worker.pane_id, "permission", "Enter"]);
    support::wait_until("the worker waits", Duration::from_secs(10), || {
        fixture.swarm().is_some_and(|s| {
            s.members[1]
                .waiting
                .is_some_and(|w| w.kind == WaitKind::Permission)
        })
    });
    support::wait_for(
        "the title and window name to identify the waiting worker",
        Duration::from_secs(10),
        || {
            let title = title();
            let name = name();
            if title.contains("⚑ claude-2 waiting: permission prompt")
                && name == "LangSpan ⚑ claude-2"
            {
                Ok(())
            } else {
                Err(format!("title {title:?}, window name {name:?}"))
            }
        },
    );

    fixture.tmux(&["select-pane", "-t", &launched.control_pane]);
    assert_eq!(active(), launched.control_pane);
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut cli, &fixture.home())
        .env("PATH", fixture.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TERM", "xterm-256color")
        .env("TMUX_TMPDIR", fixture.base.join("t"))
        .env_remove("TMUX_PANE")
        .env_remove("TMUX")
        .current_dir(fixture.root())
        .arg("--state-dir")
        .arg(fixture.state())
        .args(["swarm", "attach"]);
    let client = support::terminal::Session::lead(&cli, 48, 160);
    support::wait_until(
        "swarm attach focuses the waiting pane",
        Duration::from_secs(10),
        || active() == worker.pane_id,
    );
    drop(client);
    let screen = fixture.tmux(&["capture-pane", "-p", "-t", &launched.control_pane]);
    assert!(
        screen.contains("claude-1") && screen.contains("⚑ claude-2 is waiting on you"),
        "{screen}"
    );
}

#[test]
fn member_and_outside_session_cannot_stop_or_end_the_owners_run() {
    if !require_tmux() {
        return;
    }
    for outside in [false, true] {
        let f = Fixture::new();
        f.install();
        let workspace = langspan::hook::user_workspace_id(&f.root());
        let run = swarm::start_with(
            &StartRequest {
                state_dir: &f.state(),
                workspace_id: &workspace,
                root: &f.root(),
                exe: Path::new(env!("CARGO_BIN_EXE_langspan")),
                lead: "claude-code",
                with: &["claude-code".into()],
                size: (160, 48),
            },
            &f.env(),
        )
        .unwrap();
        support::wait_until("members join", Duration::from_secs(10), || {
            f.swarm().is_some_and(|s| {
                s.members
                    .iter()
                    .all(|m| m.state == SwarmMemberState::Joined)
            })
        });
        let call = |id, cmd| {
            let outcome = langspan::ipc::client::call(&f.state(), &Request::new(id, cmd))
                .unwrap()
                .outcome;
            assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
        };
        let session = if outside {
            let id = "claude-code.outside";
            call(
                "outside",
                Command::SessionRegister {
                    session_id: id.into(),
                    workspace_id: workspace.clone(),
                    parent: None,
                    headless: false,
                },
            );
            id
        } else {
            &run.members[1].session_id
        };
        call(
            "caller",
            Command::ObserveSessionLiveness {
                session_id: session.into(),
                process: langspan::process::identify(std::process::id()).unwrap(),
                status: langspan_core::LivenessStatus::Alive,
            },
        );
        let cannot = |verb: &str| format!("Session {session} cannot {verb} it");
        for (says, words) in [
            (cannot("stop"), vec!["stop", &run.swarm_id, "--yes"]),
            (cannot("end"), vec!["end", &run.swarm_id, "--yes"]),
            (cannot("attach to"), vec!["attach", &run.swarm_id]),
            (cannot("attach to"), vec!["attach", "--member", "claude-1"]),
            (
                format!("cannot write as the owner. Add `--from` with your session ID: {session},"),
                vec!["message", "hello"],
            ),
        ] {
            let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
            let result = support::in_home(&mut cli, &f.home())
                .env("PATH", f.path())
                .env("LANGSPAN_AUTOSTART", "off")
                .current_dir(f.root())
                .env_remove("LANGSPAN_SWARM_MEMBER")
                .arg("--state-dir")
                .arg(f.state())
                .arg("swarm")
                .args(words)
                .output()
                .unwrap();
            assert!(!result.status.success());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(&says),
                "{result:?}"
            );
            assert!(f.swarm().unwrap().ended.is_none(), "{says}");
        }
        assert_eq!(f.swarm().unwrap().swarm_id, run.swarm_id);
        for member in &run.members {
            assert_eq!(
                f.tmux(&[
                    "display-message",
                    "-p",
                    "-t",
                    &member.pane_id,
                    "#{pane_pid} #{pane_dead}"
                ]),
                format!("{} 0", member.pid)
            );
        }
    }
}

#[test]
fn fake_host_hooks_never_autostart_a_daemon_after_fixture_stops_its_own() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::new();
    f.install();
    drop(f.daemon.take());
    let output = Process::new(f.base.join("bin/claude"))
        .current_dir(f.root())
        .env("HOME", f.home())
        .env("PATH", f.path())
        .env("LANGSPAN_STATE_DIR", f.state())
        .env_remove("LANGSPAN_AUTOSTART")
        .args(["--session-id", "11111111-1111-1111-1111-111111111111"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        !langspan::ipc::autostart::running(&f.state()).unwrap(),
        "fake claude hook autostarted an unowned daemon for {}",
        f.state().display()
    );
    assert!(
        !f.state().join("daemon.log").exists(),
        "fake claude hook wrote daemon.log (autostart was not disabled)"
    );
}

#[test]
fn fake_host_hooks_run_with_a_test_budget() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install();
    let path = f.base.join("session-start.cmd");
    let command = fs::read_to_string(&path).unwrap();
    let overrun = command.replacen(" hook claude-code ", " hook claude-code --budget-ms 1 ", 1);
    assert_ne!(overrun, command);
    fs::write(&path, overrun).unwrap();
    let workspace = langspan::hook::user_workspace_id(&f.root());
    swarm::start_with(
        &StartRequest {
            state_dir: &f.state(),
            workspace_id: &workspace,
            root: &f.root(),
            exe: Path::new(env!("CARGO_BIN_EXE_langspan")),
            lead: "claude-code",
            with: &[],
            size: (160, 48),
        },
        &f.env(),
    )
    .unwrap();
    support::wait_until("the lead joins", Duration::from_secs(10), || {
        f.swarm().is_some_and(|s| {
            s.members
                .iter()
                .all(|m| m.state == SwarmMemberState::Joined)
        })
    });
}
