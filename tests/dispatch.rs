#![cfg(unix)]
//! `langspan dispatch` (issue #883, ADR 0059) with the real binary, real
//! Git, a real coordinator and real processes. A process test because what
//! is verified is a program started by another: its command line, standard
//! input, directory and environment, the queue read from a file, the
//! integration branch fetched from a remote, and the agents counted from
//! their processes and the coordinator's sessions.
//!
//! GitHub and the host are stand-in scripts the test writes, first on the
//! CLI's `PATH`: `gh` answers `gh api` with the issues the test sets, and
//! `claude` records its arguments, directory, environment and prompt, then
//! holds or exits as the test asks. The checkout's `origin` names a GitHub
//! URL that Git rewrites to a bare repository beside it.

#[path = "dispatch/failures.rs"]
mod failures;
mod support;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write as _,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::Duration,
};

const GH: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$DISPATCH_TEST_RECORD/gh-calls"
case "$*" in
  *"page=1"*) cat "$DISPATCH_TEST_RECORD/issues.json" ;;
  *) echo '[]' ;;
esac
"#;

/// The stand-in host: one record folder per process.
const CLAUDE: &str = r#"#!/bin/sh
printf '%s\n' "$$" >> "$DISPATCH_TEST_RECORD/claude-starts"
out="$DISPATCH_TEST_RECORD/agent-$$"
mkdir -p "$out"
for arg in "$@"; do printf '%s\n' "$arg"; done > "$out/args"
pwd -P > "$out/cwd"
printf '%s' "$CLAUDE_CONFIG_DIR" > "$out/config"
cat > "$out/prompt"
if [ "$DISPATCH_TEST_MODE" = hold ]; then while :; do sleep 1; done; fi
echo "done"
"#;

const TEMPLATE: &str =
    "Resolve issue #{issue} in {repo}.\n<!-- retry -->\nSession {attempt}; read {log} first.\n";

struct World {
    base: PathBuf,
    _daemon: support::Owned,
    mode: &'static str,
}

