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

#[path = "swarm_launch/add.rs"]
mod add;
#[path = "swarm_launch/codex_host.rs"]
mod codex_host;
#[path = "swarm_launch/codex_replay.rs"]
mod codex_replay;
#[path = "swarm_launch/codex_sandbox.rs"]
mod codex_sandbox;
#[path = "critical_flows/session.rs"]
mod critical_flows;
#[path = "swarm_launch/end.rs"]
mod end;
#[path = "swarm_launch/interruption.rs"]
mod interruption;
#[path = "swarm_launch/lead.rs"]
mod lead;
#[path = "swarm_launch/needed.rs"]
mod needed;
#[path = "swarm_launch/start_order.rs"]
mod start_order;
#[path = "swarm_launch/steps.rs"]
mod steps;
#[path = "swarm_launch/stop.rs"]
mod stop;
#[path = "swarm_launch/stop_exits.rs"]
mod stop_exits;
mod support;
#[path = "swarm_launch/watcher.rs"]
mod watcher;
#[path = "swarm_launch/workspace.rs"]
mod workspace;

use langspan::{
    protocol::Request,
    swarm::{self, Env, Launched, LaunchedMember, StartRequest},
    tmux::{TmuxEnv, TmuxVersion, parse_version, private_socket_name, resolve_program},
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
/// The protected flow in `critical_flows` reads its terminal through this name.
use steps as tui;

/// tmux 3.2 or later; skipped without it unless `LANGSPAN_REQUIRE_TOOLS=1`.
fn require_tmux() -> bool {
    tmux_supported(Path::new("tmux"))
}

fn tmux_supported(tmux: &Path) -> bool {
    tmux_supported_within(tmux, Duration::from_secs(5))
}

fn tmux_supported_within(tmux: &Path, limit: Duration) -> bool {
    let found = tmux
        .to_str()
        .and_then(|name| resolve_program(name, std::env::var_os("PATH").as_deref()))
        .is_some_and(|program| {
            let mut command = Process::new(program);
            command.arg("-V");
            let out = support::run_step("tmux -V", limit, command);
            out.status.success()
                && parse_version(&String::from_utf8_lossy(&out.stdout))
                    .is_ok_and(|v: TmuxVersion| v.is_supported())
        });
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
const WORKER_PROMPT: &str = "Start the assignment from your swarm lead. If it has not arrived, run `\"$LANGSPAN_SWARM_CLI\" brief SESSION --wait` with your own session ID from the roster. Keep waiting through timeouts until the lead sends your part or the swarm ends.";

struct Fixture {
    base: PathBuf,
    state_path: &'static str,
    daemon: Option<support::Owned>,
    tmux_answers_within: Duration,
}

impl Fixture {
    fn new() -> Self {
        Self::with_state("state")
    }

    fn with_state(state_path: &'static str) -> Self {
        let mut fixture = Self::unstarted(state_path);
        fixture.start_daemon();
        fixture
    }
    fn unstarted(state_path: &'static str) -> Self {
        let base = support::scratch_dir("lsl");
        let fixture = Self {
            base,
            state_path,
            daemon: None,
            tmux_answers_within: Duration::from_secs(5),
        };
        for dir in ["home", "bin", "tools", "t", "empty"] {
            fs::create_dir(fixture.base.join(dir)).unwrap();
        }
        // tmux alone: its directory can also hold a real `claude`.
        let tmux =
            langspan::tmux::resolve_program("tmux", std::env::var_os("PATH").as_deref()).unwrap();
        std::os::unix::fs::symlink(tmux, fixture.base.join("tools/tmux")).unwrap();
        fixture.link_tmux();
        let root = fixture.root();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("README.md"), "demo\n").unwrap();
        support::git_fixed_date(&root, &["init", "--quiet", "-b", "main"]);
        support::git_fixed_date(&root, &["add", "."]);
        support::git_fixed_date(&root, &["commit", "--quiet", "-m", "init"]);
        fixture.write_fake_claude();
        fixture
    }
    fn link_tmux(&self) {
        std::os::unix::fs::symlink(self.base.join("tools/tmux"), self.base.join("bin/tmux"))
            .unwrap();
    }
    fn tmux_stub_path(&self) -> PathBuf {
        let path = self.base.join("bin/tmux");
        fs::remove_file(&path).unwrap();
        path
    }
    fn start_daemon(&mut self) {
        self.start_daemon_with(Path::new(env!("CARGO_BIN_EXE_langspan")));
    }
    fn start_daemon_with(&mut self, binary: &Path) {
        self.start_daemon_in(binary, &[]);
    }
    fn start_daemon_in(&mut self, binary: &Path, env: &[(&str, &Path)]) {
        let mut daemon = Process::new(binary);
        support::in_home(&mut daemon, &self.home())
            .env("PATH", self.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .envs(env.iter().copied())
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(self.state()))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut daemon = support::Owned::spawn(&mut daemon);
        support::daemon_started(&self.state(), &mut daemon);
        self.daemon = Some(daemon);
    }
    fn root(&self) -> PathBuf {
        self.base.join("work")
    }
    fn state(&self) -> PathBuf {
        self.base.join(self.state_path)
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
                call_timeout: TmuxEnv::current()
                    .call_timeout
                    .or(Some(Duration::from_secs(15))),
            },
            swarm: None,
            home: Some(self.home()),
            look: false,
            signed_in: Vec::new(),
            version_answers: Env::current().version_answers,
        }
    }

    /// Claude Code's user-level hooks for this state directory, in the fake home.
    fn install_hooks(&self) {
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
        let command = settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        fs::write(self.base.join("session-start.cmd"), command).unwrap();
        let command = settings["hooks"]["SessionEnd"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        fs::write(self.base.join("session-end.cmd"), command).unwrap();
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
        fs::write(
            self.base.join("session-end.json"),
            self.event_template("session-end"),
        )
        .unwrap();
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo probed >> "{base}/version-calls"
  if [ -f "{base}/version.sh" ]; then exec /bin/sh "{base}/version.sh"; fi
  echo '2.1.337 (Claude Code)'
  exit 0
fi
if [ "$1" = auth ]; then cat "{base}/auth" 2>/dev/null; exit; fi
log="{base}/claude-$$.log"
{{
  printf 'cwd=%s\n' "$(pwd -P)"
  for arg in "$@"; do printf 'arg=%s\n' "$arg"; done
  printf 'env=LANGSPAN_SWARM=%s\n' "$LANGSPAN_SWARM"
  printf 'env=LANGSPAN_SWARM_MEMBER=%s\n' "$LANGSPAN_SWARM_MEMBER"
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
  sed "s/@SESSION@/$session/" "{base}/$1.json" | LANGSPAN_TEST_HOST_PID= LANGSPAN_AUTOSTART=off LANGSPAN_TEST_HOOK_BUDGET_MS={FAKE_HOST_HOOK_BUDGET_MS} sh -c "$2" >> "{base}/hooks.log" 2>&1
}}
send session-start "$(cat "{base}/session-start.cmd")"
while read -r line; do
  case "$line" in
    orphan) sh -c 'trap "" TERM HUP; sleep 1000 & printf "%s\n" "$!" > "{base}/child.$$.tmp" && mv "{base}/child.$$.tmp" "{base}/child"';;
    stubborn) trap '' TERM; sh -c 'sleep 1000 & printf "%s\n" "$!" > "{base}/child.$$.tmp" && mv "{base}/child.$$.tmp" "{base}/child"';;
    heartbeat) printf '%s\n' "$$" > "{base}/heartbeat.$$.tmp" && mv "{base}/heartbeat.$$.tmp" "{base}/heartbeat" ;;
    ends-on-term) trap 'send session-end "$(cat "{base}/session-end.cmd")"; exit 0' TERM; echo "$$" >> "{base}/ends-on-term" ;;
    exit) exit 0 ;;
    permission) send permission "$(cat "{base}/permission.cmd")" ;;
  esac
