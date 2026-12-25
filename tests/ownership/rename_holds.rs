#![cfg(unix)]
//! A rename held once (issue #213): a write that renames or removes a name
//! another worktree's uncommitted files still use is refused once, naming
//! those files and suggesting a forwarding alias; repeating it goes
//! through. A process test: what it verifies is the Git worktrees' state as
//! the real observer and index see it, and the real hook executable's exit
//! and reply, against a real daemon.

#[path = "rename_holds/continuation.rs"]
mod continuation;
use crate::support;
use support::{HookRun, World, git};

use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(60);
const CONFIG: &str = "pub fn parse_config(text: &str) -> u32 {\n    text.len() as u32\n}\n\npub fn other_name(x: u32) -> u32 {\n    x\n}\n";
const CALLER: &str = "mod config;\nfn main() {\n    let _ = config::parse_config(\"a\");\n}\n";
crate::fixture!(Fixture);

impl Fixture {
    /// A repository with `src/config.rs` and a linked worktree of it,
    /// registered as workspaces `app` and `tree`.
    fn new() -> Self {
        Self::with_git_answering_within("4000")
    }
    fn with_git_answering_within(ms: &str) -> Self {
        let world = World::files("ls-ren-holds", &[("src/config.rs", CONFIG)]).committed();
        let tree = world.base.join("tree");
        let path = tree.to_str().unwrap();
        git(
            &world.work(),
            &["worktree", "add", "--quiet", "-b", "feature", path],
        );
        let world = Fixture(world.started(&[
            ("LANGSPAN_TEST_SCAN_EVERY_MS", "200"),
            ("LANGSPAN_TEST_STANDING_BUDGET_MS", ms),
        ]));
        world.register("app", &world.work());
        world.register("tree", &tree);
        world
    }
    fn root(&self, workspace: &str) -> PathBuf {
        self.base.join(if workspace == "app" {
            "work"
        } else {
            workspace
        })
    }
    fn feed(&self) -> Value {
        let (code, text, _) = self.cli(&["events", "--after", "0", "--limit", "1000", "--json"]);
        assert_eq!(code, 0, "{text}");
        serde_json::from_str(&text).unwrap()
    }
    fn hook_in(&self, vendor: &str, workspace: &str, root: &Path, event: Value) -> HookRun {
        let state = self.state_dir();
        let mut command = support::hook_command(&state, vendor, workspace, root, &[]);
        HookRun::of(&mut command, &event)
    }
    /// A Claude Code `Write` of `file` in `workspace` before it lands.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn write(&self, workspace: &str, session: &str, call: &str, file: &str, text: &str) -> HookRun {
        self.write_in(workspace, &self.root(workspace), session, call, file, text)
    }
    fn write_in(
        &self,
        workspace: &str,
        root: &Path,
        session: &str,
        call: &str,
        file: &str,
        text: &str,
    ) -> HookRun {
        let path = root.join(file);
        if path.is_file() {
            let read = self.hook_in(
                "claude-code",
                workspace,
                root,
                json!({
                    "session_id": session, "cwd": root, "hook_event_name": "PostToolUse",
                    "tool_name": "Read", "tool_use_id": format!("{call}-read"),
                    "tool_input": {"file_path": path},
                }),
            );
            assert_eq!(read.coverage, "read_recorded", "{}", read.stdout);
        }
        self.claude_in(workspace, root, session, call, file, (text, "PreToolUse"))
    }
    fn claude(
        &self,
        workspace: &str,
        session: &str,
        call: &str,
        file: &str,
        text: &str,
        phase: &str,
    ) -> HookRun {
        self.claude_in(
            workspace,
            &self.root(workspace),
            session,
            call,
            file,
            (text, phase),
        )
    }
    fn claude_in(
        &self,
        workspace: &str,
        root: &Path,
        session: &str,
        call: &str,
        file: &str,
        text_phase: (&str, &str),
    ) -> HookRun {
        let (text, phase) = text_phase;
        self.hook_in(
            "claude-code",
            workspace,
            root,
            json!({
                "session_id": session, "cwd": root, "hook_event_name": phase,
                "tool_name": "Write", "tool_use_id": call,
                "tool_input": {"file_path": root.join(file), "content": text},
            }),
        )
    }
    /// The write did not land: its admission ends, the file is unchanged.
    fn failed(&self, workspace: &str, session: &str, call: &str, file: &str, text: &str) {
        self.claude(workspace, session, call, file, text, "PostToolUseFailure");
    }
    fn failed_in(
        &self,
        workspace: &str,
        root: &Path,
        session: &str,
        call: &str,
        file: &str,
        text: &str,
    ) {
        self.claude_in(
            workspace,
            root,
            session,
            call,
            file,
            (text, "PostToolUseFailure"),
        );
    }
    fn codex_patch(&self, session: &str, call: &str, patch: &str) -> HookRun {
        self.hook_in(
            "codex",
            "app",
            &self.root("app"),
            json!({
                "session_id": session, "turn_id": "turn-1", "transcript_path": null,
                "cwd": self.root("app"), "hook_event_name": "PreToolUse", "model": "example",
                "permission_mode": "default", "tool_name": "apply_patch",
                "tool_use_id": call, "tool_input": {"command": patch},
            }),
        )
    }
}