impl World {
    fn new(name: &str, mode: &'static str) -> Self {
        let base = PathBuf::from(format!("/tmp/lsdp-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for dir in ["root", "bin", "record", "agents"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        support::private_dir(&base.join("state"));
        let base = fs::canonicalize(base).unwrap();
        let (root, remote) = (base.join("root"), base.join("remote.git"));
        support::git(
            &base,
            &["init", "-q", "--bare", "-b", "trunk", "remote.git"],
        );
        support::git(&root, &["init", "-q", "-b", "trunk"]);
        fs::create_dir_all(root.join(".langspan")).unwrap();
        let land = json!({"version": 1, "onto": "trunk", "remote": "origin", "gate": ["true"]});
        fs::write(root.join(".langspan/land.json"), land.to_string()).unwrap();
        let mix = r#"{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "wip": {"per_area": 1}}"#;
        fs::write(root.join(".langspan/work-mix.json"), mix).unwrap();
        fs::write(root.join(".langspan/dispatch.md"), TEMPLATE).unwrap();
        support::git(&root, &["add", "."]);
        support::git(&root, &["commit", "-qm", "init"]);
        let url = "https://github.com/o/r";
        support::git(&root, &["remote", "add", "origin", url]);
        let rewrite = format!("url.{}.insteadOf", remote.display());
        support::git(&root, &["config", &rewrite, url]);
        support::git(&root, &["push", "-q", "origin", "trunk"]);
        for (name, text) in [("gh", GH), ("claude", CLAUDE)] {
            let path = base.join("bin").join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let state = base.join("state");
        let daemon = support::coordinator(&state);
        let world = Self {
            base,
            _daemon: daemon,
            mode,
        };
        let added = world.langspan(
            &["workspace", "add", "demo"],
            &[root.to_str().unwrap(), "--request-id", "w1"],
        );
        assert!(added.status.success(), "{added:?}");
        world
    }

    fn root(&self) -> PathBuf {
        self.base.join("root")
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn grant(&self, on: bool) {
        let path = self.state().join("config.json");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .unwrap();
        file.write_all(json!({"dispatch": on}).to_string().as_bytes())
            .unwrap();
    }

    /// The open issues `gh` answers, as `(number, labels)`.
    fn issues(&self, issues: &[(u64, &[&str])]) {
        let items: Vec<Value> = (issues.iter())
            .map(|(n, labels)| {
                let labels: Vec<Value> = labels.iter().map(|l| json!({"name": l})).collect();
                json!({"number": n, "title": format!("Issue {n}"), "labels": labels})
            })
            .collect();
        let path = self.base.join("record/issues.json");
        fs::write(path, Value::from(items).to_string()).unwrap();
    }

    fn queue(&self, text: &str) -> PathBuf {
        let path = self.base.join("queue.tsv");
        fs::write(&path, text).unwrap();
        path
    }

    fn langspan(&self, words: &[&str], extra: &[&str]) -> Output {
        self.langspan_in(words, extra, Some(&self.base.join("agents")))
    }

    /// `langspan --state-dir STATE WORDS EXTRA` in the checkout, with the
    /// stand-ins first on `PATH` and `CLAUDE_CONFIG_DIR` set to `config`.
    fn langspan_in(&self, words: &[&str], extra: &[&str], config: Option<&Path>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .current_dir(self.root())
            .env("LANGSPAN_AUTOSTART", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.base.join("bin").display()),
            )
            .env("DISPATCH_TEST_RECORD", self.base.join("record"))
            .env("DISPATCH_TEST_MODE", self.mode)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("CURSOR_HOME")
            .arg("--state-dir")
            .arg(self.state())
            .args(words)
            .args(extra)
            .stdin(Stdio::null());
        if let Some(config) = config {
            command.env("CLAUDE_CONFIG_DIR", config);
            command.env("CODEX_HOME", config);
            command.env("CURSOR_HOME", config);
        }
        command.output().unwrap()
    }

    /// One `dispatch run --once` pass with `extra`; its JSON report.
    fn pass(&self, queue: &Path, extra: &[&str]) -> Value {
        let mut words = vec!["dispatch", "run", "--once", "--json", "--queue"];
        words.push(queue.to_str().unwrap());
        let output = self.langspan(&words, extra);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Each started agent's record folder, by the issue its prompt names,
    /// once `count` agents have made theirs.
    fn agents(&self, count: usize) -> Vec<(u64, PathBuf)> {
        let folders = || -> Vec<PathBuf> {
            (fs::read_dir(self.base.join("record")).unwrap())
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.file_name()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .starts_with("agent-")
                })
                .collect()
        };
        support::wait_until("the agents' records", Duration::from_secs(30), || {
            folders().len() >= count
        });
        let mut agents = Vec::new();
        for path in folders() {
            support::wait_until("the agent's prompt", Duration::from_secs(30), || {
                fs::read_to_string(path.join("prompt")).is_ok_and(|p| p.contains('\n'))
            });
            let prompt = fs::read_to_string(path.join("prompt")).unwrap();
            let issue = prompt
                .split_once("issue #")
                .and_then(|(_, rest)| rest.split(' ').next()?.parse().ok())
                .unwrap();
            agents.push((issue, path));
        }
        agents.sort();
        agents
    }

    fn records(&self) -> Vec<Value> {
        let text =
            fs::read_to_string(self.state().join("dispatch/started.jsonl")).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for record in self.records() {
            if let Some(pid) = record["process"]["pid"].as_u64() {
                let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
            }
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn started(pass: &Value) -> Vec<u64> {
    let started = pass["started"].as_array().unwrap();
    started
        .iter()
        .map(|s| s["issue"].as_u64().unwrap())
        .collect()
}

fn skipped(pass: &Value, issue: u64) -> String {
    let verdicts = pass["verdicts"].as_array().unwrap();
    let verdict = verdicts.iter().find(|v| v["issue"] == issue).unwrap();
    verdict["skipped"].as_str().unwrap_or_default().to_owned()
}

fn kill(pid: u64) {
    let _ = Command::new("kill").arg("-9").arg(pid.to_string()).status();
    support::process_gone(pid as i32);
}

#[test]
fn dispatch_is_off_by_default_and_runs_only_on_the_agents_own_sign_in() {
    let world = World::new("off", "hold");
    world.issues(&[(1, &[])]);
    let queue = world.queue("1 -\n");
    let run = [
        "dispatch",
        "run",
        "--once",
        "--queue",
        queue.to_str().unwrap(),
    ];
    let off = world.langspan(&run, &[]);
    assert_eq!(off.status.code(), Some(1), "{off:?}");
    assert!(
        String::from_utf8_lossy(&off.stderr).contains(r#"\"dispatch\": true"#),
        "{off:?}"
    );
    world.grant(true);
    let home = std::env::var("HOME").unwrap();
    let own = PathBuf::from(home).join(".claude");
    for config in [None, Some(own.as_path()), Some(Path::new("relative"))] {
        let refused = world.langspan_in(&run, &[], config);
        assert_eq!(refused.status.code(), Some(1), "{config:?}: {refused:?}");
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(said.contains("CLAUDE_CONFIG_DIR"), "{said}");
    }
    assert!(world.agents(0).is_empty(), "nothing started");
    assert!(world.records().is_empty());
}

#[test]
fn codex_dispatch_checks_its_sign_in_and_sandbox_before_starting_its_own_host() {
    let world = World::new("codex", "exit");
    world.grant(true);
    world.issues(&[(1, &["model: opus"])]);
    let queue = world.queue("1 -\n");
    let run = [
        "dispatch",
        "run",
        "--once",
        "--json",
        "--queue",
        queue.to_str().unwrap(),
        "--host",
        "codex",
        "--model",
        "test-openai-model",
    ];
    let failed = world.langspan(&run, &[]);
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("codex"),
        "{failed:?}"
    );

    let executable = world.base.join("bin/codex");
    let stub = r#"#!/bin/sh
case "$1" in
  login) test -f "$CODEX_HOME/signed-in"; exit $? ;;
  sandbox) test -f "$CODEX_HOME/sandbox-ready"; exit $? ;;
  exec) ;;
  *) exit 100 ;;
esac
"#;
    let worker = CLAUDE
        .replace("$CLAUDE_CONFIG_DIR", "$CODEX_HOME")
        .replace("claude-starts", "codex-starts");
    fs::write(&executable, format!("{stub}\n{worker}")).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let dir = world.base.join("agents");
    let home = std::env::var("HOME").unwrap();
    let own_codex = PathBuf::from(home).join(".codex");
    for bad_home in [None, Some(Path::new("relative")), Some(own_codex.as_path())] {
        let refused = world.langspan_in(&run, &[], bad_home);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("CODEX_HOME"));
    }
    for (ready, message) in [(None, "CODEX_HOME"), (Some("signed-in"), "sandbox")] {
        if let Some(ready) = ready {
            fs::write(dir.join(ready), "").unwrap();
        }
        let refused = world.langspan(&run, &[]);
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains(message),
            "{refused:?}"
        );
    }
    assert!(
        !world.base.join("record/claude-starts").exists(),
        "missing sign-in or sandbox must produce zero starts on another provider"
    );
    assert!(world.agents(0).is_empty());
    assert!(world.records().is_empty());
    fs::write(dir.join("sandbox-ready"), "").unwrap();
    let output = world.langspan(&run, &[]);
    assert!(output.status.success(), "{output:?}");
    let agent = world.agents(1).pop().unwrap().1;
    let args = fs::read_to_string(agent.join("args")).unwrap();
    assert_eq!(
        fs::read_to_string(agent.join("config")).unwrap(),
        dir.to_str().unwrap()
    );
    assert!(args.starts_with("exec\n"), "{args}");
    assert!(
        args.contains("model_provider=\"openai\"")
            && args.contains("features.network_proxy=true")
            && args.contains("features.hooks=true")
            && args.contains("domains={}")
            && args.contains("unix_sockets={"),
        "{args}"
    );
    assert!(
        args.contains("test-openai-model") && !args.contains("opus"),
        "{args}"
    );
    assert!(
        !world.base.join("record/claude-starts").exists(),
        "Codex queue must never start Claude Code"
    );
    assert_eq!(world.records()[0]["host"], "codex");
    let retry = world.langspan(&run, &["--strong-model", "test-strong-model"]);
    assert!(retry.status.success(), "{retry:?}");
    let records = world.records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["host"], "codex");
    assert_eq!(records[1]["model"], "test-strong-model");
    assert_eq!(records[1]["attempt"], 2);
    assert!(!world.base.join("record/claude-starts").exists());
}