done
"#
        );
        let path = self.base.join("bin/claude");
        support::write_executable(&path, script);
    }

    fn quick_langspan(&self) -> PathBuf {
        let path = self.base.join("quick-langspan");
        if !path.exists() {
            support::write_executable(
                &path,
                format!(
                    "#!/bin/sh\nLANGSPAN_TEST_SWARM_VIEW_MS=100 exec {} \"$@\"\n",
                    langspan::install::quote(env!("CARGO_BIN_EXE_langspan"))
                ),
            );
        }
        path
    }

    fn start(&self, with: &[String], env: &Env) -> Result<Launched, langspan::Error> {
        self.start_from(&self.quick_langspan(), with, env)
    }

    fn start_from(
        &self,
        exe: &Path,
        with: &[String],
        env: &Env,
    ) -> Result<Launched, langspan::Error> {
        let (root, state, workspace) = (self.root(), self.state(), self.workspace());
        let request = StartRequest {
            state_dir: &state,
            workspace_id: &workspace,
            root: &root,
            exe,
            lead: "claude-code",
            with,
            size: (200, 50),
        };
        swarm::start_with(&request, env)
    }

    fn call(&self, id: &str, command: Command) -> Outcome {
        langspan::ipc::client::call(&self.state(), &Request::new(id, command))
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
        self.tmux_command(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn tmux_command(&self, args: &[&str]) -> Process {
        let mut command = Process::new(self.base.join("tools/tmux"));
        command
            .env("PATH", self.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["-L", &self.socket()])
            .args(args)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", self.base.join("t"))
            .env("HOME", self.home());
        command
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
        let mut servers = vec![self.tmux_command(&["kill-server"])];
        let auxiliary = self.base.join("recorder");
        if auxiliary.exists() {
            servers.push(self.tmux_command(&["-S", auxiliary.to_str().unwrap(), "kill-server"]));
        }
        let limit = self.tmux_answers_within;
        for command in servers {
            let _ =
                std::thread::spawn(move || support::run_step("kill-server", limit, command)).join();
        }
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

    let settings = launched.settings.to_str().unwrap();
    let mut expected: Vec<Vec<String>> = launched
        .members
        .iter()
        .enumerate()
        .map(|(i, m)| {
            assert_eq!(m.name, format!("claude-{}", i + 1));
            assert_eq!(m.host, "claude-code");
            let mut log = vec![
                format!("cwd={}", fixture.root().canonicalize().unwrap().display()),
                "arg=--session-id".to_owned(),
                format!("arg={}", m.session_id.strip_prefix("claude-code.").unwrap()),
                "arg=--settings".to_owned(),
                format!("arg={settings}"),
            ];
            if m.lead {
                log.extend(
                    lead::CLAUDE_LEAD_ARGS
                        .iter()
                        .map(|arg| format!("arg={arg}")),
                );
            }
            log.extend([
                format!("env=LANGSPAN_SWARM={}", launched.swarm_id),
                format!("env=LANGSPAN_SWARM_MEMBER={}", m.name),
                format!("env=LANGSPAN_STATE_DIR={}", fixture.state().display()),
            ]);
            log
        })
        .collect();
    expected.sort();
    assert_eq!(fixture.claude_logs(), expected);

    assert_eq!(mode(&launched.settings), 0o600);
    assert_eq!(mode(launched.settings.parent().unwrap()), 0o700);
    let written: Value = serde_json::from_slice(&fs::read(&launched.settings).unwrap()).unwrap();
    let hooks = written["hooks"].as_object().unwrap();
    let command = &hooks["PermissionRequest"][0]["hooks"][0]["command"];
    let handler = serde_json::json!([{
        "type": "command", "command": command,
        "timeout": langspan::install::HOST_TIMEOUT_SECONDS,
    }]);
    assert_eq!(
        written,
        serde_json::json!({"hooks": {
            "PermissionRequest": [{"hooks": handler}],
            "Notification": [{"matcher": "idle_prompt|elicitation_dialog", "hooks": handler}],
            "PreToolUse": [{"matcher": "AskUserQuestion", "hooks": handler}],
        }})
    );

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
    fixture.install_hooks();
    let run = fixture.start(&[], &fixture.env()).unwrap();
    add::joined(&fixture, 1);
    let tagged = &run.members[0];
    let swarm_id = &run.swarm_id;
    let workspace = fixture.workspace();
    fixture.tmux_text(&["kill-pane", "-t", &run.control_pane]);
    let request = fixture.call(
        "reserve-second",
        Command::SwarmAdd {
            swarm_id: swarm_id.clone(),
            by: tagged.session_id.clone().into(),
            host: "claude-code".into(),
            session_id: "claude-code.6f6c1d6e-2b1a-4c3e-8a5f-0d4b2e7c9a11".into(),
        },
    );
    assert!(matches!(request, Outcome::Swarm { .. }), "{request:?}");

    let owners = fixture.tmux(&[
        "split-window",
        "-d",
        "-t",
        &tagged.pane_id,
        "-P",
        "-F",
        "#{pane_id} #{pane_pid}",
        "sleep 600",
    ]);
    assert!(owners.status.success(), "{owners:?}");
    let owners = String::from_utf8_lossy(&owners.stdout).trim().to_owned();
    let (untagged, untagged_pid) = owners.split_once(' ').unwrap();

    let pid = untagged_pid.parse().unwrap();
    let observed = fixture.call(
        "forged-member",
        Command::ObserveSwarm {
            swarm_id: swarm_id.clone(),
            step: SwarmStep::Started {
                member: "claude-2".into(),
                pane_id: untagged.into(),
                pid,
            },
        },
    );
    assert!(matches!(observed, Outcome::Swarm { .. }), "{observed:?}");
    let stopped = swarm::stop_with(&fixture.state(), &workspace, &fixture.env()).unwrap();
    assert_eq!(stopped.killed, std::slice::from_ref(&tagged.pane_id));
    assert_eq!(stopped.left, [untagged.to_owned()]);
    assert!(fixture.pane_exists(untagged));
    assert_eq!(stop::group(pid), Some(pid));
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

    let mut env = fixture.env();
    let empty = fixture.base.join("empty");
    support::write_executable(empty.join("claude"), "#!/bin/sh\nexit 0\n");
    env.tmux.path = Some(empty.into_os_string());
    let error = fixture.start(&with, &env).unwrap_err().to_string();
    assert!(
        error.contains("tmux is required")
            && match langspan::tmux::install_command() {
                "brew install tmux" => error.ends_with("See https://brew.sh"),
                command => error.contains(command),
            },
        "{error}"
    );
    nothing_opened();

    let mut env = fixture.env();
    env.swarm = Some("s12345678".into());
    let error = fixture.start(&with, &env).unwrap_err().to_string();
    assert!(error.contains("swarm's pane"), "{error}");
    nothing_opened();

    let five = vec!["claude-code".to_owned(); 4];
    let error = fixture
        .start(&five, &fixture.env())
        .unwrap_err()
        .to_string();
    assert!(error.contains("at most 4"), "{error}");
    nothing_opened();

    let error = fixture
        .start(&["cursor".to_owned()], &fixture.env())
        .unwrap_err()
        .to_string();
    assert!(error.contains("cursor is not offered"), "{error}");
    nothing_opened();
}

#[test]
fn disabled_hooks_refuse_before_reservation_and_respect_local_overrides() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let user = fixture.home().join(".claude/settings.json");
    let mut settings: Value = serde_json::from_slice(&fs::read(&user).unwrap()).unwrap();
    settings["disableAllHooks"] = true.into();
    fs::write(&user, settings.to_string()).unwrap();
    let project = fixture.root().join(".claude");
    fs::create_dir(&project).unwrap();
    let assert_disabled = |expected: &Path| {
        let error = fixture.start(&[], &fixture.env()).unwrap_err().to_string();
        assert!(
            error.contains("disableAllHooks") && error.contains(expected.to_str().unwrap()),
            "{error}"
        );
        assert!(fixture.live().is_none());
        assert!(!fixture.tmux(&["list-sessions"]).status.success());
    };
    assert_disabled(&user);
    fs::write(
        project.join("settings.json"),
        r#"{"disableAllHooks":false}"#,
    )
    .unwrap();
    let local = project.join("settings.local.json");
    fs::write(&local, r#"{"disableAllHooks":true}"#).unwrap();
    assert_disabled(&local);
    fs::remove_file(local).unwrap();
    fixture.start(&[], &fixture.env()).unwrap();
}

#[test]
fn the_plugin_alone_is_not_enough_as_its_hooks_need_langspan_on_the_tools_path() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let user = fixture.home().join(".claude/settings.json");
    fs::create_dir_all(user.parent().unwrap()).unwrap();
    fs::write(&user, r#"{"enabledPlugins":{"langspan@langspan":true}}"#).unwrap();
    let project = fixture.root().join(".claude");
    fs::create_dir_all(&project).unwrap();
    let local = project.join("settings.local.json");

    let error = fixture.start(&[], &fixture.env()).unwrap_err().to_string();
    assert!(
        error.contains("hooks don't cover this workspace"),
        "{error}"
    );
    assert!(
        error.contains("langspan install --hosts claude-code --apply"),
        "{error}"
    );
    fs::write(&local, r#"{"disableAllHooks":true}"#).unwrap();
    let error = fixture.start(&[], &fixture.env()).unwrap_err().to_string();
    assert!(error.contains("disableAllHooks"), "{error}");
    assert!(fixture.live().is_none());
}

/// `swarm start --json` is for scripts: it prints the launch as JSON and
/// leaves the panes running instead of attaching the caller's terminal.
#[test]
fn start_json_prints_the_launch_and_does_not_attach() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let mut cli = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let out = support::in_home(&mut cli, &fixture.home())
        .current_dir(fixture.root())
        .env("PATH", fixture.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env_remove("LANGSPAN_SWARM")
        .env("TMUX_TMPDIR", fixture.base.join("t"))
        .arg("--state-dir")
        .arg(fixture.state())
        .args(["--json", "swarm", "start", "--lead", "claude-code"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let launched: Value = serde_json::from_slice(&out.stdout).expect("only JSON on stdout");
    assert!(launched["swarm_id"].is_string(), "{launched}");
    let panes = fixture.tmux(&["list-panes", "-a", "-F", "#{pane_id}"]);
    assert!(!panes.stdout.is_empty(), "the panes are still running");
    let clients = fixture.tmux(&["list-clients"]);
    assert!(
        clients.status.success() && clients.stdout.is_empty(),
        "no terminal attached: {clients:?}"
    );
}

#[test]
fn a_linked_worktree_joins_through_the_main_checkouts_local_hooks() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    let main = fixture.base.join("main");
    fs::rename(fixture.root(), &main).unwrap();
    support::git_fixed_date(
        &main,
        &[
            "worktree",
            "add",
            "--detach",
            fixture.root().to_str().unwrap(),
        ],
    );
    let mut install = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let out = support::in_home(&mut install, &fixture.home())
        .env("PATH", fixture.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(fixture.state())
        .args([
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "main",
            "--root",
        ])
        .arg(&main)
        .arg("--apply")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let local = main.join(".claude/settings.local.json");
    let settings: Value = serde_json::from_slice(&fs::read(&local).unwrap()).unwrap();
    fs::write(
        fixture.base.join("session-start.cmd"),
        settings["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let cli = || {
        let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut cmd, &fixture.home())
            .current_dir(fixture.root())
            .env("PATH", fixture.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_SWARM_CALL_MS", "15000")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("LANGSPAN_SWARM")
            .env("TMUX_TMPDIR", fixture.base.join("t"))
            .arg("--state-dir")
            .arg(fixture.state())
            .args(["--json", "swarm"]);
        cmd
    };
    let start = ["start", "--lead", "claude-code", "--with", "claude-code"];
    let nested = cli()
        .env("LANGSPAN_SWARM", "")
        .args(start)
        .output()
        .unwrap();
    assert!(
        !nested.status.success()
            && String::from_utf8_lossy(&nested.stderr).contains("swarm's pane"),
        "{nested:?}"
    );
    let launched = cli().args(start).output().unwrap();
    assert!(launched.status.success(), "{launched:?}");
    let launched: Value = serde_json::from_slice(&launched.stdout).unwrap();
    assert_eq!(launched["members"].as_array().unwrap().len(), 2);
    assert_ne!(launched["workspace_id"].as_str().unwrap(), "main");
    support::wait_until(
        "the inherited SessionStart joins the worktree reservation",
        Duration::from_secs(10),
        || {
            let Outcome::Dashboard { dashboard } = fixture.call("joined", Command::Dashboard)
            else {
                return false;
            };
            dashboard.swarms.iter().any(|s| {
                s.swarm.swarm_id == launched["swarm_id"]
                    && s.swarm.members.len() == 2
                    && s.swarm
                        .members
                        .iter()
                        .all(|m| m.state == SwarmMemberState::Joined)
            })
        },
    );
    let stopped = cli().arg("stop").output().unwrap();
    assert!(stopped.status.success(), "{stopped:?}");
    let mut partial = settings;
    partial["hooks"]
        .as_object_mut()
        .unwrap()
        .remove("SessionStart");
    fs::write(local, partial.to_string()).unwrap();
    let partial = cli().args(start).output().unwrap();
    assert!(
        !partial.status.success()
            && String::from_utf8_lossy(&partial.stderr).contains("hooks don't cover"),
        "{partial:?}"
    );
}

#[test]
fn a_failed_member_kill_keeps_stop_retryable() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let launched = add::start_with_paused_control(&fixture);
    let stub = fixture.tmux_stub_path();
    let real = langspan::install::quote(fixture.base.join("tools/tmux").to_str().unwrap());
    support::write_executable(
        &stub,
        format!(
            "#!/bin/sh\nfor arg do\n  if [ \"$arg\" = kill-pane ]; then echo 'test kill failure' >&2; exit 1; fi\ndone\nexec {real} \"$@\"\n"
        ),
    );
    let first = Process::new(&stub).arg("-V").output().unwrap();
    assert!(first.status.success(), "{first:?}");
    let stop = || swarm::stop_with(&fixture.state(), &fixture.workspace(), &fixture.env());
    let refused = stop();
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.to_string().contains("test kill failure")),
        "{refused:?}"
    );
    assert!(fixture.live().unwrap().ended.is_none());
    assert!(fixture.pane_exists(&launched.members[0].pane_id));
    fs::remove_file(stub).unwrap();
    fixture.link_tmux();
    assert_eq!(stop().unwrap().killed.len(), 2);
}

#[test]
fn stop_releases_a_workspace_after_its_tmux_window_was_closed() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let owner = fixture.tmux(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "owner",
        "-P",
        "-F",
        "#{pane_id} #{socket_path},#{pid},0",
        "sleep 600",
    ]);
    assert!(owner.status.success(), "{owner:?}");
    let output = String::from_utf8(owner.stdout).unwrap();
    let (pane, socket) = output.trim().split_once(' ').unwrap();
    let mut env = fixture.env();
    env.tmux.tmux = Some(socket.into());
    env.tmux.tmux_pane = Some(pane.into());
    let launched = fixture.start(&[], &env).unwrap();
    assert!(launched.inside_tmux);
    let closed = fixture.tmux(&["kill-window", "-t", &launched.window_id]);
    assert!(closed.status.success(), "{closed:?}");
    let stopped = swarm::stop_with(&fixture.state(), &fixture.workspace(), &fixture.env()).unwrap();
    assert!(stopped.killed.is_empty() && stopped.left.is_empty());
    assert!(fixture.pane_exists(pane));
    assert!(fixture.live().is_none());
}

#[test]
fn stop_finds_a_running_swarm_omitted_from_the_dashboard() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let launched = fixture.start(&[], &fixture.env()).unwrap();
    omit_from_dashboard(&fixture, &launched.swarm_id);
    let stopped = swarm::stop_with(&fixture.state(), &fixture.workspace(), &fixture.env()).unwrap();
    assert_eq!(stopped.swarm_id, launched.swarm_id);
    assert_eq!(stopped.killed.len(), 2);
    assert!(!fixture.pane_exists(&launched.members[0].pane_id));
}

