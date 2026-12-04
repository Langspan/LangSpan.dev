#![cfg(unix)]
//! Starting and stopping a swarm's panes (ADR 0063, slice 2 P6), with real
//! tmux, a real coordinator, a temporary repository and a fake `claude`.
//!
//! The fake `claude` records its argv and environment, then sends the
//! SessionStart recorded from Claude Code 2.1.336 through the installed
//! user-level hook command, as Claude Code would. On a `permission` line in
//! its pane it sends the recorded PermissionRequest through the command in
//! the swarm settings file it was given. These tests call
//! `langspan::swarm` directly: the `swarm start` subcommand is P7's.
//!
//! tmux runs with `TMUX_TMPDIR` in the test's own directory and `TMUX`
//! unset; a guard kills the private server.

mod support;

use langspan::{
    protocol::Request,
    swarm::{self, Env, Launched, StartRequest},
    tmux::{PaneSpec, Tmux, TmuxEnv, TmuxVersion, parse_version, private_socket_name},
};
use langspan_core::{
    Command, Outcome, Swarm, SwarmMemberState, SwarmReservation, SwarmStep, WaitKind,
};
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    os::unix::fs::PermissionsExt,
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
        .is_some_and(|v: TmuxVersion| v.is_supported());
    if !found {
        assert!(
            std::env::var_os("LANGSPAN_REQUIRE_TOOLS").is_none_or(|v| v != "1"),
            "LANGSPAN_REQUIRE_TOOLS=1 needs tmux 3.2 or later"
        );
        eprintln!("skipped: tmux 3.2 or later is not available");
    }
    found
}

struct Fixture {
    base: PathBuf,
    daemon: Option<support::Owned>,
}