fn uncommitted_caller(w: &Fixture, caller: &str, text: &str) {
    let tree = w.root("tree");
    fs::create_dir_all(tree.join(caller).parent().unwrap()).unwrap();
    fs::write(tree.join(caller), text).unwrap();
    git(&tree, &["add", caller]);
    git(&tree, &["commit", "-qm", "add caller"]);
    fs::write(tree.join(caller), format!("{text}\n")).unwrap();
    w.register("tree", &tree);
}

fn listed_caller(w: &Fixture, caller: &str) {
    uncommitted_caller(w, caller, CALLER);
    support::wait_for("the index to list the caller as uncommitted", WAIT, || {
        w.cli(&["graph", "references", "tree", "parse_config"]);
        let index = rusqlite::Connection::open(w.base.join("state/graph.sqlite3")).unwrap();
        index
            .query_row(
                "SELECT path FROM inflight_files WHERE path = ?1",
                [caller],
                |row| row.get::<_, String>(0),
            )
            .map_err(|error| error.to_string())
    });
}

fn a_worktree_that_cannot_be_scanned(w: &Fixture) -> rusqlite::Connection {
    let index = rusqlite::Connection::open(w.base.join("state/graph.sqlite3")).unwrap();
    index.execute_batch("BEGIN IMMEDIATE").unwrap();
    let unscanned = w.base.join("unscanned");
    let path = unscanned.to_str().unwrap();
    git(&w.work(), &["worktree", "add", "--quiet", "--detach", path]);
    w.register("unscanned", &unscanned);
    index
}

#[test]
fn a_caller_that_was_found_holds_though_the_next_question_gets_no_answer() {
    let w = Fixture::new();
    listed_caller(&w, "src/main.rs");
    let _index = a_worktree_that_cannot_be_scanned(&w);
    let asked_before = std::cell::Cell::new(false);
    support::relayed(&w.state_dir(), move |asked, reply| {
        if asked.contains("\"op\":\"check_calls\"") && asked_before.replace(true) {
            return String::new();
        }
        reply
    });
    let removed = "pub fn other_name(x: u32) -> u32 { x }\n";
    let run = w.write("app", "after", "remove", "src/config.rs", removed);
    assert_eq!(run.coverage, "held_rename", "{}", run.detail);
    assert!(run.reason().contains("src/main.rs"), "{}", run.reason());
}

#[test]
fn a_caller_git_had_no_time_to_confirm_holds_once_and_says_so() {
    let w = Fixture::with_git_answering_within("0");
    let caller = "src/main.rs";
    listed_caller(&w, caller);
    let removed = "pub fn other_name(x: u32) -> u32 { x }\n";
    let run = w.write("app", "after", "remove", "src/config.rs", removed);
    assert_eq!(run.coverage, "held_rename", "{}", run.detail);
    let reason = run.reason();
    for part in [
        caller,
        w.root("tree").to_str().unwrap(),
        "Git did not confirm in time",
        "used when last seen, not confirmed",
    ] {
        assert!(reason.contains(part), "{part}: {reason}");
    }
    let repeated = w.write("app", "after", "again", "src/config.rs", removed);
    assert_eq!(repeated.coverage, "admitted", "{}", repeated.detail);
}

#[test]
fn a_worktree_without_a_complete_scan_is_reported_as_not_checked() {
    let w = Fixture::new();
    let index = rusqlite::Connection::open(w.base.join("state/graph.sqlite3")).unwrap();
    support::wait_for("the coordinator to index the first worktree", WAIT, || {
        index
            .query_row(
                "SELECT workspace_id FROM scan_summary WHERE workspace_id = 'tree'",
                [],
                |row| row.get::<_, String>(0),
            )
            .map_err(|error| error.to_string())
    });
    let _index = a_worktree_that_cannot_be_scanned(&w);
    let removed = "pub fn other_name(x: u32) -> u32 { x }\n";
    let run = w.write("app", "after", "remove", "src/config.rs", removed);
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    assert!(
        run.detail
            .contains("rename check incomplete: 1 other worktree(s) not checked"),
        "{}",
        run.detail
    );
}