#[test]
fn attach_finds_a_running_swarm_omitted_from_the_dashboard() {
    if !require_tmux() {
        return;
    }
    let fixture = Fixture::new();
    fixture.install_hooks();
    let owner = fixture.tmux_text(&[
        "-f",
        "/dev/null",
        "new-session",
        "-ds",
        "owner",
        "-P",
        "-F",
        "#{pane_id} #{socket_path},#{pid},0",
        "sleep 90",
    ]);
    let (pane, socket) = owner.trim().split_once(' ').unwrap();
    let mut env = fixture.env();
    env.tmux.tmux = Some(socket.into());
    env.tmux.tmux_pane = Some(pane.into());
    let launched = fixture.start(&[], &env).unwrap();
    omit_from_dashboard(&fixture, &launched.swarm_id);
    let out = fixture.attach_cli().output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8(out.stdout).unwrap().contains("attach -t"));
}

fn omit_from_dashboard(fixture: &Fixture, swarm_id: &str) {
    for i in 0..5 {
        let id = format!("earlier-{i}");
        let root = fixture.base.join(&id);
        fs::create_dir(&root).unwrap();
        let registered = fixture.call(
            &format!("workspace-{i}"),
            Command::WorkspaceRegister {
                workspace_id: id.clone(),
                root: root.to_str().unwrap().into(),
            },
        );
        assert!(
            matches!(registered, Outcome::Workspace { .. }),
            "{registered:?}"
        );
        let reserved = fixture.call(
            &format!("start-{i}"),
            Command::SwarmStart {
                swarm_id: id.clone(),
                workspace_id: id,
                members: vec![SwarmReservation {
                    name: "claude-1".into(),
                    host: "claude-code".into(),
                    session_id: format!("claude-code.earlier-{i}"),
                    lead: true,
                }],
            },
        );
        assert!(matches!(reserved, Outcome::Swarm { .. }), "{reserved:?}");
    }
    let Outcome::Dashboard { dashboard } = fixture.call("dashboard", Command::Dashboard) else {
        panic!("expected dashboard")
    };
    assert!(dashboard.more_swarms > 0);
    assert!(
        dashboard
            .swarms
            .iter()
            .all(|view| view.swarm.swarm_id != swarm_id)
    );
}

