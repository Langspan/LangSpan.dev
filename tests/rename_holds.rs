#![cfg(unix)]
//! A rename held once (issue #213): a write that renames or removes a name
//! another worktree's uncommitted files still use is refused once, naming
//! those files and suggesting a forwarding alias; repeating it goes
//! through. A process test: what it verifies is the Git worktrees' state as
//! the real observer and index see it, and the real hook executable's exit
//! and reply, against a real daemon.

#[path = "rename_holds/continuation.rs"]
mod continuation;
mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(60);
const CONFIG: &str = "pub fn parse_config(text: &str) -> u32 {\n    text.len() as u32\n}\n\npub fn other_name(x: u32) -> u32 {\n    x\n}\n";
const CALLER: &str = "mod config;\nfn main() {\n    let _ = config::parse_config(\"a\");\n}\n";

struct World {
    base: PathBuf,
    daemon: Option<Child>,
}

struct Run {
    coverage: String,
    detail: String,
    stdout: String,
}

impl Run {
    fn reason(&self) -> String {
        let reply: Value = serde_json::from_str(&self.stdout).unwrap();
        let specific = &reply["hookSpecificOutput"];
        assert_eq!(specific["permissionDecision"], "deny", "{}", self.stdout);
        specific["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

impl World {
    /// A repository with `src/config.rs` and a linked worktree of it,
    /// registered as workspaces `app` and `tree`.
    fn new() -> Self {
        let base = support::scratch_dir("ls-ren-holds");
        let work = base.join("work");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/config.rs"), CONFIG).unwrap();
        git(&work, &["init", "--quiet", "--initial-branch=main"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "-m", "init"]);
        let tree = base.join("tree");
        git(
            &work,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "feature",
                tree.to_str().unwrap(),
            ],
        );
        let state = base.join("state");
        support::private_dir(&state);
        let mut world = Self { base, daemon: None };
        world.daemon = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env("LANGSPAN_TEST_SCAN_EVERY_MS", "200")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(&state))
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
        for (workspace, root) in [("app", world.root("app")), ("tree", world.root("tree"))] {
            let added = world.cli(&[
                "workspace",
                "add",
                workspace,
                root.to_str().unwrap(),
                "--request-id",
                &format!("ws-{workspace}"),
            ]);
            assert_eq!(added.0, 0, "{}", added.1);
        }
        world
    }
    fn root(&self, workspace: &str) -> PathBuf {
        self.base.join(if workspace == "app" {
            "work"
        } else {
            workspace
        })
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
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
        )
    }
    /// `/api/events` from the page's own server, as parsed JSON.
    fn feed(&self) -> Value {
        use std::io::{BufRead, BufReader, Read};
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["dashboard", "--listen", "127.0.0.1:0", "--state-dir"])
            .arg(self.base.join("state"))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let rest = line.trim().strip_prefix("http://127.0.0.1:").expect(&line);
        let (port, query) = rest.split_once("/?t=").unwrap();
        let mut stream = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        write!(
            stream,
            "GET /api/events?after=0&limit=1000 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-LangSpan-Token: {query}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        let (head, body) = reply.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200"), "{reply}");
        serde_json::from_str(body).unwrap()
    }
    fn hook(&self, vendor: &str, workspace: &str, event: Value) -> Run {
        self.hook_in(vendor, workspace, &self.root(workspace), event)
    }
    fn hook_in(&self, vendor: &str, workspace: &str, root: &Path, event: Value) -> Run {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", vendor, "--state-dir"])
            .arg(self.base.join("state"))
            .args(["--workspace", workspace, "--root"])
            .arg(root)
            // The largest budget the hook allows: the default 1.5 s runs
            // out on a loaded machine before the hook reaches the daemon.
            .args(["--budget-ms", "4000"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or("").into(),
            stdout: String::from_utf8(output.stdout).unwrap(),
        }
    }
    /// A Claude Code `Write` of `file` in `workspace` before it lands.
    /// A present file is read first so this is the write itself, not the
    /// one-time refusal of a file the session has never seen.
    fn write(&self, workspace: &str, session: &str, call: &str, file: &str, text: &str) -> Run {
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
    ) -> Run {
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
    ) -> Run {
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
    ) -> Run {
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
    fn codex_patch(&self, session: &str, call: &str, patch: &str) -> Run {
        self.hook(
            "codex",
            "app",
            json!({
                "session_id": session, "turn_id": "turn-1", "transcript_path": null,
                "cwd": self.root("app"), "hook_event_name": "PreToolUse", "model": "example",
                "permission_mode": "default", "tool_name": "apply_patch",
                "tool_use_id": call, "tool_input": {"command": patch},
            }),
        )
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

fn with_live_caller(caller: &str, text: &str, check: impl FnOnce(&World)) {
    let w = World::new();
    let tree = w.root("tree");
    fs::create_dir_all(tree.join(caller).parent().unwrap()).unwrap();
    fs::write(tree.join(caller), text).unwrap();
    git(&tree, &["add", caller]);
    git(&tree, &["commit", "-qm", "add caller"]);
    fs::write(tree.join(caller), format!("{text}\n")).unwrap();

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

fn with_indexed_caller(caller: &str, text: &str, check: impl FnOnce(&World)) {
    with_live_caller(caller, text, |w| {
        let index = rusqlite::Connection::open(w.base.join("state/graph.sqlite3")).unwrap();
        index.execute_batch("BEGIN IMMEDIATE").unwrap();
        check(w);
    });
}

fn removal_after_caller_changes(change: impl FnOnce(&World)) {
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
    let w = World::new();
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
    let rows: Vec<&Value> = feed["events"].as_array().unwrap().iter().collect();
    let held: Vec<Value> = rows
        .iter()
        .filter(|row| row["refusal"] == "rename_held")
        .map(|row| json!([row["session_id"], row["peer_session_id"], row["renamed"]]))
        .collect();
    let file = "src/config.rs";
    assert_eq!(
        held,
        [
            json!(["claude-code.alice", "claude-code.bob",
                [{"file": file, "name": "parse_config", "to": "load_config"}]]),
            json!(["codex.carol", "claude-code.bob", [{"file": file, "name": "parse_config"}]]),
        ],
        "{feed}"
    );
    assert!(
        rows.iter()
            .filter(|row| row["refusal"] != "rename_held")
            .all(|row| row.get("renamed").is_none())
    );
}

#[test]
fn a_rename_with_a_peers_uncommitted_caller_is_held_once_and_a_repeat_goes_through() {
    let w = World::new();
    // Bob, in the linked worktree, writes an uncommitted caller.
    let bob = w.write("tree", "bob", "b1", "src/main.rs", CALLER);
    assert_eq!(bob.coverage, "admitted", "{}", bob.detail);
    fs::write(w.root("tree").join("src/main.rs"), CALLER).unwrap();
    let post = w.claude("tree", "bob", "b1", "src/main.rs", CALLER, "PostToolUse");
    assert_eq!(post.coverage, "observed", "{}", post.detail);

    // Alice renames parse_config. Until the index has Bob's file, her
    // write is admitted; each such attempt is reported failed.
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
        r#""parse_config" (renamed to "load_config") is used in worktree "{}" (claude-code session bob, not committed): "src/main.rs""#,
        w.root("tree").display()
    );
    assert!(
        reason.starts_with("LangSpan: rename held once."),
        "{reason}"
    );
    assert!(reason.contains(&expected), "{reason}");
    assert!(reason.contains("forwarding alias"), "{reason}");
    // A held write takes no admission: another session's write of the
    // same file, renaming nothing, is admitted at once.
    let body = CONFIG.replace("text.len() as u32", "1");
    let dave = w.write("app", "dave", "d1", "src/config.rs", &body);
    assert_eq!(dave.coverage, "admitted", "{}", dave.detail);
    w.failed("app", "dave", "d1", "src/config.rs", &body);

    // The same call delivered again gets the same answer.
    let again = w.write("app", "alice", &held.0, "src/config.rs", &renamed);
    assert_eq!(again.coverage, "held_rename", "{}", again.detail);
    // Repeated as a new call, the write goes through.
    let repeated = w.write("app", "alice", "a-repeat", "src/config.rs", &renamed);
    assert_eq!(repeated.coverage, "admitted", "{}", repeated.detail);
    assert!(repeated.stdout.is_empty(), "{}", repeated.stdout);
    w.failed("app", "alice", "a-repeat", "src/config.rs", &renamed);

    // A name no other worktree uses is renamed with no hold, the index
    // being current (it just found Bob's caller).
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

    // Codex's apply_patch, removing the name, is held for its own session.
    let patch = w.codex_patch(
        "carol",
        "c1",
        "*** Begin Patch\n*** Update File: src/config.rs\n@@\n-pub fn parse_config(text: &str) -> u32 {\n-    text.len() as u32\n-}\n-\n pub fn other_name(x: u32) -> u32 {\n*** End Patch",
    );
    assert_eq!(patch.coverage, "held_rename", "{}", patch.detail);
    let reason = patch.reason();
    assert!(
        reason.contains(r#""parse_config" (removed) is used in worktree"#),
        "{reason}"
    );

    // Deleting the whole file removes the name too (review comment
    // 4722261554): held for another session the same way.
    let deleted = w.codex_patch(
        "erin",
        "e1",
        "*** Begin Patch\n*** Delete File: src/config.rs\n*** End Patch",
    );
    assert_eq!(deleted.coverage, "held_rename", "{}", deleted.detail);
    let reason = deleted.reason();
    assert!(
        reason.contains(r#""parse_config" (removed) is used in worktree"#),
        "{reason}"
    );
    assert!(!reason.contains("other_name"), "{reason}");
    // Repeated as a new call: the rename hold is settled. A whole-file delete
    // of a present file this Codex session has never snapshotted is then
    // refused once as unread; the next call goes through.
    let unread = w.codex_patch(
        "erin",
        "e2",
        "*** Begin Patch\n*** Delete File: src/config.rs\n*** End Patch",
    );
    assert_eq!(unread.coverage, "denied_stale", "{}", unread.detail);
    let repeated = w.codex_patch(
        "erin",
        "e3",
        "*** Begin Patch\n*** Delete File: src/config.rs\n*** End Patch",
    );
    assert_eq!(repeated.coverage, "admitted", "{}", repeated.detail);

    // Issue #810: each hold is in the coordinator's event log as a
    // `rename_held` refusal of the held session, with its old and new
    // names and Bob as the peer; the same call delivered again is not
    // recorded twice, and a write that went through records none.
    let (code, text) = w.cli(&["events", "--limit", "1000", "--json"]);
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
