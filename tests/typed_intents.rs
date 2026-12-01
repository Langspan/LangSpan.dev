#![cfg(unix)]
//! Typed intents (issue #33, ADR 0017) through a real daemon, the real
//! observer and indexer, a real Git repository and the real Claude Code hook:
//! a declared rename reaches the session whose file mentions the name, and
//! the renamer hears of that session; a plan on an unrelated symbol does not.
//! The process, Git and index are what is verified, so the test spawns them.

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const WAIT: Duration = Duration::from_secs(60);

const NET: &str = "pub fn upload(body: &str) -> usize {\n    body.len()\n}\n\npub fn download() -> usize {\n    0\n}\n";
const CLI: &str = "pub fn run() -> usize {\n    upload(\"x\")\n}\n";

struct World {
    base: PathBuf,
    daemon: Option<Child>,
}

impl World {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-typed-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let work = base.join("work");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/net.rs"), NET).unwrap();
        fs::write(work.join("src/cli.rs"), CLI).unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "init"]);
        let state = base.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let mut world = Self { base, daemon: None };
        world.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env("LANGSPAN_TEST_SCAN_EVERY_MS", "200")
                .args(["daemon", "--state-dir"])
                .arg(&state)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while world.cli(&["status"]).0 != 0 {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        let root = world.work();
        let added = world.cli(&[
            "workspace",
            "add",
            "app",
            root.to_str().unwrap(),
            "--request-id",
            "ws",
        ]);
        assert_eq!(added.0, 0, "{}", added.1);
        world
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn cli_full(&self, args: &[&str]) -> (i32, String, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let (code, out, _) = self.cli_full(args);
        (code, out)
    }
    fn json(&self, args: &[&str]) -> Value {
        let mut all = args.to_vec();
        all.push("--json");
        let (code, out, err) = self.cli_full(&all);
        assert_eq!(code, 0, "{out}{err}");
        serde_json::from_str::<Value>(&out).unwrap()["outcome"].clone()
    }
    /// The index covers both source files at their current content.
    fn wait_for_index(&self) {
        let deadline = Instant::now() + WAIT;
        loop {
            let outcome = self.json(&["graph", "symbol", "app", "upload"]);
            let coverage = &outcome["coverage"];
            if coverage["current_files"] == 2 && coverage["indexable_files"] == 2 {
                return;
            }
            assert!(Instant::now() < deadline, "never indexed: {outcome:#}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    fn call_hook(&self, event: &Value) -> String {
        let output = support::hook_call(
            &self.base.join("state"),
            "claude-code",
            "app",
            &self.work(),
            &[],
            event,
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout)
            .ok()
            .and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_owned)
            })
            .unwrap_or_default()
    }
    fn prompt(&self, session: &str, text: &str) -> String {
        self.call_hook(&json!({
            "session_id": session, "transcript_path": null, "cwd": self.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": text,
        }))
    }
    /// Coverage and additionalContext from one hook run.
    fn hook_run(&self, event: &Value) -> (String, String) {
        let output = support::hook_call(
            &self.base.join("state"),
            "claude-code",
            "app",
            &self.work(),
            &[],
            event,
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let coverage = diagnostic["coverage"].as_str().unwrap().to_owned();
        let context = serde_json::from_slice::<Value>(&output.stdout)
            .ok()
            .and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        (coverage, context)
    }
    /// A complete reported Claude Code write of `content` to `file`.
    /// Returns what the hooks told the session around the write (including a
    /// prior Read's briefing, which may carry a peer's declared intent).
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn writes(&self, session: &str, call: &str, file: &str, content: &str) -> String {
        let path = self.work().join(file);
        let mut told = String::new();
        if path.is_file() {
            let (coverage, context) = self.hook_run(&json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": "PostToolUse",
                "tool_name": "Read", "tool_use_id": format!("{call}-read"),
                "tool_input": {"file_path": path},
            }));
            assert_eq!(coverage, "read_recorded");
            told.push_str(&context);
        }
        let mut event = json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Write", "tool_use_id": call,
            "tool_input": {"file_path": path, "content": content},
        });
        told.push_str(&self.call_hook(&event));
        fs::write(self.work().join(file), content).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        told.push_str(&self.call_hook(&event));
        told
    }
    fn declare(&self, session: &str, id: &str, kind: &str, symbol: &str, to: Option<&str>) {
        let session = format!("claude-code.{session}");
        let mut args = vec![
            "intent",
            "set",
            &session,
            "src/net.rs",
            "--summary",
            "Plan",
            "--kind",
            kind,
            "--symbol",
            symbol,
        ];
        if let Some(to) = to {
            args.extend(["--to", to]);
        }
        args.extend(["--request-id", id]);
        let (code, out, err) = self.cli_full(&args);
        assert_eq!(code, 0, "{out}{err}");
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_declared_rename_is_told_to_the_session_whose_file_mentions_the_name_and_back() {
    let w = World::new();
    w.wait_for_index();
    w.prompt("alice", "rename upload");
    w.writes("alice", "a1", "src/net.rs", &format!("{NET}// renaming\n"));
    w.declare("alice", "i-3", "rename", "upload", Some("put_file"));
    let mut bob = w.prompt("bob", "update the command line");
    bob += &w.writes(
        "bob",
        "b1",
        "src/cli.rs",
        &format!("{CLI}// calls upload\n"),
    );
    bob += &w.prompt("bob", "continue");
    assert!(
        bob.contains(
            r#"plans to rename "upload" to "put_file"; your recent file "src/cli.rs" mentions it;"#
        ),
        "{bob}"
    );
    let alice = w.prompt("alice", "continue");
    assert!(
        alice.contains(r#"its recent file "src/cli.rs" mentions "upload", which you plan to rename to "put_file";"#),
        "{alice}"
    );
}

#[test]
fn a_plan_on_an_unrelated_symbol_in_the_same_file_says_nothing() {
    let w = World::new();
    w.wait_for_index();
    w.prompt("alice", "rename upload");
    w.writes("alice", "a1", "src/net.rs", &format!("{NET}// renaming\n"));
    w.declare("alice", "i-3", "rename", "upload", Some("put_file"));
    w.prompt("carol", "tidy downloads");
    w.writes("carol", "c1", "src/net.rs", &format!("{NET}// downloads\n"));
    w.declare("carol", "i-4", "remove", "download", None);
    // No file but net.rs mentions either name, and carol's does not mention
    // the renamed one as a call.
    for session in ["alice", "carol"] {
        let text = w.prompt(session, "continue");
        assert!(!text.contains("which you plan to"), "{session}: {text}");
        assert!(!text.contains("mentions it;"), "{session}: {text}");
    }
}

#[test]
fn a_typed_part_that_names_no_symbol_is_refused_saying_what_to_add() {
    let w = World::new();
    w.prompt("alice", "x");
    let (code, out, err) = w.cli_full(&[
        "intent",
        "set",
        "claude-code.alice",
        "src/net.rs",
        "--kind",
        "rename",
        "--request-id",
        "bad",
    ]);
    assert_ne!(code, 0, "{out}");
    assert!(
        format!("{out}{err}").contains("--kind and --symbol go together"),
        "{out}{err}"
    );
    let (code, out, err) = w.cli_full(&[
        "intent",
        "set",
        "claude-code.alice",
        "src/net.rs",
        "--kind",
        "rename",
        "--symbol",
        "upload",
        "--request-id",
        "bad2",
    ]);
    assert_ne!(code, 0, "{out}");
    assert!(
        format!("{out}{err}").contains("add --to NAME"),
        "{out}{err}"
    );
}