impl Fixture {
    fn attach_cli(&self) -> Process {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .current_dir(self.root())
            .env("PATH", self.path())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("TMUX_TMPDIR", self.base.join("t"))
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .arg("--state-dir")
            .arg(self.state())
            .args(["swarm", "attach"]);
        command
    }

    fn tmux_text(&self, args: &[&str]) -> String {
        let out = self.tmux(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn claimed_task(&self, member: &LaunchedMember) -> Value {
        let cmd = serde_json::from_value(
            serde_json::json!({"op":"task_list","session_id":member.session_id}),
        )
        .unwrap();
        serde_json::to_value(self.call("tasks", cmd)).unwrap()
    }

    fn claim(&self, member: &LaunchedMember) {
        for (id, cmd) in [
            (
                "add",
                serde_json::json!({"op":"task_add","session_id":member.session_id,"title":"Keep working"}),
            ),
            (
                "claim",
                serde_json::json!({"op":"task_update","session_id":member.session_id,"task_id":"t1","action":"claim"}),
            ),
        ] {
            let out = self.call(id, serde_json::from_value(cmd).unwrap());
            assert!(!matches!(out, Outcome::Error { .. }), "{out:?}");
        }
    }
}

fn attach_in_terminal(f: &Fixture, launched: &Launched, bare: bool) {
    let expected = format!("langspan-{}", launched.swarm_id);
    let term = f.base.join("recorder");
    if bare {
        let way = format!("Go there: langspan swarm attach {}", launched.swarm_id);
        support::wait_for(
            "bare langspan to name the way back",
            Duration::from_secs(8),
            || {
                let mut cmd = Process::new(env!("CARGO_BIN_EXE_langspan"));
                support::in_home(&mut cmd, &f.home())
                    .env("PATH", f.path())
                    .env("LANGSPAN_AUTOSTART", "off")
                    .env("LANGSPAN_STATE_DIR", f.state())
                    .env("TERM", "xterm-256color")
                    .current_dir(f.root());
                let mut bare = support::terminal::Session::lead_as("session", &cmd, false, 30, 200);
                bare.pump(Duration::from_secs(5));
                let shown = bare.flat();
                shown.contains(&way).then_some(()).ok_or(shown)
            },
        );
    }

    let mut cmd = Process::new("tmux");
    support::in_home(&mut cmd, &f.home())
        .env("PATH", f.path())
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TERM", "xterm-256color")
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env("LANGSPAN_STATE_DIR", f.state())
        .arg("-S")
        .arg(&term)
        .args([
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "screen",
            "-x",
            "100",
            "-y",
            "30",
            "-c",
        ])
        .arg(f.root())
        .args([
            "env",
            "-u",
            "TMUX",
            "-u",
            "TMUX_PANE",
            env!("CARGO_BIN_EXE_langspan"),
        ]);
    cmd.args(["swarm", "attach"]).arg(&launched.swarm_id);
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    support::wait_until(
        "client attached to recorded session",
        Duration::from_secs(8),
        || {
            f.tmux_text(&["list-clients", "-F", "#{client_session}"])
                .trim()
                == expected
        },
    );
    f.tmux_text(&["detach-client", "-s", &expected]);
    support::wait_until("recorder client exited", Duration::from_secs(8), || {
        !Process::new("tmux")
            .env("PATH", f.path())
            .arg("-S")
            .arg(&term)
            .arg("list-sessions")
            .output()
            .unwrap()
            .status
            .success()
    });
}

#[test]
fn private_return_after_detach_and_coordinator_restart_keeps_processes_and_claim() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::new();
    f.install_hooks();
    let launched = f.start(&["claude-code".into()], &f.env()).unwrap();
    support::wait_until("both members joined", Duration::from_secs(12), || {
        f.live().is_some_and(|s| {
            s.members
                .iter()
                .all(|m| m.state == SwarmMemberState::Joined)
        })
    });
    let lead = &launched.members[0];
    f.claim(lead);
    let task = f.claimed_task(lead);
    assert_eq!(task["tasks"][0]["owner"], lead.session_id);
    let before = f.live().unwrap();
    let processes = |f: &Fixture| {
        f.tmux_text(&[
            "list-panes",
            "-t",
            &launched.window_id,
            "-F",
            "#{pane_id} #{pane_pid} #{pane_dead}",
        ])
    };
    let panes_before = processes(&f);
    attach_in_terminal(&f, &launched, false);
    f.tmux_text(&["send-keys", "-t", &lead.pane_id, "heartbeat", "Enter"]);
    support::wait_until(
        "detached process heartbeat",
        Duration::from_secs(15),
        || {
            fs::read_to_string(f.base.join("heartbeat"))
                .is_ok_and(|out| out.trim() == lead.pid.to_string())
        },
    );
    drop(f.daemon.take());
    f.start_daemon();
    assert_eq!(f.live().unwrap(), before);
    attach_in_terminal(&f, &launched, true);
    assert_eq!(f.live().unwrap(), before);
    let panes_after = processes(&f);
    assert_eq!(panes_before, panes_after);
    println!("pane_id pane_pid pane_dead before and after restart/return:\n{panes_after}");
    assert!(panes_before.lines().all(|line| line.ends_with(" 0")));
    assert_eq!(f.claude_logs().len(), 2);
    let registered = f.call(
        "next-hook",
        serde_json::from_value(serde_json::json!({
            "op":"session_register","workspace_id":f.workspace(),"session_id":lead.session_id
        }))
        .unwrap(),
    );
    assert!(
        !matches!(registered, Outcome::Error { .. }),
        "{registered:?}"
    );
    assert_eq!(f.claimed_task(lead), task);
    let expected = format!("langspan-{}", launched.swarm_id);
    println!(
        "returned to {expected} after detach and daemon restart; panes {:?}, heartbeat {}, claim t1 retained",
        launched
            .members
            .iter()
            .map(|m| (&m.pane_id, m.pid))
            .collect::<Vec<_>>(),
        lead.pid
    );
}

#[test]
fn return_to_owner_selects_only_the_recorded_window_or_prints_its_destination() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let config = f.base.join("owner.conf");
    fs::write(
        &config,
        "set -g @owner sentinel\nbind F8 display-message owner\n",
    )
    .unwrap();
    let owner = f.tmux_text(&[
        "-f",
        config.to_str().unwrap(),
        "new-session",
        "-d",
        "-s",
        "owner",
        "-P",
        "-F",
        "#{pane_id} #{socket_path},#{pid},0",
        "sleep 90",
    ]);
    let (pane, value) = owner.trim().split_once(' ').unwrap();
    let snapshot = || {
        [
            vec!["show-options", "-g"],
            vec!["show-options", "-s"],
            vec!["show-options", "-gw"],
            vec!["list-keys"],
        ]
        .map(|args| f.tmux_text(&args))
    };
    let before = snapshot();
    let original = fs::read(&config).unwrap();
    let mut env = f.env();
    env.tmux.tmux = Some(value.into());
    env.tmux.tmux_pane = Some(pane.into());
    let launch = f.start(&[], &env).unwrap();
    let socket = value.rsplitn(3, ',').nth(2).unwrap();
    let second_socket = f.base.join("recorder");
    let other = f.tmux_text(&[
        "-S",
        second_socket.to_str().unwrap(),
        "-f",
        "/dev/null",
        "new-session",
        "-ds",
        "other",
        "-P",
        "-F",
        "#{socket_path},#{pid},0",
        "sleep 90",
    ]);
    for (context, agent) in [
        (None, false),
        (Some(other.trim()), false),
        (Some(value), true),
    ] {
        let mut cmd = f.attach_cli();
        if let Some(server) = context {
            cmd.env("TMUX", server).env("TMUX_PANE", pane);
        }
        if agent {
            cmd.env("LANGSPAN_SWARM_MEMBER", "claude-1");
        }
        let out = cmd.output().unwrap();
        let message = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.status.success() && message.contains(socket) && message.contains("attach -t '$0'"),
            "{message} {:?}",
            out.stderr
        );
        assert_eq!(
            f.tmux_text(&["display-message", "-p", "-t", "owner:", "#{window_id}"])
                .trim(),
            "@0"
        );
    }
    let out = f
        .attach_cli()
        .env("TMUX", value)
        .env("TMUX_PANE", pane)
        .arg(&launch.swarm_id)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        f.tmux_text(&["display-message", "-p", "-t", "owner:", "#{window_id}"])
            .trim(),
        launch.window_id
    );
    let before_file = f.base.join("before");
    let after_file = f.base.join("after");
    let after = snapshot();
    for ((label, old), new) in [
        "session-options",
        "server-options",
        "window-options",
        "bindings",
        "configuration",
    ]
    .into_iter()
    .zip(
        before
            .iter()
            .map(String::as_bytes)
            .chain(Some(original.as_slice())),
    )
    .zip(
        after
            .iter()
            .map(String::as_bytes)
            .chain(Some(fs::read(&config).unwrap().as_slice())),
    ) {
        fs::write(&before_file, old).unwrap();
        fs::write(&after_file, new).unwrap();
        let diff = Process::new("diff")
            .arg("-u")
            .arg(&before_file)
            .arg(&after_file)
            .output()
            .unwrap();
        assert!(
            diff.status.success() && diff.stdout.is_empty(),
            "{label}: {diff:?}"
        );
        println!("{label}: {} bytes, diff -u exit 0, empty diff", old.len());
    }
    f.tmux_text(&["new-session", "-ds", "unrelated", "sleep 90"]);
    f.tmux_text(&["kill-session", "-t", "=owner"]);
    let gone = f.attach_cli().output().unwrap();
    assert!(
        !gone.status.success() && String::from_utf8_lossy(&gone.stderr).contains("server_gone"),
        "{gone:?}"
    );
    assert!(
        f.tmux(&["has-session", "-t", "=unrelated"])
            .status
            .success()
    );
    println!(
        "selected {} in owner session $0; session/server/window options, bindings, config byte-identical",
        launch.window_id
    );
}