#[test]
fn a_worktree_nobody_works_in_is_looked_at_before_a_rename_goes_through() {
    let mut w = Fixture::new();
    uncommitted_caller(&w, "src/main.rs", "mod config;\n");
    let index = w.base.join("state/graph.sqlite3");
    support::wait_for("the coordinator to index the worktree", WAIT, || {
        w.cli(&["graph", "references", "tree", "parse_config"]);
        let index = rusqlite::Connection::open(&index).unwrap();
        let row = "SELECT path FROM inflight_files WHERE path = 'src/main.rs'";
        (index.query_row(row, [], |row| row.get::<_, String>(0))).map_err(|e| e.to_string())
    });
    w.restart();
    fs::write(w.root("tree").join("src/main.rs"), CALLER).unwrap();
    let (tell, heard) = std::sync::mpsc::channel();
    support::relayed(&w.state_dir(), move |asked, reply| {
        if asked.contains("\"op\":\"check_calls\"") {
            let _ = tell.send(reply.contains("\"scan_running\":true"));
        }
        reply
    });
    let (root, state) = (w.root("app"), w.state_dir());
    let hook = |phase: &str, tool: &str| {
        let event = json!({
            "session_id": "after", "cwd": root, "hook_event_name": phase,
            "tool_name": tool, "tool_use_id": tool,
            "tool_input": {
                "file_path": root.join("src/config.rs"),
                "content": "pub fn other_name(x: u32) -> u32 { x }\n",
            },
        });
        let mut hook = support::hook_command(&state, "claude-code", "app", &root, &[]);
        HookRun::of(hook.env("LANGSPAN_TEST_HOOK_BUDGET_MS", "30000"), &event)
    };
    assert_eq!(hook("PostToolUse", "Read").coverage, "read_recorded");
    let run = hook("PreToolUse", "Write");
    let to_come: Vec<bool> = heard.try_iter().collect();
    assert_eq!(run.coverage, "held_rename", "{to_come:?} {}", run.detail);
    assert!(run.reason().contains("src/main.rs"), "{}", run.reason());
    assert!(
        to_come.len() > 1 && to_come[0] && to_come.last() == Some(&false),
        "one write asks until the look is over: {to_come:?}"
    );
}

fn with_live_caller(caller: &str, text: &str, check: impl FnOnce(&Fixture)) {
    let w = Fixture::new();
    uncommitted_caller(&w, caller, text);

    let file = "src/config.rs";
    let removed = "pub fn other_name(x: u32) -> u32 { x }\n";
    let mut attempt = 0;
    support::wait_for("the live caller to hold the removal", WAIT, || {
        attempt += 1;
        let call = format!("before-{attempt}");
        let run = w.write("app", "before", &call, file, removed);
        if run.coverage == "held_rename" {
            assert!(run.reason().contains(caller));
            return Ok(());
        }
        assert_eq!(run.coverage, "admitted", "{}", run.detail);
        w.failed("app", "before", &call, file, removed);
        Err(run.detail)
    });
    check(&w);
}

fn with_indexed_caller(caller: &str, text: &str, check: impl FnOnce(&Fixture)) {
    with_live_caller(caller, text, |w| {
        let index = rusqlite::Connection::open(w.base.join("state/graph.sqlite3")).unwrap();
        index.execute_batch("BEGIN IMMEDIATE").unwrap();
        check(w);
    });
}

fn removal_after_caller_changes(change: impl FnOnce(&Fixture)) {
    with_indexed_caller("src/main.rs", CALLER, |w| {
        change(w);
        let after = w.write(
            "app",
            "after",
            "after-1",
            "src/config.rs",
            "pub fn other_name(x: u32) -> u32 { x }\n",
        );
        assert_eq!(after.coverage, "admitted", "{}", after.stdout);
        assert!(
            after.detail.contains("rename check: no callers"),
            "{}",
            after.detail
        );
    });
}

#[test]
fn narrowing_with_an_outside_caller_holds() {
    with_indexed_caller("src/main.rs", CALLER, |w| {
        let private = CONFIG.replace("pub fn parse_config", "fn parse_config");
        let run = w.write("app", "after", "narrow", "src/config.rs", &private);
        assert_eq!(run.coverage, "held_rename", "{}", run.detail);
        assert!(run.reason().contains("made private"));
    });
}