#[test]
fn codex_dispatch_on_linked_shared_checkout_preserves_queue_parked_limits_and_commit_ownership() {
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let base = PathBuf::from(format!("/tmp/lsdp-codex-wt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    for dir in ["primary", "bin", "record", "agents", "fakehome/.codex"] {
        fs::create_dir_all(base.join(dir)).unwrap();
    }
    support::private_dir(&base.join("state"));
    let base = fs::canonicalize(base).unwrap();
    let _cleanup = Cleanup(base.clone());
    let primary = base.join("primary");
    let linked = base.join("linked");
    let linked_alias = base.join("linked-alias");
    let remote = base.join("remote.git");
    let state = base.join("state");
    let agents = base.join("agents");

    support::git(
        &base,
        &["init", "-q", "--bare", "-b", "trunk", "remote.git"],
    );
    support::git(&primary, &["init", "-q", "-b", "main"]);
    support::git(&primary, &["config", "--local", "user.name", "Owner"]);
    support::git(
        &primary,
        &["config", "--local", "user.email", "owner@example.invalid"],
    );
    fs::create_dir_all(primary.join(".langspan")).unwrap();
    let land = json!({"version": 1, "onto": "trunk", "remote": "origin", "gate": ["true"]});
    fs::write(primary.join(".langspan/land.json"), land.to_string()).unwrap();
    let mix = r#"{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "wip": {"per_area": 1}}"#;
    fs::write(primary.join(".langspan/work-mix.json"), mix).unwrap();
    fs::write(primary.join(".langspan/dispatch.md"), TEMPLATE).unwrap();
    fs::write(primary.join("shared.txt"), "line 1\nline 2\nline 3\n").unwrap();
    support::git(&primary, &["add", "."]);
    support::git(&primary, &["commit", "-qm", "init"]);
    let url = "https://github.com/o/r";
    support::git(&primary, &["remote", "add", "origin", url]);
    let rewrite = format!("url.{}.insteadOf", remote.display());
    support::git(&primary, &["config", &rewrite, url]);
    support::git(&primary, &["push", "-q", "origin", "main:trunk"]);
    // Real linked shared checkout (git worktree), plus a symlink alias to test resolved-path CWD.
    support::git(
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "trunk",
            linked.to_str().unwrap(),
            "origin/trunk",
        ],
    );
    std::os::unix::fs::symlink(&linked, &linked_alias).unwrap();

    let codex_stub = r#"#!/bin/sh
case "$1" in
  login)
    test -f "$CODEX_HOME/signed-in"
    exit $?
    ;;
  sandbox)
    for arg in "$@"; do printf '%s\n' "$arg"; done > "$DISPATCH_TEST_RECORD/sandbox-args"
    test -f "$CODEX_HOME/sandbox-ready" || exit 1
    while [ $# -gt 0 ]; do
      if [ "$1" = "--" ]; then
        shift
        break
      fi
      shift
    done
    exec "$@"
    ;;
  exec)
    printf '%s\n' "$$" >> "$DISPATCH_TEST_RECORD/codex-starts"
    out="$DISPATCH_TEST_RECORD/agent-$$"
    mkdir -p "$out"
    for arg in "$@"; do printf '%s\n' "$arg"; done > "$out/args"
    pwd -P > "$out/cwd"
    printf '%s' "$CODEX_HOME" > "$out/config"
    printf '%s|%s|%s' "${OPENAI_API_KEY:-}" "${CLAUDE_CONFIG_DIR:-}" "${GH_TOKEN:-}" > "$out/stripped"
    cat > "$out/prompt"
    echo "done"
    ;;
  *) exit 100 ;;
