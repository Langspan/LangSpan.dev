#![cfg(unix)]
//! Typed intents (issue #33, ADR 0017) through a real daemon, the real
//! observer and indexer, a real Git repository and the real Claude Code hook:
//! a declared rename reaches the session whose file mentions the name, and
//! the renamer hears of that session; a plan on an unrelated symbol does not.
//! The process, Git and index are what is verified, so the test spawns them.

mod support;
use support::World;

use serde_json::json;
use std::fs;

const NET: &str = "pub fn upload(body: &str) -> usize {\n    body.len()\n}\n\npub fn download() -> usize {\n    0\n}\n";
const CLI: &str = "pub fn run() -> usize {\n    upload(\"x\")\n}\n";

impl World {
    fn new() -> Self {
        let world = World::files("ls-typed", &[("src/net.rs", NET), ("src/cli.rs", CLI)])
            .committed()
            .started(&[("LANGSPAN_TEST_SCAN_EVERY_MS", "200")]);
        world.register("work", &world.work());
        world
    }
    /// Returns what the hooks told `session` around its write of `file`,
    /// with the Read before it, which may carry a peer's declared intent.
    fn writes(&self, session: &str, call: &str, file: &str, content: &str) -> String {
        let read = self.claude_reads(session, &format!("{call}-read"), file);
        let input = json!({"file_path": self.work().join(file), "content": content});
        let mut event = self.tool_event(session, "PreToolUse", call, "Write", input);
        let pre = self.hook("claude-code", &event);
        fs::write(self.work().join(file), content).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        let post = self.hook("claude-code", &event);
        let told = [read, pre, post].map(|run| run.told());
        told.concat()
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
        let (code, out, err) = self.cli(&args);
        assert_eq!(code, 0, "{out}{err}");
    }
}

#[test]
fn a_declared_rename_is_told_to_the_session_whose_file_mentions_the_name_and_back() {
    let w = World::new();
    w.wait_for_index("upload", 2);
    w.claude_prompts("alice", "rename upload").told();
    w.writes("alice", "a1", "src/net.rs", &format!("{NET}// renaming\n"));
    w.declare("alice", "i-3", "rename", "upload", Some("put_file"));
    let mut bob = w.claude_prompts("bob", "update the command line").told();
    bob += &w.writes(
        "bob",
        "b1",
        "src/cli.rs",
        &format!("{CLI}// calls upload\n"),
    );
    bob += &w.claude_prompts("bob", "continue").told();
    assert!(
        bob.contains(
            r#"plans to rename "upload" to "put_file"; your recent file "src/cli.rs" mentions it;"#
        ),
        "{bob}"
    );
    let alice = w.claude_prompts("alice", "continue").told();
    assert!(
        alice.contains(r#"its recent file "src/cli.rs" mentions "upload", which you plan to rename to "put_file";"#),
        "{alice}"
    );
}

#[test]
fn a_plan_on_an_unrelated_symbol_in_the_same_file_says_nothing() {
    let w = World::new();
    w.wait_for_index("upload", 2);
    w.claude_prompts("alice", "rename upload").told();
    w.writes("alice", "a1", "src/net.rs", &format!("{NET}// renaming\n"));
    w.declare("alice", "i-3", "rename", "upload", Some("put_file"));
    w.claude_prompts("carol", "tidy downloads").told();
    w.writes("carol", "c1", "src/net.rs", &format!("{NET}// downloads\n"));
    w.declare("carol", "i-4", "remove", "download", None);
    for session in ["alice", "carol"] {
        let text = w.claude_prompts(session, "continue").told();
        assert!(!text.contains("which you plan to"), "{session}: {text}");
        assert!(!text.contains("mentions it;"), "{session}: {text}");
    }
}

#[test]
fn a_typed_part_that_names_no_symbol_is_refused_saying_what_to_add() {
    let w = World::new();
    w.claude_prompts("alice", "x").told();
    let (code, out, err) = w.cli(&[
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
    let (code, out, err) = w.cli(&[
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