impl Fixture {
    fn new() -> Self {
        // macOS limits a socket path to 104 bytes; tmux's lives under TMUX_TMPDIR.
        let tmp = if cfg!(target_os = "macos") {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = fs::canonicalize(tmp).unwrap().join(format!(
            "lsl-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        support::private_dir(&base);
        let fixture = Self { base, daemon: None };
        for dir in ["home", "bin", "tools", "t", "empty"] {
            fs::create_dir(fixture.base.join(dir)).unwrap();
        }
        // tmux alone: its directory can also hold a real `claude`.
        let tmux =
            langspan::tmux::resolve_program("tmux", std::env::var_os("PATH").as_deref()).unwrap();
        std::os::unix::fs::symlink(tmux, fixture.base.join("tools/tmux")).unwrap();
        let root = fixture.root();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("README.md"), "demo\n").unwrap();
        support::git_fixed_date(&root, &["init", "--quiet", "-b", "main"]);
        support::git_fixed_date(&root, &["add", "."]);
        support::git_fixed_date(&root, &["commit", "--quiet", "-m", "init"]);
        let mut fixture = fixture;
        let mut daemon = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut daemon, &fixture.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(fixture.state())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut daemon = support::Owned::spawn(&mut daemon);
        support::daemon_started(&fixture.state(), &mut daemon);
        fixture.daemon = Some(daemon);
        fixture.write_fake_claude();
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
    fn workspace(&self) -> String {
        langspan::hook::user_workspace_id(&self.root())
    }
    fn socket(&self) -> String {
        private_socket_name(&self.state())
    }
    fn path(&self) -> OsString {
        let mut dirs = vec![self.base.join("bin"), self.base.join("tools")];
        dirs.extend(std::env::split_paths(&support::path_without_agents()));
        std::env::join_paths(dirs).unwrap()
    }
    fn env(&self) -> Env {
        Env {
            tmux: TmuxEnv {
                tmux: None,
                tmux_pane: None,
                tmux_tmpdir: Some(self.base.join("t")),
                home: Some(self.home()),
                path: Some(self.path()),
            },
            swarm: None,
            home: Some(self.home()),
        }
    }

    /// Claude Code's user-level hooks for this state directory, in the fake home.
    fn install_hooks(&self) {
        // Claude Code has run once: install registers the MCP server there too.
        fs::write(self.home().join(".claude.json"), "{}").unwrap();
        let mut install = Process::new(env!("CARGO_BIN_EXE_langspan"));
        let output = support::in_home(&mut install, &self.home())
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(["install", "--hosts", "claude-code", "--apply", "--home"])
            .arg(self.home())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        // The command Claude Code would run at SessionStart.
        let settings: Value =
            serde_json::from_slice(&fs::read(self.home().join(".claude/settings.json")).unwrap())
                .unwrap();
        let command = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        fs::write(self.base.join("session-start.cmd"), command).unwrap();
    }

    /// The recorded event `name`, with this repository as its cwd and
    /// `@SESSION@` where its session ID was.
    fn event_template(&self, name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/claude-code-2.1.336-swarm")
            .join(format!("{name}.json"));
        let mut body: Value = serde_json::from_str(
            &fs::read_to_string(path)
                .unwrap()
                .replace("/work/demo", self.root().to_str().unwrap()),
        )
        .unwrap();
        body["session_id"] = "@SESSION@".into();
        body.to_string()
    }

    fn write_fake_claude(&self) {
        let base = self.base.to_str().unwrap();
        fs::write(
            self.base.join("session-start.json"),
            self.event_template("session-start"),
        )
        .unwrap();
        fs::write(
            self.base.join("permission.json"),
            self.event_template("permission-request-bash"),
        )
        .unwrap();
        let script = format!(
            r#"#!/bin/sh
log="{base}/claude-$$.log"
{{
  for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
  printf 'env=LANGSPAN_SWARM=%s\n' "$LANGSPAN_SWARM"
  printf 'env=LANGSPAN_STATE_DIR=%s\n' "$LANGSPAN_STATE_DIR"
}} > "$log.tmp"
mv "$log.tmp" "$log"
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
  sed "s/@SESSION@/$session/" "{base}/$1.json" | LANGSPAN_TEST_HOST_PID= sh -c "$2" >> "{base}/hooks.log" 2>&1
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
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn start(&self, with: &[String], env: &Env) -> Result<Launched, langspan::Error> {
        let (root, state, workspace) = (self.root(), self.state(), self.workspace());
        let request = StartRequest {
            state_dir: &state,
            workspace_id: &workspace,
            root: &root,
            exe: Path::new(env!("CARGO_BIN_EXE_langspan")),
            lead: "claude-code",
            with,
            size: (200, 50),
        };
        swarm::start_with(&request, env)
    }

    fn call(&self, id: &str, command: Command) -> Outcome {
        langspan::client::call(&self.state(), &Request::new(id, command))
            .unwrap()
            .outcome
    }

    /// The live swarm of this workspace, as the run view reads it.
    fn live(&self) -> Option<Swarm> {
        match self.call("dashboard", Command::Dashboard) {
            Outcome::Dashboard { dashboard } => dashboard
                .swarms
                .into_iter()
                .map(|view| view.swarm)
                .find(|s| s.workspace_id == self.workspace()),
            other => panic!("{other:?}"),
        }
    }

    fn tmux(&self, args: &[&str]) -> std::process::Output {
        Process::new("tmux")
            .args(["-L", &self.socket()])
            .args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", self.base.join("t"))
            .env("HOME", self.home())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn pane_exists(&self, pane: &str) -> bool {
        let out = self.tmux(&["display-message", "-p", "-t", pane, "#{pane_id}"]);
        out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == pane
    }

    /// The fake `claude` logs: one per pane, each its argv and swarm env.
    fn claude_logs(&self) -> Vec<Vec<String>> {
        let mut logs: Vec<Vec<String>> = fs::read_dir(&self.base)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().into_string().unwrap();
                (name.starts_with("claude-") && name.ends_with(".log")).then_some(name)
            })
            .map(|name| {
                fs::read_to_string(self.base.join(name))
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        logs.sort();
        logs
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.tmux(&["kill-server"]);
        if let Some(mut daemon) = self.daemon.take() {
            daemon.stop();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Two Claude Code members join within 10 s of a start. Each `claude` gets
/// its reserved session ID and the owner-only settings file, and no
/// permission or bypass flag. The control pane is on top and the agents
/// side by side below. A permission dialog reported through the settings
/// file's command flags the lead. Stop then ends every tagged pane.
#[test]
fn a_started_swarm_joins_and_stops() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let launched = fixture
        .start(&["claude-code".into()], &fixture.env())
        .unwrap();

    assert_eq!(launched.members.len(), 2);
    support::wait_until("both members join", Duration::from_secs(10), || {
        fixture.live().is_some_and(|s| {
            s.members.len() == 2
                && s.members
                    .iter()
                    .all(|m| m.state == SwarmMemberState::Joined)
        })
    });

    // Each pane ran `claude --session-id UUID --settings FILE`, nothing more.
    let settings = launched.settings.to_str().unwrap();
    let mut expected: Vec<Vec<String>> = launched
        .members
        .iter()
        .map(|m| {
            vec![
                "arg=--session-id".to_owned(),
                format!("arg={}", m.session_id.strip_prefix("claude-code.").unwrap()),
                "arg=--settings".to_owned(),
                format!("arg={settings}"),
                format!("env=LANGSPAN_SWARM={}", launched.swarm_id),
                format!("env=LANGSPAN_STATE_DIR={}", fixture.state().display()),
            ]
        })
        .collect();
    expected.sort();
    assert_eq!(fixture.claude_logs(), expected);

    // Owner-only, with only the waiting hooks: never the admission hooks.
    assert_eq!(mode(&launched.settings), 0o600);
    assert_eq!(mode(launched.settings.parent().unwrap()), 0o700);
    let written: Value = serde_json::from_slice(&fs::read(&launched.settings).unwrap()).unwrap();
    let hooks = written["hooks"].as_object().unwrap();
    let mut events: Vec<(&str, Option<&str>)> = hooks
        .iter()
        .map(|(event, groups)| (event.as_str(), groups[0]["matcher"].as_str()))
        .collect();
    events.sort();
    assert_eq!(
        events,
        [
            ("Notification", Some("idle_prompt|elicitation_dialog")),
            ("PermissionRequest", None),
            ("PreToolUse", Some("AskUserQuestion")),
        ]
    );

    // Control pane on top; the agents side by side below it.
    let listed = fixture.tmux(&[
        "list-panes",
        "-t",
        &launched.window_id,
        "-F",
        "#{pane_id} #{pane_top} #{pane_left} #{pane_height}",
    ]);
    let panes: Vec<(String, u32, u32, u32)> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(|line| {
            let f: Vec<&str> = line.split(' ').collect();
            (
                f[0].to_owned(),
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            )
        })
        .collect();
    assert_eq!(panes.len(), 3, "{panes:?}");
    let control = panes.iter().find(|p| p.0 == launched.control_pane).unwrap();
    // Row 0 may be the control pane's border title.
    assert!(control.1 <= 1, "{panes:?}");
    let agents: Vec<_> = panes
        .iter()
        .filter(|p| p.0 != launched.control_pane)
        .collect();
    assert!(
        agents
            .iter()
            .all(|a| a.1 > control.1 + control.3 && a.1 == agents[0].1),
        "{panes:?}"
    );
    assert_ne!(agents[0].2, agents[1].2, "{panes:?}");
    assert!(control.3 < agents[0].3, "{panes:?}");

    // A permission dialog, reported through the settings file's command.
    let lead = &launched.members[0];
    fs::write(
        fixture.base.join("permission.cmd"),
        hooks["PermissionRequest"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let sent = fixture.tmux(&["send-keys", "-t", &lead.pane_id, "permission", "Enter"]);
    assert!(sent.status.success(), "{sent:?}");
    support::wait_until(
        "the lead waits on a permission",
        Duration::from_secs(10),
        || {
            fixture.live().is_some_and(|s| {
                s.members.iter().any(|m| {
                    m.reservation.lead && m.waiting.is_some_and(|w| w.kind == WaitKind::Permission)
                })
            })
        },
    );

    let stopped = swarm::stop_with(&fixture.state(), &fixture.workspace(), &fixture.env()).unwrap();
    let mut killed = stopped.killed.clone();
    killed.sort();
    let mut all: Vec<String> = panes.iter().map(|p| p.0.clone()).collect();
    all.sort();
    assert_eq!(killed, all);
    assert!(stopped.left.is_empty(), "{stopped:?}");
    assert!(fixture.live().is_none());
    // The session had only the swarm's panes, so the private server ended.
    support::wait_until("the private server ends", Duration::from_secs(5), || {
        !fixture.tmux(&["list-sessions"]).status.success()
    });
    for member in &launched.members {
        support::process_gone(member.pid as i32);
    }
}

/// A pane the coordinator recorded for a member but that carries no
/// `@langspan-swarm` tag is left running by stop, while the tagged pane
/// beside it is ended.
#[test]
fn stop_leaves_an_untagged_pane_even_when_a_member_names_it() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let (workspace, swarm_id) = (fixture.workspace(), "s0f0f0f0f");
    let registered = fixture.call(
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: workspace.clone(),
            root: fixture.root().to_str().unwrap().into(),
        },
    );
    assert!(
        !matches!(registered, Outcome::Error { .. }),
        "{registered:?}"
    );
    let members = ["claude-1", "claude-2"]
        .iter()
        .enumerate()
        .map(|(n, name)| SwarmReservation {
            name: (*name).into(),
            host: "claude-code".into(),
            session_id: format!("claude-code.{n}0000000-0000-4000-8000-000000000000"),
            lead: n == 0,
        })
        .collect();
    let started = fixture.call(
        "start",
        Command::SwarmStart {
            swarm_id: swarm_id.into(),
            workspace_id: workspace.clone(),
            members,
        },
    );
    assert!(matches!(started, Outcome::Swarm { .. }), "{started:?}");

    // The swarm's server, with one tagged pane and one the owner opened.
    let tmux = Tmux::private_with_env(fixture.socket(), fixture.env().tmux);
    let sleeper = |title: &str| PaneSpec {
        cwd: fixture.root(),
        title: title.into(),
        argv: vec!["sleep".into(), "600".into()],
        env: Vec::new(),
    };
    let control = tmux
        .open_swarm_window(swarm_id, &fixture.state(), (120, 40), &sleeper("LangSpan"))
        .unwrap();
    let tagged = tmux
        .split_pane(
            &control.pane_id,
            swarm_id,
            &fixture.state(),
            &sleeper("claude-2"),
        )
        .unwrap();
    let owners = fixture.tmux(&[
        "split-window",
        "-d",
        "-t",
        &control.pane_id,
        "-P",
        "-F",
        "#{pane_id} #{pane_pid}",
        "sleep 600",
    ]);
    assert!(owners.status.success(), "{owners:?}");
    let owners = String::from_utf8_lossy(&owners.stdout).trim().to_owned();
    let (untagged, untagged_pid) = owners.split_once(' ').unwrap();

    // The forged report: claude-1's pane is the owner's.
    for (member, pane, pid) in [
        ("claude-1", untagged, untagged_pid.parse().unwrap()),
        ("claude-2", tagged.pane_id.as_str(), tagged.pid),
    ] {
        let observed = fixture.call(
            &format!("observe-{member}"),
            Command::ObserveSwarm {
                swarm_id: swarm_id.into(),
                step: SwarmStep::Started {
                    member: member.into(),
                    pane_id: pane.into(),
                    pid,
                },
            },
        );
        assert!(matches!(observed, Outcome::Swarm { .. }), "{observed:?}");
    }

    let stopped = swarm::stop_with(&fixture.state(), &workspace, &fixture.env()).unwrap();
    assert_eq!(stopped.killed, std::slice::from_ref(&tagged.pane_id));
    assert_eq!(stopped.left, [untagged.to_owned()]);
    assert!(fixture.pane_exists(untagged));
    assert!(!fixture.pane_exists(&tagged.pane_id));
    assert!(fixture.live().is_none());
}

/// Each refusal comes before anything is reserved or opened, and names
/// what to do.
#[test]
fn a_start_is_refused_before_anything_opens() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let with = ["claude-code".to_owned()];
    let nothing_opened = || {
        assert!(fixture.live().is_none());
        assert!(!fixture.tmux(&["list-sessions"]).status.success());
    };

    // Not hooked: Claude Code's hooks don't cover the workspace yet.
    let error = fixture
        .start(&with, &fixture.env())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("hooks don't cover this workspace"),
        "{error}"
    );
    assert!(
        error.contains("langspan install --hosts claude-code --apply"),
        "{error}"
    );
    nothing_opened();

    fixture.install_hooks();

    // No tmux on PATH: the exact install command.
    let mut env = fixture.env();
    let mut dirs = vec![fixture.base.join("bin"), fixture.base.join("empty")];
    dirs.extend(
        std::env::split_paths(&support::path_without_agents())
            .filter(|dir| !dir.join("tmux").exists()),
    );
    env.tmux.path = Some(std::env::join_paths(dirs).unwrap());
    let error = fixture.start(&with, &env).unwrap_err().to_string();
    assert!(
        error.contains(&format!(
            "install it with: {}",
            langspan::tmux::install_command()
        )),
        "{error}"
    );
    nothing_opened();

    // Already in a swarm's pane: no nested start.
    let mut env = fixture.env();
    env.swarm = Some("s12345678".into());
    let error = fixture.start(&with, &env).unwrap_err().to_string();
    assert!(error.contains("swarm's pane"), "{error}");
    nothing_opened();

    // More than four.
    let five = vec!["claude-code".to_owned(); 4];
    let error = fixture
        .start(&five, &fixture.env())
        .unwrap_err()
        .to_string();
    assert!(error.contains("at most 4"), "{error}");
    nothing_opened();

    // A host not offered.
    let error = fixture
        .start(&["codex".to_owned()], &fixture.env())
        .unwrap_err()
        .to_string();
    assert!(error.contains("codex is not offered"), "{error}");
    nothing_opened();
}