esac
"#;
    for (name, text) in [("gh", GH), ("claude", CLAUDE), ("codex", codex_stub)] {
        let path = base.join("bin").join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let _daemon = support::coordinator(&state);
    let run_cli = |words: &[&str], codex_home: Option<&Path>| -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .current_dir(&linked)
            .env("HOME", base.join("fakehome"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", base.join("bin").display()),
            )
            .env("DISPATCH_TEST_RECORD", base.join("record"))
            .env("DISPATCH_TEST_MODE", "exit")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            // Present valid Claude Code sign-in and API tokens to prove Codex
            // never falls back to Claude Code and strips ambient credentials.
            .env("CLAUDE_CONFIG_DIR", &agents)
            .env("OPENAI_API_KEY", "should-be-stripped")
            .env("GH_TOKEN", "should-be-stripped")
            .env_remove("CODEX_HOME")
            .env_remove("CURSOR_HOME")
            .arg("--state-dir")
            .arg(&state)
            .args(words)
            .stdin(Stdio::null());
        if let Some(dir) = codex_home {
            command.env("CODEX_HOME", dir);
        }
        command.output().unwrap()
    };

    let added = run_cli(
        &[
            "workspace",
            "add",
            "shared",
            linked.to_str().unwrap(),
            "--request-id",
            "w1",
        ],
        Some(&agents),
    );
    assert!(added.status.success(), "{added:?}");

    let mut cfg = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(state.join("config.json"))
        .unwrap();
    cfg.write_all(json!({"dispatch": true}).to_string().as_bytes())
        .unwrap();

    let issues = json!([
        {"number": 1, "title": "Parked issue", "labels": []},
        {"number": 2, "title": "Retry after earlier Claude attempt", "labels": [{"name": "model: opus"}]},
        {"number": 3, "title": "Fix failed promotion on trunk", "labels": [{"name": "bug"}, {"name": "P1"}]},
        {"number": 4, "title": "Follow-up after #2", "labels": []}
    ]);
    fs::write(base.join("record/issues.json"), issues.to_string()).unwrap();
    let queue = base.join("queue.tsv");
    fs::write(&queue, "1 -\n2 -\n3 -\n4 2\n").unwrap();
    let parked = base.join("parked.tsv");
    fs::write(&parked, "1 -\n").unwrap();

    // Symlink to ~/.codex must be refused, with zero starts on Claude Code.
    let link_to_own = base.join("link-to-own-codex");
    std::os::unix::fs::symlink(base.join("fakehome/.codex"), &link_to_own).unwrap();
    let base_args = [
        "dispatch",
        "run",
        "--once",
        "--root",
        linked_alias.to_str().unwrap(),
        "--queue",
        queue.to_str().unwrap(),
        "--parked",
        parked.to_str().unwrap(),
        "--host",
        "codex",
        "--model",
        "test-openai-model",
        "--strong-model",
        "test-strong-model",
        "--max",
        "1",
    ];
    let symlink_refused = run_cli(&base_args, Some(&link_to_own));
    assert!(!symlink_refused.status.success());
    assert!(
        String::from_utf8_lossy(&symlink_refused.stderr).contains("CODEX_HOME"),
        "{symlink_refused:?}"
    );
    // Missing sign-in and unavailable sandbox both leave issues pending and start zero Claude agents.
    for (flag, expected_msg) in [(None, "CODEX_HOME"), (Some("signed-in"), "sandbox")] {
        if let Some(file) = flag {
            fs::write(agents.join(file), "").unwrap();
        }
        let refused = run_cli(&base_args, Some(&agents));
        assert!(!refused.status.success(), "{refused:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains(expected_msg),
            "{refused:?}"
        );
    }
    assert!(!base.join("record/claude-starts").exists());
    assert!(!base.join("record/codex-starts").exists());
    assert!(!state.join("dispatch/started.jsonl").exists());

    // Enable the sandbox and seed an earlier Claude Code attempt for #2.
    fs::write(agents.join("sandbox-ready"), "").unwrap();
    let dispatch_dir = state.join("dispatch");
    if !dispatch_dir.exists() {
        support::private_dir(&dispatch_dir);
    }
    let prev_log = dispatch_dir.join("2-1-100.log");
    fs::write(&prev_log, "earlier claude attempt\n").unwrap();
    let mut started_file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(dispatch_dir.join("started.jsonl"))
        .unwrap();
    writeln!(
        started_file,
        "{}",
        json!({
            "host": "claude-code",
            "issue": 2,
            "attempt": 1,
            "model": "sonnet",
            "at_ms": 100,
            "log": prev_log.to_str().unwrap()
        })
    )
    .unwrap();
    drop(started_file);

    // Dry run reports host and strong model for the retry without starting anything.
    let dry = run_cli(
        &[
            "dispatch",
            "run",
            "--dry-run",
            "--root",
            linked_alias.to_str().unwrap(),
            "--queue",
            queue.to_str().unwrap(),
            "--parked",
            parked.to_str().unwrap(),
            "--host",
            "codex",
            "--model",
            "test-openai-model",
            "--strong-model",
            "test-strong-model",
            "--max",
            "1",
        ],
        Some(&agents),
    );
    assert!(dry.status.success(), "{dry:?}");
    let dry_out = String::from_utf8_lossy(&dry.stdout);
    assert!(
        dry_out.contains("Skipped #1: parked")
            && dry_out
                .contains("Would start #2 (test-strong-model, effort high, attempt 2) on codex"),
        "{dry_out}"
    );

    // Pass 1 (human output, --max 1): retries #2 on Codex with strong model; #1 parked; #3 waits on concurrency limit.
    let pass1 = run_cli(&base_args, Some(&agents));
    assert!(pass1.status.success(), "{pass1:?}");
    let pass1_out = String::from_utf8_lossy(&pass1.stdout);
    assert!(
        pass1_out.contains("Started #2 (codex test-strong-model, attempt 2,"),
        "{pass1_out}"
    );
    assert!(
        !pass1_out.contains("#3"),
        "concurrency limit --max 1 held: {pass1_out}"
    );

    // Verify sandbox probe and worker received canonical linked root, BOTH git-dir and git-common-dir,
    // empty domain allowlist, allowed unix sockets, hooks enabled, and zero forbidden flags.
    let common_git = primary.join(".git").canonicalize().unwrap();
    let worktree_git = common_git.join("worktrees/linked").canonicalize().unwrap();
    let sandbox_args = fs::read_to_string(base.join("record/sandbox-args")).unwrap();
    for required in [
        format!("-C\n{}\n", linked.display()),
        "extends=\":workspace\"".to_owned(),
        format!("\"{}\"=\"write\"", common_git.display()),
        format!("\"{}\"=\"write\"", worktree_git.display()),
        "network={enabled=true,domains={},unix_sockets={".to_owned(),
        "features.hooks=true".to_owned(),
        "approval_policy=\"never\"".to_owned(),
    ] {
        assert!(
            sandbox_args.contains(&required),
            "sandbox args missing {required}:\n{sandbox_args}"
        );
    }
    // Probe left no temporary files in either Git directory.
    for git_dir in [&common_git, &worktree_git] {
        let leftover: Vec<_> = fs::read_dir(git_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("langspan-dispatch.")
            })
            .collect();
        assert!(
            leftover.is_empty(),
            "leftover probe files in {git_dir:?}: {leftover:?}"
        );
    }

    let list_agents = || -> Vec<PathBuf> {
        fs::read_dir(base.join("record"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("agent-")
            })
            .collect()
    };
    support::wait_until("codex retry worker record", Duration::from_secs(30), || {
        !list_agents().is_empty()
    });
    let agent_dirs = list_agents();
    assert_eq!(agent_dirs.len(), 1, "{agent_dirs:?}");
    let retry_dir = &agent_dirs[0];
    support::wait_until("codex retry worker prompt", Duration::from_secs(30), || {
        fs::read_to_string(retry_dir.join("prompt")).is_ok_and(|p| p.contains('\n'))
    });
    let retry_args = fs::read_to_string(retry_dir.join("args")).unwrap();
    assert_eq!(
        fs::read_to_string(retry_dir.join("cwd")).unwrap().trim(),
        linked.to_str().unwrap(),
        "symlink --root must resolve to canonical checkout path for Codex hook trust"
    );
    assert_eq!(
        fs::read_to_string(retry_dir.join("stripped")).unwrap(),
        "||",
        "ambient OPENAI_API_KEY, CLAUDE_CONFIG_DIR and GH_TOKEN must be stripped"
    );
    assert!(
        retry_args.contains("--strict-config\n--model\ntest-strong-model\n")
            && retry_args.contains("model_reasoning_effort=\"high\""),
        "{retry_args}"
    );
    for forbidden in [
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "--approve-for-me",
        "--add-dir",
        "--trust",
        "--full-auto",
    ] {
        assert!(
            !retry_args.contains(forbidden),
            "{forbidden} in {retry_args}"
        );
    }
    let retry_prompt = fs::read_to_string(retry_dir.join("prompt")).unwrap();
    assert!(
        retry_prompt.contains("Session 2; read")
            && retry_prompt.contains(prev_log.to_str().unwrap()),
        "{retry_prompt}"
    );

    // Exercise commit ownership (`langspan commit --mine`) inside the linked shared checkout:
    // a peer edits shared.txt line 1 (left uncommitted); Codex edits shared.txt line 3 and commits only its own hunk.
    let run_hook = |host: &str, event: Value| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_HOST_PID", "") // No host ancestor (#1145).
            .args(["hook", host, "--state-dir"])
            .arg(&state)
            .args(["--workspace", "shared", "--root"])
            .arg(&linked)
            // The largest budget the hook allows: the default 1.5 s runs
            // out on a loaded machine before the hook reaches the daemon.
            .args(["--budget-ms", "4000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    };
    run_hook(
        "claude-code",
        json!({"hook_event_name": "SessionStart", "session_id": "peer", "cwd": linked, "source": "startup", "transcript_path": "/dev/null"}),
    );
    run_hook(
        "claude-code",
        json!({
            "hook_event_name": "PreToolUse", "session_id": "peer", "cwd": linked,
            "tool_name": "Edit", "tool_use_id": "peer-e1",
            "tool_input": {"file_path": linked.join("shared.txt"), "old_string": "line 1", "new_string": "line 1 peer"}
        }),
    );
    fs::write(linked.join("shared.txt"), "line 1 peer\nline 2\nline 3\n").unwrap();
    run_hook(
        "claude-code",
        json!({
            "hook_event_name": "PostToolUse", "session_id": "peer", "cwd": linked,
            "tool_name": "Edit", "tool_use_id": "peer-e1",
            "tool_input": {"file_path": linked.join("shared.txt"), "old_string": "line 1", "new_string": "line 1 peer"},
            "tool_response": {"filePath": linked.join("shared.txt")}
        }),
    );

    // Codex session registers and applies its own patch in the linked shared checkout.
    run_hook(
        "codex",
        json!({"hook_event_name": "SessionStart", "session_id": "worker2", "cwd": linked, "source": "startup", "transcript_path": null}),
    );
    let patch = "*** Begin Patch\n*** Add File: fix.txt\n+fixed by codex\n*** End Patch";
    run_hook(
        "codex",
        json!({
            "hook_event_name": "PreToolUse", "session_id": "worker2", "turn_id": "t1",
            "transcript_path": null, "cwd": linked, "model": "test-strong-model",
            "permission_mode": "default", "tool_name": "apply_patch", "tool_use_id": "c-p1",
            "tool_input": {"command": patch}
        }),
    );
    fs::write(linked.join("fix.txt"), "fixed by codex\n").unwrap();
    run_hook(
        "codex",
        json!({
            "hook_event_name": "PostToolUse", "session_id": "worker2", "turn_id": "t1",
            "transcript_path": null, "cwd": linked, "model": "test-strong-model",
            "permission_mode": "default", "tool_name": "apply_patch", "tool_use_id": "c-p1",
            "tool_input": {"command": patch},
            "tool_response": "Success. Updated the following files:\nA fix.txt\n"
        }),
    );
    let committed = run_cli(
        &[
            "commit",
            "--mine",
            "--session",
            "codex.worker2",
            "--root",
            linked.to_str().unwrap(),
            "-m",
            "fix: resolve #2\n\nFixes #2",
        ],
        Some(&agents),
    );
    assert!(committed.status.success(), "{committed:?}");
    let head_files = Command::new("git")
        .current_dir(&linked)
        .args(["show", "--name-only", "--format=", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&head_files.stdout).trim(),
        "fix.txt",
        "commit --mine in linked shared checkout must commit only Codex's own file"
    );
    assert_eq!(
        fs::read_to_string(linked.join("shared.txt")).unwrap(),
        "line 1 peer\nline 2\nline 3\n",
        "peer's uncommitted work must stay untouched"
    );
    support::git(&linked, &["push", "-q", "origin", "trunk"]);

    // Pass 2 (--json, --max 2): #2 is landed, so #3 (failed-promotion fix) and #4 (needs #2) both start on Codex.
    let pass2 = run_cli(
        &[
            "dispatch",
            "run",
            "--once",
            "--json",
            "--root",
            linked_alias.to_str().unwrap(),
            "--queue",
            queue.to_str().unwrap(),
            "--parked",
            parked.to_str().unwrap(),
            "--host",
            "codex",
            "--model",
            "test-openai-model",
            "--strong-model",
            "test-strong-model",
            "--max",
            "2",
        ],
        Some(&agents),
    );
    assert!(pass2.status.success(), "{pass2:?}");
    let pass2_json: Value = serde_json::from_slice(&pass2.stdout).unwrap();
    assert_eq!(skipped(&pass2_json, 1), "parked");
    assert_eq!(
        skipped(&pass2_json, 2),
        "landed; waits for the issue to close"
    );
    assert_eq!(started(&pass2_json), [3, 4], "{pass2_json}");
    let started_list = pass2_json["started"].as_array().unwrap();
    assert_eq!(started_list[0]["host"], "codex");
    assert_eq!(started_list[0]["model"], "test-strong-model");
    assert_eq!(started_list[1]["host"], "codex");
    assert_eq!(started_list[1]["model"], "test-openai-model");
    support::wait_until("pass2 codex workers", Duration::from_secs(30), || {
        list_agents().len() >= 3
    });
    assert!(
        !base.join("record/claude-starts").exists(),
        "zero Claude Code starts across initial, retry, and promotion-fix attempts"
    );
}

#[test]
fn cursor_dispatch_selects_cursor_agent_and_starts_only_a_signed_in_config() {
    let world = World::new("cursor", "exit");
    let executable = world.base.join("bin/cursor-agent");
    let stub = r#"#!/bin/sh
case "$1" in
  status)
    if [ -f "$HOME/signed-in" ]; then
      printf 'Logged in\n'
    else
      printf 'Not logged in\n'
    fi
    exit 0
    ;;
esac
out="$DISPATCH_TEST_RECORD/agent-$$"
mkdir -p "$out"
for arg in "$@"; do printf '%s\n' "$arg"; done > "$out/args"
printf '%s' "$HOME" > "$out/config"
last=
for arg in "$@"; do last=$arg; done
printf '%s\n' "$last" > "$out/prompt"
if [ "$DISPATCH_TEST_MODE" = hold ]; then while :; do sleep 1; done; fi
echo done
"#;
    fs::write(&executable, stub).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    world.issues(&[(1, &[])]);
    let queue = world.queue("1 -\n");
    let run = [
        "dispatch",
        "run",
        "--once",
        "--queue",
        queue.to_str().unwrap(),
        "--host",
        "cursor",
        "--model",
        "test-cursor-model",
    ];
    let dry = world.langspan(
        &[
            "dispatch",
            "run",
            "--dry-run",
            "--queue",
            queue.to_str().unwrap(),
            "--host",
            "cursor",
            "--model",
            "test-cursor-model",
        ],
        &[],
    );
    assert!(dry.status.success(), "{dry:?}");
    let said = String::from_utf8_lossy(&dry.stdout);
    assert!(
        said.contains(
            "Would start #1 (test-cursor-model, effort medium, attempt 1) on cursor-agent"
        ),
        "{said}"
    );

    world.grant(true);
    let refused = world.langspan(&run, &[]);
    assert!(!refused.status.success(), "{refused:?}");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(said.contains("CURSOR_HOME"), "{said}");
    assert!(world.agents(0).is_empty());
    assert!(world.records().is_empty());

    fs::write(world.base.join("agents/signed-in"), "").unwrap();
    let output = world.langspan(&run, &[]);
    assert!(output.status.success(), "{output:?}");
    let agent = world.agents(1).pop().unwrap().1;
    let args = fs::read_to_string(agent.join("args")).unwrap();
    assert!(args.starts_with("-p\n"), "{args}");
    assert!(
        args.contains("--output-format\ntext\n--model\ntest-cursor-model\n"),
        "{args}"
    );
    assert!(args.contains("Resolve issue #1"), "{args}");
    for flag in ["--force", "--yolo", "--trust", "--approve-mcps"] {
        assert!(!args.contains(flag), "{flag} in {args}");
    }
    assert_eq!(
        fs::read_to_string(agent.join("config")).unwrap(),
        world.base.join("agents").to_str().unwrap()
    );
    assert_eq!(world.records()[0]["host"], "cursor");
    assert_eq!(world.records()[0]["model"], "test-cursor-model");
}