#[test]
fn unreadable_and_timed_out_probes_keep_claim_until_confirmed_loss() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let launch = f.start(&[], &f.env()).unwrap();
    let lead = &launch.members[0];
    support::wait_until("lead joined", Duration::from_secs(10), || {
        f.live()
            .is_some_and(|s| s.members[0].state == SwarmMemberState::Joined)
    });
    f.claim(lead);
    let before = f.live().unwrap();
    let task = f.claimed_task(lead);
    let stub = f.tmux_stub_path();
    for (body, error) in [
        ("echo unexpected", "unexpected output"),
        ("exec sleep 30", "timed out"),
    ] {
        support::write_executable(&stub, format!("#!/bin/sh\n{body}\n"));
        let mut attach = f.attach_cli();
        let out = attach.env("LANGSPAN_TEST_SWARM_CALL_MS", "1000").output();
        let out = out.unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(error),
            "{out:?}"
        );
        assert_eq!(f.live().unwrap(), before);
        assert_eq!(f.claimed_task(lead), task);
    }
    fs::remove_file(stub).unwrap();
    f.link_tmux();
    f.tmux_text(&["kill-server"]);
    let out = f.attach_cli().output().unwrap();
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("server_gone"),
        "{out:?}"
    );
    assert!(f.live().is_none());
    let history = serde_json::to_value(f.call(
        "after-loss",
        Command::Events {
            after: 0,
            limit: 500,
        },
    ))
    .unwrap();
    let events = history["events"].as_array().unwrap();
    for kind in ["swarm_member_exited", "swarm_ended"] {
        assert_eq!(
            events
                .iter()
                .filter(|e| e["event"]["type"] == kind
                    && e["event"]["swarm_id"] == launch.swarm_id
                    && (e["event"]["reason"] == "server_gone"
                        || e["event"]["end"]["reason"] == "server_gone"))
                .count(),
            1
        );
    }
}

