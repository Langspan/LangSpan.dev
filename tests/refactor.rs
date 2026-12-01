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
        self.wait_for_files(2);
    }
    fn wait_for_files(&self, files: u64) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (_, text) = self.cli(&["graph", "symbol", "app", "upload", "--json"]);
            let coverage =
                serde_json::from_str::<Value>(&text).unwrap()["outcome"]["coverage"].clone();
            if coverage["current_files"] == files && coverage["indexable_files"] == files {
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
    w.reads("bob", "b0", "src/cli.rs");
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
    w.reads("bob", "b0", "src/cli.rs");
    for phase in ["PreToolUse", "PostToolUse"] {
        let event = w.write_event("b1", "src/cli.rs", &bob, phase);
        if phase == "PostToolUse" {
            fs::write(w.work().join("src/cli.rs"), &bob).unwrap();
        }
        w.claude("bob", event);
    }
    w.wait_for_index();
    w.reads("alice", "a0", "src/cli.rs");
    w.reads("alice", "a1", "src/net.rs");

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

/// `refactor add-parameter` plans with the same search and writes through
/// the same admitted write: its dry run, its write on disk and in the
/// journal, and the index telling a peer on a caller of the new signature.
#[test]
fn add_parameter_passes_the_default_in_every_call_and_a_peer_is_told_the_new_signature() {
    let w = World::new();
    let add = |extra: &[&str]| {
        let mut args = vec![
            "refactor",
            "add-parameter",
            "app",
            "--symbol",
            "upload",
            "--parameter",
            "retries: u32",
            "--default",
            "3",
        ];
        args.extend_from_slice(extra);
        w.cli(&args)
    };
    let new_net = NET.replace("(path: &str)", "(path: &str, retries: u32)");
    let new_cli = CLI.replace("net::upload(\"upload\")", "net::upload(\"upload\", 3)");
    let (code, out) = add(&[]);
    assert_eq!(code, 0, "{out}");
    for line in [
        "Add parameter retries: u32 to upload, passing 3 in each call (defined at src/net.rs:1): 2 line(s) in 2 file(s).\n",
        "-    net::upload(\"upload\");\n+    net::upload(\"upload\", 3);\n",
        "+pub fn upload(path: &str, retries: u32) -> usize {\n",
        "  docs/usage.md:1: in a file the index does not parse\n",
        "Dry run: nothing was changed. Add --apply",
    ] {
        assert!(out.contains(line), "{line:?} missing from {out}");
    }
    assert_eq!(git(&w.work(), &["status", "--porcelain"]), "");
    // Bob reads the caller, as a peer working on it.
    w.reads("bob", "b0", "src/cli.rs");
    w.reads("alice", "a0", "src/cli.rs");
    w.reads("alice", "a1", "src/net.rs");

    let (code, out) = add(&["--apply", "--session", "claude-code.alice"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Applied: 2 file(s) written"), "{out}");
    assert_eq!(w.file("src/net.rs"), new_net);
    assert_eq!(w.file("src/cli.rs"), new_cli);
    assert_eq!(w.file("docs/usage.md"), USAGE);
    let journaled: Vec<String> = langspan::journal::entries(&w.state(), &w.work())
        .into_iter()
        .filter(|entry| entry.session_id == "claude-code.alice")
        .map(|entry| entry.path)
        .collect();
    for path in ["src/net.rs", "src/cli.rs"] {
        assert!(journaled.contains(&path.to_owned()), "{journaled:?}");
    }
    let context = support::wait_for("bob to be told", WAIT, || {
        let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "carry on"});
        w.claude("bob", prompt)
            .1
            .filter(|context| context.contains("Interface change"))
            .ok_or_else(|| "not yet".into())
    });
    assert!(context.contains("retries: u32"), "{context}");
    assert!(context.contains("claude-code.alice"), "{context}");
}

/// `refactor move` plans with the same search and writes through the same
/// admitted write, now over a file that does not mention the name: a peer
/// holding the destination refuses all of it, and the apply cuts, appends
/// and rewrites the caller's path as one journaled change a peer is told of.
#[test]
fn a_move_rewrites_the_caller_s_path_and_a_peer_holding_the_destination_refuses_it() {
    let w = World::new();
    let transfer = "pub fn download() {}\n";
    let cli = CLI.replace("mod net;\n", "mod net;\nmod transfer;\n");
    fs::write(w.work().join("src/transfer.rs"), transfer).unwrap();
    fs::write(w.work().join("src/cli.rs"), &cli).unwrap();
    git(&w.work(), &["add", "."]);
    git(&w.work(), &["commit", "--quiet", "-m", "transfer"]);
    w.wait_for_files(3);
    let relocate = |extra: &[&str]| {
        let mut args = vec![
            "refactor",
            "move",
            "app",
            "--symbol",
            "upload",
            "--to",
            "src/transfer.rs",
        ];
        args.extend_from_slice(extra);
        w.cli(&args)
    };
    let (code, out) = relocate(&[]);
    assert_eq!(code, 0, "{out}");
    for line in [
        "Move upload to src/transfer.rs (defined at src/net.rs:1): 7 line(s) in 3 file(s).\n",
        "--- a/src/cli.rs\n+++ b/src/cli.rs\n@@ -6,1 +6,1 @@\n",
        "-    net::upload(\"upload\");\n+    transfer::upload(\"upload\");\n",
        "--- a/src/net.rs\n+++ b/src/net.rs\n@@ -1,3 +0,0 @@\n-pub fn upload(path: &str) -> usize {\n",
        "--- a/src/transfer.rs\n+++ b/src/transfer.rs\n@@ -1,0 +2,4 @@\n+\n+pub fn upload(path: &str) -> usize {\n",
        "  docs/usage.md:1: in a file the index does not parse\n",
        "Dry run: nothing was changed. Add --apply",
    ] {
        assert!(out.contains(line), "{line:?} missing from {out}");
    }
    assert_eq!(git(&w.work(), &["status", "--porcelain"]), "");

    // Bob's write of the destination is admitted and has not finished.
    w.reads("bob", "b0", "src/transfer.rs");
    let held = w.write_event("b1", "src/transfer.rs", transfer, "PreToolUse");
    assert_eq!(w.claude("bob", held).0, "admitted");
    w.reads("alice", "a0", "src/cli.rs");
    w.reads("alice", "a1", "src/net.rs");
    w.reads("alice", "a2", "src/transfer.rs");
    let (code, out) = relocate(&["--apply", "--session", "claude-code.alice"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("held by session claude-code.bob"), "{out}");
    assert_eq!(git(&w.work(), &["status", "--porcelain"]), "");
    let done = w.write_event("b1", "src/transfer.rs", transfer, "PostToolUse");
    w.claude("bob", done);
    w.reads("bob", "b2", "src/cli.rs");

    let (code, out) = relocate(&["--apply", "--session", "claude-code.alice"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Applied: 3 file(s) written"), "{out}");
    assert_eq!(w.file("src/net.rs"), "");
    assert_eq!(w.file("src/transfer.rs"), format!("{transfer}\n{NET}"));
    assert_eq!(
        w.file("src/cli.rs"),
        cli.replace("net::upload", "transfer::upload")
    );
    let journaled: Vec<String> = langspan::journal::entries(&w.state(), &w.work())
        .into_iter()
        .filter(|entry| entry.session_id == "claude-code.alice")
        .map(|entry| entry.path)
        .collect();
    for path in ["src/net.rs", "src/transfer.rs", "src/cli.rs"] {
        assert!(journaled.contains(&path.to_owned()), "{journaled:?}");
    }
    let context = support::wait_for("bob to be told", WAIT, || {
        let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "carry on"});
        w.claude("bob", prompt)
            .1
            .filter(|context| context.contains("Interface change"))
            .ok_or_else(|| "not yet".into())
    });
    assert!(context.contains("upload"), "{context}");
    assert!(context.contains("claude-code.alice"), "{context}");
}

/// A recipe's second step is planned from what its first wrote, so only
/// the running index shows it waiting for the first to be seen: a rename,
/// then a parameter added under the new name, each journaled as the
/// session's. A recipe is read from the state directory, never the tree.
#[test]
fn a_recipe_renames_then_adds_a_parameter_under_the_new_name_in_two_admitted_steps() {
    let w = World::new();
    let recipe = json!([
        {"operation": "rename", "symbol": "upload", "to": "put_file"},
        {"operation": "add_parameter", "symbol": "put_file", "parameter": "retries: u32", "default": "3"},
    ]);
    fs::create_dir(w.state().join("recipes")).unwrap();
    fs::write(w.state().join("recipes/tidy.json"), recipe.to_string()).unwrap();
    fs::create_dir(w.work().join("recipes")).unwrap();
    fs::write(w.work().join("recipes/here.json"), recipe.to_string()).unwrap();
    let run = |extra: &[&str]| {
        let mut args = vec!["refactor", "recipe", "app"];
        args.extend_from_slice(extra);
        w.cli(&args)
    };
    let (code, out) = run(&["--name", "here"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("no recipe here: write its steps"), "{out}");

    let (code, out) = run(&["--name", "tidy"]);
    assert_eq!(code, 0, "{out}");
    for line in [
        "Recipe tidy: 2 step(s).\n",
        "Step 1 of 2, upload to put_file (defined at src/net.rs:1): 2 line(s) in 2 file(s).\n",
        "Steps 2 to 2 are planned when --apply has written the step before each.",
    ] {
        assert!(out.contains(line), "{line:?} missing from {out}");
    }
    assert_eq!(w.file("src/net.rs"), NET);
    w.reads("alice", "a0", "src/cli.rs");
    w.reads("alice", "a1", "src/net.rs");

    let (code, out) = run(&[
        "--name",
        "tidy",
        "--apply",
        "--session",
        "claude-code.alice",
    ]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Applied 2 of 2 step(s)."), "{out}");
    assert_eq!(
        w.file("src/net.rs"),
        NET.replace("upload(path: &str)", "put_file(path: &str, retries: u32)")
    );
    assert_eq!(
        w.file("src/cli.rs"),
        CLI.replace("net::upload(\"upload\")", "net::put_file(\"upload\", 3)")
    );
    let journaled = langspan::journal::entries(&w.state(), &w.work())
        .into_iter()
        .filter(|entry| entry.session_id == "claude-code.alice" && entry.path == "src/net.rs")
        .count();
    assert!(
        journaled >= 2,
        "each step is the session's write: {journaled}"
    );
}

/// The MCP tool runs the same operation as the CLI, through a real
/// `langspan mcp` child process: what is verified is the tool's arguments
/// and its result as a host sees them, and the write on disk and in the
/// journal that only the running system shows.
#[tokio::test]
async fn the_mcp_tool_plans_a_rename_and_applies_it_as_the_session_s_change() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let w = World::new();
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .arg("mcp")
        .arg("--state-dir")
        .arg(w.state())
        .env("LANGSPAN_AUTOSTART", "off");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let call = |request_id: &str, extra: Value| {
        let mut arguments = json!({
            "request_id": request_id, "workspace_id": "app", "operation": "rename",
            "symbol": "upload", "to": "put_file",
        });
        arguments
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let request = CallToolRequestParams::new("langspan_refactor")
            .with_arguments(arguments.as_object().unwrap().clone());
        let client = &client;
        async move {
            tokio::time::timeout(WAIT, client.call_tool(request))
                .await
                .unwrap()
                .unwrap()
        }
    };

    let dry = call("r-dry", json!({})).await;
    assert_eq!(dry.is_error, Some(false), "{dry:?}");
    let value = dry.structured_content.unwrap();
    assert_eq!(
        (&value["applied"], &value["exit_code"]),
        (&json!(false), &json!(0)),
        "{value}"
    );
    assert_eq!(
        value["plan"]["files"],
        json!([{"path": "src/cli.rs", "lines": [5]}, {"path": "src/net.rs", "lines": [1]}])
    );
    assert_eq!(
        value["plan"]["unresolved"][0],
        json!({"path": "docs/usage.md", "line": 1, "why": "not_indexed"})
    );
    assert!(
        value["diff"]
            .as_str()
            .unwrap()
            .contains("+pub fn put_file(path: &str) -> usize {\n")
    );
    for (path, text) in FILES {
        assert_eq!(w.file(path), *text, "{path}");
    }

    let add = json!({"operation": "add_parameter", "to": null, "parameter": "retries: u32", "default": "3"});
    let planned = call("r-add", add).await;
    let value = planned.structured_content.unwrap();
    assert_eq!(value["exit_code"], 0, "{value}");
    assert_eq!(
        value["plan"]["parameter"],
        json!({"text": "retries: u32", "default": "3"})
    );
    assert!(
        value["diff"]
            .as_str()
            .unwrap()
            .contains("+    net::upload(\"upload\", 3);\n"),
        "{value}"
    );
    let missing = call("r-add-missing", json!({"operation": "add_parameter"})).await;
    assert_eq!(missing.is_error, Some(true), "{missing:?}");
    let value = missing.structured_content.unwrap();
    assert_eq!(
        value["message"],
        "this operation needs parameter: the parameter's text. Nothing was written."
    );

    let unnamed = call("r-unnamed", json!({"apply": true})).await;
    assert_eq!(unnamed.is_error, Some(true), "{unnamed:?}");
    let value = unnamed.structured_content.unwrap();
    assert_eq!(value["code"], "refactor_failed", "{value}");
    assert!(
        value["message"]
            .as_str()
            .unwrap()
            .starts_with("apply needs session_id"),
        "{value}"
    );

    w.reads("alice", "a0", "src/cli.rs");
    w.reads("alice", "a1", "src/net.rs");
    let applied = call(
        "r-apply",
        json!({"apply": true, "session_id": "claude-code.alice"}),
    )
    .await;
    let value = applied.structured_content.unwrap();
    assert_eq!(
        (&value["applied"], &value["exit_code"]),
        (&json!(true), &json!(0)),
        "{value}"
    );
    assert_eq!(value["request_id"], "r-apply");
    assert_eq!(w.file("src/net.rs"), NET.replace("upload", "put_file"));
    assert_eq!(
        w.file("src/cli.rs"),
        CLI.replace("net::upload", "net::put_file")
    );
    assert_eq!(w.file("docs/usage.md"), USAGE);
    assert!(
        langspan::journal::entries(&w.state(), &w.work())
            .iter()
            .any(|entry| entry.session_id == "claude-code.alice" && entry.path == "src/net.rs")
    );

    // Nothing is left to rename: the apply is refused, with exit code 1.
    // Which reason depends on whether the index has seen the write yet.
    let again = call(
        "r-again",
        json!({"apply": true, "session_id": "claude-code.alice"}),
    )
    .await;
    let value = again.structured_content.unwrap();
    assert_eq!(
        (&value["applied"], &value["exit_code"]),
        (&json!(false), &json!(1)),
        "{value}"
    );
    assert!(
        value["plan"]["refused"]
            .as_str()
            .is_some_and(|why| !why.is_empty()),
        "{value}"
    );
    client.cancel().await.unwrap();
}