#[test]
fn a_feature_heavy_queue_starts_the_committed_work_mix() {
    let world = World::new("reserved", "hold");
    let root = world.root();
    let policy = json!({"version": 1, "mix": {"feature": 20, "bug": 40, "enabler": 40}});
    fs::write(root.join(".langspan/work-mix.json"), policy.to_string()).unwrap();
    support::git(&root, &["commit", "-qam", "Set the work mix"]);
    support::git(&root, &["push", "-q", "origin", "trunk"]);
    world.grant(true);
    world.issues(&[
        (1, &[]),
        (2, &[]),
        (3, &[]),
        (4, &[]),
        (5, &["bug"]),
        (6, &["bug"]),
        (7, &["type: enabler"]),
    ]);
    let pass = world.pass(&world.queue("1\n2\n3\n4\n5\n6\n7"), &["--max", "4"]);
    assert_eq!(started(&pass), [1, 5, 6, 7]);
}

#[test]
fn a_pass_starts_the_queue_in_order_with_a_fixed_command_line_and_no_bypass() {
    let world = World::new("start", "hold");
    world.grant(true);
    world.issues(&[
        (1, &["area: A"]),
        (2, &["area: A"]),
        (3, &["bug"]),
        (4, &[]),
        (5, &["blocked"]),
    ]);
    let queue = world.queue("# order\n1 -\n2 -\n5 -\n3 -\n4 1\n");
    let first = world.pass(&queue, &["--max", "3"]);
    assert_eq!(started(&first), [1, 3], "{first}");
    assert!(skipped(&first, 2).contains("area: A"), "{first}");
    assert_eq!(skipped(&first, 5), "labeled blocked");
    assert_eq!(skipped(&first, 4), "waits for #1");
    let agents = world.agents(2);
    assert_eq!(agents.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [1, 3]);
    let (_, one) = &agents[0];
    let args = fs::read_to_string(one.join("args")).unwrap();
    let want = "-p\n--model\nsonnet\n--effort\nmedium\n--setting-sources\nproject,local\n";
    assert_eq!(args, want, "exactly this, and no permission-skipping flag");
    let cwd = fs::read_to_string(one.join("cwd")).unwrap();
    assert_eq!(cwd.trim(), world.root().to_str().unwrap());
    let config = fs::read_to_string(one.join("config")).unwrap();
    assert_eq!(
        config,
        world.base.join("agents").to_str().unwrap(),
        "its own sign-in"
    );
    let prompt = fs::read_to_string(one.join("prompt")).unwrap();
    assert_eq!(
        prompt, "Resolve issue #1 in o/r.\n",
        "no retry part on a first attempt"
    );
    let status = world.langspan(&["dispatch", "status", "--json"], &[]);
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["on"], true);
    assert_eq!(status["running"].as_array().unwrap().len(), 2);

    // The agents still run: nothing more starts, and nothing starts twice.
    let second = world.pass(&queue, &["--max", "3"]);
    assert_eq!(started(&second), Vec::<u64>::new());
    assert_eq!(skipped(&second, 1), "an agent is working on it");

    // #1's agent ends and a commit on the integration branch fixes it.
    let one_pid = world.records()[0]["process"]["pid"].as_u64().unwrap();
    kill(one_pid);
    fs::write(world.root().join("one.txt"), "1\n").unwrap();
    support::git(&world.root(), &["add", "one.txt"]);
    support::git(&world.root(), &["commit", "-qm", "feat: one\n\nFixes #1"]);
    support::git(&world.root(), &["push", "-q", "origin", "trunk"]);
    let third = world.pass(&queue, &["--max", "3"]);
    assert_eq!(skipped(&third, 1), "landed; waits for the issue to close");
    assert_eq!(started(&third), [2, 4], "#1 landed, so #4's need is met");
    assert_eq!(world.records().len(), 4);

    // A second loop for the same state directory is refused while one runs.
    let queue_arg = queue.to_str().unwrap();
    let mut looping = support::Owned::spawn(
        Command::new(env!("CARGO_BIN_EXE_langspan"))
            .current_dir(world.root())
            .env("LANGSPAN_AUTOSTART", "off")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", world.base.join("bin").display()),
            )
            .env("DISPATCH_TEST_RECORD", world.base.join("record"))
            .env("CLAUDE_CONFIG_DIR", world.base.join("agents"))
            .arg("--state-dir")
            .arg(world.state())
            .args([
                "dispatch",
                "run",
                "--every-s",
                "3600",
                "--max",
                "3",
                "--queue",
                queue_arg,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    let lock = world.state().join("dispatch/loop.lock");
    let pid = looping.id().to_string();
    support::wait_until("the loop's lock", Duration::from_secs(60), || {
        fs::read_to_string(&lock).is_ok_and(|text| text == pid)
    });
    let refused = world.langspan(&["dispatch", "run", "--once", "--queue", queue_arg], &[]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(
        said.contains("another dispatch loop runs") && said.contains(&pid),
        "{said}"
    );
    looping.stop();
}

#[test]
fn a_retry_runs_on_the_strong_model_with_the_retry_part_of_the_prompt() {
    let world = World::new("retry", "exit");
    world.grant(true);
    world.issues(&[(5, &[])]);
    let queue = world.queue("5 -\n");
    assert_eq!(started(&world.pass(&queue, &[])), [5]);
    let first = world.records()[0].clone();
    if let Some(pid) = first["process"]["pid"].as_u64() {
        support::process_gone(pid as i32);
    }
    let log = first["log"].as_str().unwrap();
    support::wait_until("the first log", Duration::from_secs(30), || {
        fs::read_to_string(log).is_ok_and(|text| text == "done\n")
    });
    let second = world.pass(&queue, &["--model", "m1", "--strong-model", "m2"]);
    assert_eq!(started(&second), [5]);
    let agents = world.agents(2);
    let retry = agents.iter().find(|(_, path)| {
        fs::read_to_string(path.join("args")).is_ok_and(|args| args.contains("m2"))
    });
    let (_, retry) = retry.expect("an agent on the strong model");
    let args = fs::read_to_string(retry.join("args")).unwrap();
    assert!(
        args.starts_with("-p\n--model\nm2\n--effort\nhigh\n"),
        "{args}"
    );
    let prompt = fs::read_to_string(retry.join("prompt")).unwrap();
    assert_eq!(
        prompt,
        format!("Resolve issue #5 in o/r.\nSession 2; read {log} first.\n")
    );
    let attempts: Vec<u64> = world
        .records()
        .iter()
        .map(|r| r["attempt"].as_u64().unwrap())
        .collect();
    assert_eq!(attempts, [1, 2]);
}

#[test]
fn a_headless_session_started_elsewhere_holds_its_slot_and_its_issue() {
    let world = World::new("elsewhere", "hold");
    world.grant(true);
    world.issues(&[(7, &[]), (8, &[]), (9, &[])]);
    // A host's hooks, as Claude Code runs them under `claude -p`.
    let hook = |event: Value| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("CLAUDE_CODE_SESSION_ATTENDED", "0")
            .env("LANGSPAN_TEST_HOST_PID", "") // No host ancestor (#1145).
            .args(["hook", "claude-code", "--state-dir"])
            .arg(world.state())
            .args(["--workspace", "demo", "--root"])
            .arg(world.root())
            // The largest budget the hook allows: the default 1.5 s runs
            // out on a loaded machine before the hook reaches the daemon.
            .args(["--budget-ms", "4000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(event.to_string().as_bytes()).unwrap();
        drop(stdin);
        assert!(child.wait().unwrap().success());
    };
    let root = world.root();
    hook(
        json!({"hook_event_name": "SessionStart", "session_id": "other", "cwd": root,
        "source": "startup", "transcript_path": "/dev/null"}),
    );
    hook(
        json!({"hook_event_name": "UserPromptSubmit", "session_id": "other", "cwd": root,
        "transcript_path": "/dev/null", "prompt": "Resolve issue #7 in o/r."}),
    );
    let mut other = support::Owned::spawn(Command::new("sleep").arg("600"));
    let pid = other.id().to_string();
    let words = [
        "session",
        "attach-pid",
        "claude-code.other",
        &pid,
        "--request-id",
        "a1",
    ];
    let attach = world.langspan(&words, &[]);
    assert!(attach.status.success(), "{attach:?}");
    let queue = world.queue("7 -\n8 -\n9 -\n");
    let pass = world.pass(&queue, &["--max", "2"]);
    assert_eq!(pass["working"], 1, "{pass}");
    assert_eq!(skipped(&pass, 7), "an agent is working on it");
    assert_eq!(started(&pass), [8], "one slot was free");
    other.stop();
    support::process_gone(pid.parse().unwrap());
    let pass = world.pass(&queue, &["--max", "2"]);
    assert_eq!(
        started(&pass),
        [7],
        "its process ended, so its slot and issue are free"
    );
}

#[test]
fn a_dry_run_changes_nothing_and_a_bypass_setting_is_refused() {
    let world = World::new("dry", "hold");
    world.issues(&[
        (1, &[]),
        (5, &["P1"]),
        (6, &["P1"]),
        (7, &["roadmap"]),
        (8, &[]),
    ]);
    let queue = world.queue("1 -");
    let parked = world.base.join("parked.tsv");
    fs::write(&parked, "6\n").unwrap();
    let words = [
        "dispatch",
        "run",
        "--dry-run",
        "--queue",
        queue.to_str().unwrap(),
    ];
    let extra = [
        "--refill",
        "2",
        "--max",
        "8",
        "--parked",
        parked.to_str().unwrap(),
    ];
    let dry = world.langspan_in(&words, &extra, None);
    assert!(
        dry.status.success(),
        "dispatch off and no sign-in: a dry run still answers {dry:?}"
    );
    let said = String::from_utf8_lossy(&dry.stdout);
    assert!(
        said.contains("Would start #1 (sonnet, effort medium, attempt 1)"),
        "{said}"
    );
    assert!(
        said.contains("Would queue #5") && said.contains("Would queue #7"),
        "{said}"
    );
    assert!(!said.contains("#6") && !said.contains("#8"), "{said}");
    assert_eq!(
        fs::read_to_string(&queue).unwrap(),
        "1 -",
        "the queue is unchanged"
    );
    assert!(world.agents(0).is_empty() && world.records().is_empty());

    world.grant(true);
    let mut once = words.to_vec();
    once[2] = "--once";
    let ran = world.langspan(&once, &extra);
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(
        fs::read_to_string(&queue).unwrap(),
        "1 -\n5 -\n7 -\n",
        "refilled"
    );

    fs::create_dir_all(world.root().join(".claude")).unwrap();
    let bypass = json!({"permissions": {"defaultMode": "bypassPermissions"}});
    fs::write(
        world.root().join(".claude/settings.local.json"),
        bypass.to_string(),
    )
    .unwrap();
    let refused = world.langspan(&words, &[]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(
        said.contains("settings.local.json") && said.contains("bypassPermissions"),
        "{said}"
    );
}

// Process and file behavior: the parked file is read again on every pass.
#[test]
fn an_issue_parked_between_two_passes_does_not_start() {
    let world = World::new("parked", "hold");
    world.grant(true);
    world.issues(&[(1, &[])]);
    let queue = world.queue("1 -\n2 -\n");
    let parked = world.base.join("parked.tsv");
    fs::write(&parked, "9\n").unwrap();
    let extra = ["--max", "5", "--parked", parked.to_str().unwrap()];
    assert_eq!(started(&world.pass(&queue, &extra)), [1]);

    world.issues(&[(1, &[]), (2, &[])]);
    fs::write(&parked, "2\n").unwrap();
    let pass = world.pass(&queue, &extra);
    assert!(started(&pass).is_empty(), "{pass}");
    assert_eq!(skipped(&pass, 2), "parked");

    fs::write(&parked, "9\n").unwrap();
    assert_eq!(started(&world.pass(&queue, &extra)), [2], "unparked");
}

#[test]
fn worker_commit_policy_cli_enforces_owner_only_boundary_and_live_revocation() {
    use std::os::unix::fs::symlink;

    let world = World::new("wcp-cli", "exit");
    world.grant(true);
    let root = world.root();
    let root_str = root.to_str().unwrap();

    // Off by default: status reports 0 grants and allowed=false.
    let status = world.langspan(&["dispatch", "worker-commit", "status", "--json"], &[]);
    assert!(status.status.success(), "{status:?}");
    let body: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(body["grants"], json!([]));

    let check_off = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "status",
            "--root",
            root_str,
            "--branch",
            "trunk",
            "--json",
        ],
        &[],
    );
    assert!(check_off.status.success(), "{check_off:?}");
    let body: Value = serde_json::from_slice(&check_off.stdout).unwrap();
    assert_eq!(body["allowed"], false);

    // Rejects relative paths, symlinks, detached/non-local refs, and overlapping state dir.
    let rel = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            "relative/path",
            "--branch",
            "trunk",
        ],
        &[],
    );
    assert!(!rel.status.success());

    let root_link = world.base.join("root-link");
    symlink(&root, &root_link).unwrap();
    let sym = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            root_link.to_str().unwrap(),
            "--branch",
            "trunk",
        ],
        &[],
    );
    assert!(!sym.status.success());

    for bad_branch in [
        "HEAD",
        "refs/remotes/origin/trunk",
        "refs/tags/v1",
        "another-branch",
    ] {
        let bad = world.langspan(
            &[
                "dispatch",
                "worker-commit",
                "enable",
                "--root",
                root_str,
                "--branch",
                bad_branch,
            ],
            &[],
        );
        assert!(!bad.status.success(), "expected {bad_branch} refused");
    }

    // State dir inside checkout is refused before creating the directory.
    let inside_state = root.join("embedded-state");
    let overlap = Command::new(env!("CARGO_BIN_EXE_langspan"))
        .current_dir(&root)
        .env("LANGSPAN_AUTOSTART", "off")
        .args([
            "--state-dir",
            inside_state.to_str().unwrap(),
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            root_str,
            "--branch",
            "trunk",
        ])
        .output()
        .unwrap();
    assert!(!overlap.status.success(), "{overlap:?}");
    assert!(
        !inside_state.exists(),
        "enable must not create a state directory inside the checkout"
    );

    let unregistered = world.base.join("unregistered");
    support::git(
        &root,
        &[
            "worktree",
            "add",
            "-qb",
            "unregistered",
            unregistered.to_str().unwrap(),
        ],
    );
    let missing_workspace = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            unregistered.to_str().unwrap(),
            "--branch",
            "unregistered",
        ],
        &[],
    );
    assert!(!missing_workspace.status.success());
    assert!(
        String::from_utf8_lossy(&missing_workspace.stderr).contains("Register this worktree"),
        "{missing_workspace:?}"
    );

    // Enable for exact canonical worktree + local branch: creates 0600 policy file.
    let enabled = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "enable",
            "--root",
            root_str,
            "--branch",
            "trunk",
            "--json",
        ],
        &[],
    );
    assert!(enabled.status.success(), "{enabled:?}");
    let body: Value = serde_json::from_slice(&enabled.stdout).unwrap();
    assert_eq!(body["enabled"], true);
    assert_eq!(body["worktree_root"], root_str);
    assert_eq!(body["branch"], "refs/heads/trunk");

    let policy_path = world.state().join("worker-commit-policy.json");
    let mode = fs::symlink_metadata(&policy_path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    // Status immediately sees allowed=true for exact match and false for other branch.
    let check_on = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "status",
            "--root",
            root_str,
            "--branch",
            "trunk",
            "--json",
        ],
        &[],
    );
    assert!(check_on.status.success(), "{check_on:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&check_on.stdout).unwrap()["allowed"],
        true
    );
    let check_other = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "status",
            "--root",
            root_str,
            "--branch",
            "other",
            "--json",
        ],
        &[],
    );
    assert!(check_other.status.success(), "{check_other:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&check_other.stdout).unwrap()["allowed"],
        false
    );

    // Enrolled Codex dispatch runs the policy-boundary probe and refuses launch
    // when the sandbox cannot prove write denial in the policy directory.
    world.issues(&[(1, &[])]);
    let queue = world.queue("1 -\n");
    let codex_bin = world.base.join("bin/codex");
    let worker_body = CLAUDE
        .replace("$CLAUDE_CONFIG_DIR", "$CODEX_HOME")
        .replace("claude-starts", "codex-starts");
    let leaky_codex = format!(
        r#"#!/bin/sh
case "$1" in
  login) exit 0 ;;
  sandbox)
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "--" ]; then shift; break; fi
      shift
    done
    exec "$@"
    ;;
  exec) ;;
  *) exit 100 ;;