#[test]
fn return_without_a_recorded_location_explains_recovery() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let register = f.call(
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: f.workspace(),
            root: f.root().to_str().unwrap().into(),
        },
    );
    assert!(matches!(register, Outcome::Workspace { .. }));
    let mut cmd: Value =
        serde_json::from_str(include_str!("../fixtures/swarm-start-command-v10.json")).unwrap();
    cmd["command"]["workspace_id"] = f.workspace().into();
    let started = f.call(
        "legacy",
        serde_json::from_value(cmd["command"].clone()).unwrap(),
    );
    assert!(matches!(started, Outcome::Swarm { .. }));
    let out = f.attach_cli().output().unwrap();
    assert!(
        !out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("original tmux session"),
        "{out:?}"
    );
    assert!(f.live().is_some());
}

const VERSION_LIMIT: Duration = Duration::from_secs(15);

fn assert_version_launch(answer: &str, limit: Duration, notice: Option<&str>) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    fs::write(f.base.join("version.sh"), answer).unwrap();
    let start = std::time::Instant::now();
    let env = Env {
        version_answers: limit,
        ..f.env()
    };
    let launched = f.start(&["claude-code".into()], &env).unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(12),
        "launch took {:?}",
        start.elapsed()
    );
    assert_eq!(launched.members.len(), 2);
    assert_eq!(
        fs::read_to_string(f.base.join("version-calls")).unwrap_or_default(),
        "probed\n"
    );
    let json = serde_json::to_value(launched).unwrap();
    let notices = json["notices"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        notices,
        notice
            .into_iter()
            .chain([lead::CLAUDE_LEAD])
            .map(Value::from)
            .collect::<Vec<_>>()
    );
}