fn assert_typescript_export_removal_holds(before: &str, after: &str) {
    let caller = "src/main.ts";
    let text = "import { parse_config } from './config';\nparse_config();\n";
    with_indexed_caller(caller, text, |w| {
        let file = "src/config.ts";
        fs::write(w.root("app").join(file), before).unwrap();
        let run = w.write("app", "after", "remove", file, after);
        assert_eq!(run.coverage, "held_rename", "{}", run.detail);
        let reason = run.reason();
        assert!(reason.contains(r#""parse_config" (removed)"#), "{reason}");
        assert!(reason.contains(caller), "{reason}");
    });
}

#[test]
fn typescript_unexport_with_an_outside_caller_holds() {
    assert_typescript_export_removal_holds(
        "export function parse_config() {}",
        "function parse_config() {}",
    );
}

#[test]
fn typescript_export_deletion_with_a_namespace_private_homonym_holds() {
    let namespace = "namespace Internal { function parse_config() {} }";
    assert_typescript_export_removal_holds(
        &format!("export function parse_config() {{}}\n{namespace}"),
        namespace,
    );
}

#[test]
fn narrowing_with_only_an_inside_caller_is_admitted() {
    let inside = format!("{CONFIG}\nfn run() {{ parse_config(\"a\"); }}\n");
    with_indexed_caller("src/config.rs", &inside, |w| {
        let private = CONFIG.replace("pub fn parse_config", "fn parse_config");
        let run = w.write("app", "after", "narrow", "src/config.rs", &private);
        assert_eq!(run.coverage, "admitted", "{}", run.stdout);
    });
}

#[test]
fn narrowing_with_only_a_child_module_caller_is_admitted() {
    with_indexed_caller(
        "src/config/child.rs",
        "fn run() { super::parse_config(\"a\"); }",
        |w| {
            let public = format!("mod child;\n{CONFIG}");
            fs::write(w.root("app").join("src/config.rs"), &public).unwrap();
            let run = w.write(
                "app",
                "after",
                "narrow",
                "src/config.rs",
                &public.replace("pub fn parse_config", "fn parse_config"),
            );
            assert_eq!(run.coverage, "admitted", "{}", run.stdout);
        },
    );
}

#[test]
fn narrowing_with_a_peer_declared_child_caller_is_admitted() {
    let path = "src/detail.rs";
    with_indexed_caller(path, "fn run() { super::parse_config(\"a\"); }", |w| {
        fs::write(
            w.root("tree").join("src/config.rs"),
            format!("#[path = \"detail.rs\"] mod child;\n{CONFIG}"),
        )
        .unwrap();
        let run = w.write(
            "app",
            "after",
            "narrow",
            "src/config.rs",
            &CONFIG.replace("pub fn parse_config", "fn parse_config"),
        );
        assert_eq!(run.coverage, "admitted", "{}", run.stdout);
    });
}

#[test]
fn a_private_homonym_in_another_module_cannot_preserve_a_removed_item() {
    let public = "mod api { pub fn parse_config() {} } mod client { fn parse_config() {} }";
    let peer = public.replace(
        "mod client {",
        "mod client { fn run() { super::api::parse_config(); }",
    );
    with_indexed_caller("src/config.rs", &peer, |w| {
        fs::write(w.root("app").join("src/config.rs"), public).unwrap();
        let run = w.write(
            "app",
            "after",
            "remove",
            "src/config.rs",
            &public.replace("pub fn parse_config() {}", ""),
        );
        assert_eq!(run.coverage, "held_rename", "{}", run.detail);
    });
}

#[test]
fn narrowing_with_a_sibling_inline_module_caller_holds() {
    let public = "mod api { pub fn parse_config() {} }";
    let peer = format!("{public} mod client {{ fn run() {{ super::api::parse_config(); }} }}");
    with_indexed_caller("src/config.rs", &peer, |w| {
        fs::write(w.root("app").join("src/config.rs"), public).unwrap();
        let run = w.write(
            "app",
            "after",
            "narrow",
            "src/config.rs",
            &public.replace("pub fn", "fn"),
        );
        assert_eq!(run.coverage, "held_rename", "{}", run.detail);
    });
}

#[test]
fn an_edited_dirty_caller_still_holds() {
    with_indexed_caller("src/main.rs", CALLER, |w| {
        fs::write(
            w.root("tree").join("src/main.rs"),
            CALLER.replace("\"a\"", "\"b\""),
        )
        .unwrap();
        let run = w.write("app", "after", "remove", "src/config.rs", "");
        assert_eq!(run.coverage, "held_rename", "{}", run.detail);
        assert!(run.reason().contains("src/main.rs"));
    });
}

#[test]
fn removed_worktree_cannot_hold_a_rename() {
    removal_after_caller_changes(|w| {
        let tree = w.root("tree");
        git(
            &w.root("app"),
            &["worktree", "remove", "--force", tree.to_str().unwrap()],
        );
        assert!(!tree.exists());
    });
}

#[test]
fn committed_caller_cannot_hold_a_rename() {
    removal_after_caller_changes(|w| {
        git(&w.root("tree"), &["commit", "-qam", "finish caller edit"]);
    });
}

#[test]
fn reverted_caller_cannot_hold_a_rename() {
    removal_after_caller_changes(|w| {
        git(&w.root("tree"), &["restore", "src/main.rs"]);
    });
}

#[test]
fn dirty_file_that_no_longer_calls_the_name_cannot_hold_a_rename() {
    removal_after_caller_changes(|w| {
        fs::write(w.root("tree").join("src/main.rs"), "fn main() {}\n").unwrap();
    });
}

/// Issue #811: a held rename's names are in the page's own `/api/events`.
/// Process test: a real coordinator, real Git worktrees, the real hook and
/// the dashboard's server over TCP.
#[test]
fn the_event_feed_serves_a_held_renames_names() {
    let w = Fixture::new();
    let bob = w.write("tree", "bob", "b1", "src/main.rs", CALLER);
    assert_eq!(bob.coverage, "admitted", "{}", bob.detail);
    fs::write(w.root("tree").join("src/main.rs"), CALLER).unwrap();
    w.claude("tree", "bob", "b1", "src/main.rs", CALLER, "PostToolUse");
    let renamed = CONFIG.replace("parse_config", "load_config");
    let mut call = 0;
    support::wait_for("the rename to be held", WAIT, || {
        call += 1;
        let id = format!("a{call}");
        let run = w.write("app", "alice", &id, "src/config.rs", &renamed);
        if run.coverage == "held_rename" {
            return Ok(());
        }
        w.failed("app", "alice", &id, "src/config.rs", &renamed);
        Err(run.detail)
    });
    let removal = w.codex_patch(
        "carol",
        "c1",
        "*** Begin Patch\n*** Update File: src/config.rs\n@@\n-pub fn parse_config(text: &str) -> u32 {\n-    text.len() as u32\n-}\n-\n pub fn other_name(x: u32) -> u32 {\n*** End Patch",
    );
    assert_eq!(removal.coverage, "held_rename", "{}", removal.detail);

    let feed = w.feed();
    let rows: Vec<&Value> = feed["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["event"])
        .collect();
    let held: Vec<Value> = rows
        .iter()
        .filter(|row| row["type"] == "write_refused" && row["kind"] == "rename_held")
        .map(|row| json!([row["session_id"], row["peer_session_id"], row["renamed"]]))
        .collect();
    let file = "src/config.rs";
    assert_eq!(
        held,
        [
            json!(["claude-code.alice", "claude-code.bob",
                [{"path": file, "name": "parse_config", "to": "load_config"}]]),
            json!(["codex.carol", "claude-code.bob", [{"path": file, "name": "parse_config"}]]),
        ],
        "{feed}"
    );
    assert!(
        rows.iter()
            .filter(|row| !(row["type"] == "write_refused" && row["kind"] == "rename_held"))
            .all(|row| row.get("renamed").is_none())
    );
}

#[test]
fn a_rename_with_a_peers_uncommitted_caller_is_held_once_and_a_repeat_goes_through() {
    let w = Fixture::new();
    let bob = w.write("tree", "bob", "b1", "src/main.rs", CALLER);
    assert_eq!(bob.coverage, "admitted", "{}", bob.detail);
    fs::write(w.root("tree").join("src/main.rs"), CALLER).unwrap();
    let post = w.claude("tree", "bob", "b1", "src/main.rs", CALLER, "PostToolUse");
    assert_eq!(post.coverage, "observed", "{}", post.detail);

    let renamed = CONFIG.replace("parse_config", "load_config");
    let mut call = 0;
    let held = support::wait_for("the rename to be held", WAIT, || {
        call += 1;
        let id = format!("a{call}");
        let run = w.write("app", "alice", &id, "src/config.rs", &renamed);
        if run.coverage == "held_rename" {
            return Ok((id, run));
        }
        assert_eq!(run.coverage, "admitted", "{}", run.detail);
        w.failed("app", "alice", &id, "src/config.rs", &renamed);
        Err(run.detail)
    });
    let reason = held.1.reason();
    let expected = format!(
        r#""parse_config" (now "load_config") is used by claude-code session bob in "src/main.rs", in worktree "{}", not committed"#,
        w.root("tree").display()
    );
    assert!(
        reason.starts_with("LangSpan: rename held once."),
        "{reason}"
    );
    assert!(reason.contains(&expected), "{reason}");
    assert!(reason.contains("forwarding alias"), "{reason}");
    let body = CONFIG.replace("text.len() as u32", "1");
    let dave = w.write("app", "dave", "d1", "src/config.rs", &body);
    assert_eq!(dave.coverage, "admitted", "{}", dave.detail);
    w.failed("app", "dave", "d1", "src/config.rs", &body);

    let again = w.write("app", "alice", &held.0, "src/config.rs", &renamed);
    assert_eq!(again.coverage, "held_rename", "{}", again.detail);
    let repeated = w.write("app", "alice", "a-repeat", "src/config.rs", &renamed);
    assert_eq!(repeated.coverage, "admitted", "{}", repeated.detail);
    assert!(repeated.stdout.is_empty(), "{}", repeated.stdout);
    w.failed("app", "alice", "a-repeat", "src/config.rs", &renamed);

    let other = CONFIG.replace("other_name", "another_name");
    let unused = w.write("app", "alice", "a-other", "src/config.rs", &other);
    assert_eq!(unused.coverage, "admitted", "{}", unused.detail);
    assert!(unused.stdout.is_empty(), "{}", unused.stdout);
    assert!(
        unused.detail.contains("rename check: no callers"),
        "{}",
        unused.detail
    );
    w.failed("app", "alice", "a-other", "src/config.rs", &other);

    let patch = w.codex_patch(
        "carol",
        "c1",
        "*** Begin Patch\n*** Update File: src/config.rs\n@@\n-pub fn parse_config(text: &str) -> u32 {\n-    text.len() as u32\n-}\n-\n pub fn other_name(x: u32) -> u32 {\n*** End Patch",
    );
    assert_eq!(patch.coverage, "held_rename", "{}", patch.detail);
    let reason = patch.reason();
    let removed = format!(
        r#""parse_config" (removed) is used by claude-code session bob in "src/main.rs", in worktree "{}", not committed"#,
        w.root("tree").display()
    );
    assert!(reason.contains(&removed), "{reason}");

    let deleted = w.codex_patch(
        "erin",
        "e1",
        "*** Begin Patch\n*** Delete File: src/config.rs\n*** End Patch",
    );
    assert_eq!(deleted.coverage, "held_rename", "{}", deleted.detail);
    let reason = deleted.reason();
    assert!(reason.contains(&removed), "{reason}");
    assert!(!reason.contains("other_name"), "{reason}");
    let unread = w.codex_patch(
        "erin",
        "e2",
        "*** Begin Patch\n*** Delete File: src/config.rs\n*** End Patch",
    );
    assert_eq!(unread.coverage, "admitted", "{}", unread.detail);
    let repeated = w.codex_patch(
        "erin",
        "e3",
        "*** Begin Patch\n*** Delete File: src/config.rs\n*** End Patch",
    );
    assert_eq!(repeated.coverage, "admitted", "{}", repeated.detail);

    let (code, text, _) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert_eq!(code, 0, "{text}");
    let events: Value = serde_json::from_str(&text).unwrap();
    let held: Vec<Value> = events["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["event"])
        .filter(|event| event["type"] == "write_refused" && event["kind"] == "rename_held")
        .map(|event| {
            json!([
                event["session_id"],
                event["peer_session_id"],
                event["paths"],
                event["renamed"]
            ])
        })
        .collect();
    let file = json!(["src/config.rs"]);
    let removed = json!([{"path": "src/config.rs", "name": "parse_config"}]);
    assert_eq!(
        held,
        [
            json!(["claude-code.alice", "claude-code.bob", file,
                [{"path": "src/config.rs", "name": "parse_config", "to": "load_config"}]]),
            json!(["codex.carol", "claude-code.bob", file, removed]),
            json!(["codex.erin", "claude-code.bob", file, removed]),
        ],
        "{text}"
    );
}