esac
{worker_body}
"#
    );
    fs::write(&codex_bin, leaky_codex).unwrap();
    fs::set_permissions(&codex_bin, fs::Permissions::from_mode(0o755)).unwrap();

    let run_codex = [
        "dispatch",
        "run",
        "--once",
        "--json",
        "--queue",
        queue.to_str().unwrap(),
        "--host",
        "codex",
        "--model",
        "test-openai-model",
    ];
    let blocked = world.langspan(&run_codex, &[]);
    assert!(!blocked.status.success(), "{blocked:?}");
    let stderr = String::from_utf8_lossy(&blocked.stderr);
    assert!(stderr.contains("policy directory"), "{stderr}");
    assert!(world.records().is_empty(), "blocked launch started nothing");

    // Live revocation via disable immediately returns to default un-enrolled dispatch.
    let disabled = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "disable",
            "--root",
            root_str,
            "--branch",
            "trunk",
            "--json",
        ],
        &[],
    );
    assert!(disabled.status.success(), "{disabled:?}");
    let body: Value = serde_json::from_slice(&disabled.stdout).unwrap();
    assert_eq!(body["enabled"], false);
    assert_eq!(body["removed"], true);

    let check_revoked = world.langspan(
        &[
            "dispatch",
            "worker-commit",
            "status",
            "--root",
            root_str,
            "--branch",
            "trunk",
            "--json",
        ],
        &[],
    );
    assert!(check_revoked.status.success(), "{check_revoked:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&check_revoked.stdout).unwrap()["allowed"],
        false
    );

    // With worker-commit off again, default Codex dispatch runs normally.
    let un_enrolled = world.langspan(&run_codex, &[]);
    assert!(un_enrolled.status.success(), "{un_enrolled:?}");
    assert_eq!(world.records().len(), 1);
}

/// In process: the MCP server serves exactly `TOOL_NAMES` (`tests/mcp.rs`),
/// and none of them exposes or modifies dispatch or worker-commit policy, so
/// a confined worker cannot enable or widen commit authority through MCP.
#[test]
fn no_mcp_tool_exposes_or_modifies_worker_commit_policy() {
    for name in langspan::mcp::TOOL_NAMES {
        assert!(!name.contains("dispatch"), "{name}");
        assert!(!name.contains("worker_commit"), "{name}");
        assert!(!name.contains("worker-commit"), "{name}");
    }
    assert!(langspan::mcp::compare_tool_names(["langspan_dispatch_worker_commit"]).is_err());
}