#[test]
fn version_launch_verified() {
    assert_version_launch("echo '2.1.337 (Claude Code)'", VERSION_LIMIT, None);
}

#[test]
fn version_launch_unverified() {
    assert_version_launch(
        "echo '9.9.9 (Claude Code)'",
        VERSION_LIMIT,
        Some("not verified with Claude Code 9.9.9"),
    );
}

#[test]
fn version_launch_timeout() {
    assert_version_launch(
        "exec /bin/sleep 60",
        Duration::from_millis(1500),
        Some("could not read the Claude Code version"),
    );
}

#[test]
fn version_launch_nonzero() {
    assert_version_launch(
        "echo '2.1.337 (Claude Code)'; exit 1",
        VERSION_LIMIT,
        Some("could not read the Claude Code version"),
    );
}

#[test]
fn version_launch_garbage() {
    assert_version_launch(
        "echo nonsense",
        VERSION_LIMIT,
        Some("could not read the Claude Code version"),
    );
}

#[test]
fn fake_host_hooks_never_autostart_a_daemon_after_fixture_stops_its_own() {
    if !require_tmux() {
        return;
    }
    let mut f = Fixture::new();
    f.install_hooks();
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
fn fake_host_hooks_run_with_the_fixture_call_budget() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    f.install_hooks();
    let path = f.base.join("session-start.cmd");
    let command = fs::read_to_string(&path).unwrap();
    let overrun = command.replacen(" hook claude-code ", " hook claude-code --budget-ms 1 ", 1);
    assert_ne!(overrun, command);
    fs::write(&path, overrun).unwrap();
    f.start(&[], &f.env()).unwrap();
    add::joined(&f, 1);
}

#[test]
#[ignore = "runs as the fake Codex host for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, args| match role {
        "assign" => workspace::assign(&args),
        _ => codex_host::serve(args),
    });
}
