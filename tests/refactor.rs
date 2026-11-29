#![cfg(unix)]
//! `langspan refactor rename` (roadmap B20, issue #36). Real coordinator,
//! observer and indexer, a real Git repository and the real hook executable
//! for the peer sessions: what is verified is the admission of the whole set
//! against other sessions, the write on disk, the line journal and the
//! index telling peers, which only the running system shows. The planning
//! rules themselves are tested in-process in `src/refactor/plan.rs`.

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command as Process,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
const WAIT: Duration = Duration::from_secs(60);

const NET: &str = "pub fn upload(path: &str) -> usize {\n    path.len()\n}\n";
const CLI: &str =
    "mod net;\n\nfn main() {\n    // upload the file\n    net::upload(\"upload\");\n}\n";
const USAGE: &str = "Run upload to send a file.\n";
const FILES: &[(&str, &str)] = &[
    ("src/net.rs", NET),
    ("src/cli.rs", CLI),
    ("docs/usage.md", USAGE),
];

struct World {
    base: PathBuf,
    daemon: Option<support::Owned>,
}

impl World {
    fn new() -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "ls-refactor-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        let work = base.join("work");
        for (path, text) in FILES {
            let full = work.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "init"]);
        let state = base.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let mut world = Self { base, daemon: None };
        world.daemon = Some(support::coordinator(&state));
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
        world.wait_for_index();
        world
    }
    fn work(&self) -> PathBuf {
        self.base.join("work")
    }
    fn state(&self) -> PathBuf {
        self.base.join("state")
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8_lossy(&output.stderr),
        )
    }
    fn wait_for_index(&self) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (_, text) = self.cli(&["graph", "symbol", "app", "upload", "--json"]);
            let coverage =
                serde_json::from_str::<Value>(&text).unwrap()["outcome"]["coverage"].clone();
            if coverage["current_files"] == 2 && coverage["indexable_files"] == 2 {
                return;
            }
            assert!(Instant::now() < deadline, "never indexed: {coverage:#}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    fn rename(&self, extra: &[&str]) -> (i32, String) {
        let mut args = vec![
            "refactor", "rename", "app", "--symbol", "upload", "--to", "put_file",
        ];
        args.extend_from_slice(extra);
        self.cli(&args)
    }
    fn file(&self, path: &str) -> String {
        fs::read_to_string(self.work().join(path)).unwrap()
    }
    /// A Claude Code hook event for `session`; the diagnostic's coverage and
    /// the reply's context.
    fn claude(&self, session: &str, event: Value) -> (String, Option<String>) {
        let mut event = event;
        event["session_id"] = json!(session);
        event["cwd"] = json!(self.work());
        let output = support::hook_call(
            &self.state(),
            "claude-code",
            "app",
            &self.work(),
            &[],
            &event,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let reply: Option<Value> = serde_json::from_slice(&output.stdout).ok();
        (
            diagnostic["coverage"].as_str().unwrap().into(),
            reply.and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_owned)
            }),
        )
    }
    fn write_event(&self, call: &str, file: &str, content: &str, phase: &str) -> Value {
        json!({
            "hook_event_name": phase, "tool_name": "Write", "tool_use_id": call,
            "tool_input": {"file_path": self.work().join(file), "content": content},
        })
    }
    /// `session` reads `file` as its host reports a completed Read.
    fn reads(&self, session: &str, call: &str, file: &str) {
        let event = json!({
            "hook_event_name": "PostToolUse", "tool_name": "Read", "tool_use_id": call,
            "tool_input": {"file_path": self.work().join(file)},
        });
        assert_eq!(self.claude(session, event).0, "read_recorded");
    }
}

impl Drop for World {
    fn drop(&mut self) {
        drop(self.daemon.take());
        let _ = fs::remove_dir_all(&self.base);
    }
}

#[test]
fn a_dry_run_lists_every_site_and_the_mentions_it_leaves_and_changes_no_file() {
    let w = World::new();
    let (code, out) = w.rename(&[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with(
            "Rename upload to put_file (defined at src/net.rs:1): 2 line(s) in 2 file(s).\n"
        ),
        "{out}"
    );
    for line in [
        "--- a/src/cli.rs\n+++ b/src/cli.rs\n@@ -5,1 +5,1 @@\n-    net::upload(\"upload\");\n+    net::put_file(\"upload\");\n",
        "--- a/src/net.rs\n+++ b/src/net.rs\n@@ -1,1 +1,1 @@\n-pub fn upload(path: &str) -> usize {\n+pub fn put_file(path: &str) -> usize {\n",
        "  src/cli.rs:4: not code: a comment or a string\n",
        "  src/cli.rs:5: not code: a comment or a string\n",
        "  docs/usage.md:1: in a file the index does not parse\n",
        "Dry run: nothing was changed.",
    ] {
        assert!(out.contains(line), "{line:?} missing from {out}");
    }
    for (path, text) in FILES {
        assert_eq!(w.file(path), *text);
    }
    assert_eq!(git(&w.work(), &["status", "--porcelain"]), "");
    let (code, out) = w.rename(&["--json"]);
    assert_eq!(code, 0, "{out}");
    let report: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["applied"], false);
    assert!(report["plan"].get("refused").is_none(), "{report:#}");
    assert_eq!(
        report["plan"]["files"],
        json!([{"path": "src/cli.rs", "lines": [5]}, {"path": "src/net.rs", "lines": [1]}])
    );
    assert_eq!(
        report["plan"]["unresolved"][0],
        json!({"path": "docs/usage.md", "line": 1, "why": "not_indexed"})
    );
}

#[test]
fn an_apply_while_a_peer_holds_one_file_changes_nothing() {
    let w = World::new();
    // Bob's write of src/cli.rs is admitted and has not finished.
    let held = w.write_event("b1", "src/cli.rs", CLI, "PreToolUse");
    assert_eq!(w.claude("bob", held).0, "admitted");
    let (code, out) = w.rename(&["--apply", "--session", "claude-code.alice"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("Nothing was changed: not admitted:"), "{out}");
    assert!(out.contains("held by session claude-code.bob"), "{out}");
    for (path, text) in FILES {
        assert_eq!(w.file(path), *text, "{path}");
    }
    assert!(
        langspan::journal::entries(&w.state(), &w.work())
            .iter()
            .all(|entry| entry.session_id != "claude-code.alice")
    );
}

#[test]
fn an_apply_writes_every_site_as_the_session_s_change_and_a_peer_is_told_the_rename() {
    let w = World::new();
    // Bob works on the file that calls upload first; Alice reads it after.
    let bob = CLI.replace("fn main() {\n", "fn main() {\n    let _ = 1;\n");
    for phase in ["PreToolUse", "PostToolUse"] {
        let event = w.write_event("b1", "src/cli.rs", &bob, phase);
        if phase == "PostToolUse" {
            fs::write(w.work().join("src/cli.rs"), &bob).unwrap();
        }
        w.claude("bob", event);
    }
    w.wait_for_index();
    w.reads("alice", "a0", "src/cli.rs");

    let (code, out) = w.rename(&["--apply", "--session", "claude-code.alice"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Applied: 2 file(s) written as one change of claude-code.alice."),
        "{out}"
    );
    assert_eq!(w.file("src/net.rs"), NET.replace("upload", "put_file"));
    assert_eq!(
        w.file("src/cli.rs"),
        bob.replace("net::upload", "net::put_file"),
        "the comment and the string keep the old name"
    );
    assert_eq!(w.file("docs/usage.md"), USAGE);
    let journaled: Vec<String> = langspan::journal::entries(&w.state(), &w.work())
        .into_iter()
        .filter(|entry| entry.session_id == "claude-code.alice")
        .map(|entry| entry.path)
        .collect();
    assert!(
        journaled.contains(&"src/net.rs".to_owned()),
        "{journaled:?}"
    );
    assert!(
        journaled.contains(&"src/cli.rs".to_owned()),
        "{journaled:?}"
    );

    let expected = r#""upload" was renamed to "put_file" (same body)"#;
    let context = support::wait_for("bob to be told", WAIT, || {
        let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "carry on"});
        w.claude("bob", prompt)
            .1
            .filter(|context| context.contains("Interface change"))
            .ok_or_else(|| "not yet".into())
    });
    assert!(context.contains(expected), "{context}");
    assert!(context.contains("claude-code.alice"), "{context}");

    // Nothing is left to rename: a second run plans no change.
    let (code, out) = w.rename(&["--apply", "--session", "claude-code.alice"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("no definition of upload"), "{out}");
}
