#![cfg(unix)]
//! Lines another session wrote recently, protected from a session that has
//! not read the file (ADR 0028), through the real hook executables and a real
//! daemon, with the file really changing on disk between each pre-tool and
//! post-tool event.

mod support;
use support::git;

use langspan::protocol::Request;
use langspan_core::{Command, Outcome};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";
const DAVE: &str = "00000000-0000-4000-8000-00000000000d";
const BOB: &str = "01a21050-2d3e-7243-a3ca-bf8517eca23c";
const ERIN: &str = "01a21050-2d3e-7243-a3ca-bf8517eca23e";
const FILE: &str = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\n";

struct Fixture {
    base: PathBuf,
    _daemon: support::Owned,
    calls: AtomicU64,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    reason: Option<String>,
    context: Option<String>,
    detail: String,
}

impl Fixture {
    /// The checkout as a Git repository with `a.txt` committed, so a shell
    /// command's snapshot is complete.
    fn new() -> Self {
        let fixture = Self::without_git();
        let root = fixture.base.join("work");
        git(&root, &["init", "--quiet", "-b", "main"]);
        git(&root, &["add", "a.txt"]);
        git(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "init",
            ],
        );
        fixture
    }
    /// The open collisions the recap of `work` and the dashboard carry.
    fn open_items(&self) -> (Vec<langspan_core::Collision>, Vec<langspan_core::Collision>) {
        let state = self.base.join("state");
        let ask =
            |command| langspan::ipc::client::call(&state, &Request::new("read", command)).unwrap();
        let recap = ask(Command::Recap {
            workspace_id: "work".into(),
            tag: None,
            since: None,
        });
        let Outcome::Recap { recap } = recap.outcome else {
            panic!("not a recap: {recap:?}")
        };
        let dashboard = ask(Command::Dashboard);
        let Outcome::Dashboard { dashboard } = dashboard.outcome else {
            panic!("not a dashboard: {dashboard:?}")
        };
        (recap.collisions.items, dashboard.collisions.items)
    }
    /// The checkout as a plain directory: Git reports no working tree, so a
    /// shell command's snapshot is incomplete.
    fn without_git() -> Self {
        let base = support::scratch_dir("ls-lines");
        fs::create_dir(base.join("work")).unwrap();
        fs::write(base.join("work/a.txt"), FILE).unwrap();
        let daemon = support::coordinator(&base.join("state"));
        Self {
            base,
            _daemon: daemon,
            calls: AtomicU64::new(0),
        }
    }
    fn path(&self) -> PathBuf {
        self.base.join("work/a.txt")
    }
    fn content(&self) -> String {
        fs::read_to_string(self.path()).unwrap()
    }
    fn call(&self) -> String {
        format!("call-{}", self.calls.fetch_add(1, Ordering::Relaxed))
    }
    fn run(&self, vendor: &str, event: &Value) -> Run {
        let output = support::hook_call(
            &self.base.join("state"),
            vendor,
            "work",
            &self.base.join("work"),
            &[],
            event,
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let reply: Option<Value> = serde_json::from_slice(&output.stdout).ok();
        let said = |field: &str| {
            let said = &reply.as_ref()?["hookSpecificOutput"][field];
            said.as_str().map(str::to_owned)
        };
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            reason: said("permissionDecisionReason"),
            context: said("additionalContext"),
        }
    }
    /// A complete shell call on `vendor`'s shell tool: the pre-tool
    /// decision, and unless it is denied, `command` really run in the
    /// checkout and the post-tool report.
    fn shell(&self, vendor: &str, session: &str, command: &str) -> Run {
        let work = self.base.join("work");
        let call = self.call();
        let mut event = match vendor {
            "codex" => json!({
                "session_id": session, "turn_id": "turn", "cwd": work,
                "hook_event_name": "PreToolUse", "tool_name": "Bash",
                "tool_use_id": format!("exec-{call}"), "tool_input": {"command": command},
            }),
            _ => json!({
                "session_id": session, "cwd": work, "hook_event_name": "PreToolUse",
                "tool_name": "Bash", "tool_use_id": call,
                "tool_input": {"command": command, "description": "test command"},
            }),
        };
        let pre = self.run(vendor, &event);
        if pre.coverage.starts_with("denied") {
            return pre;
        }
        let status = Process::new("/bin/sh")
            .args(["-c", command])
            .current_dir(&work)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{command}");
        match vendor {
            "codex" => {
                event["hook_event_name"] = json!("PostToolUse");
                event["tool_response"] = json!("");
            }
            _ => {
                event["hook_event_name"] = json!("PostToolUse");
                event["tool_response"] = json!({"stdout": "", "stderr": "", "interrupted": false});
            }
        }
        let post = self.run(vendor, &event);
        assert!(
            post.coverage.starts_with("shell_") || post.coverage == "contested",
            "{post:?}"
        );
        pre
    }
    /// Every line journal entry under the state directory made `ms` older,
    /// in the time it records.
    fn age_journal(&self, ms: u64) {
        fn walk(dir: &std::path::Path, ms: u64) -> usize {
            let mut aged = 0;
            for item in fs::read_dir(dir).unwrap() {
                let path = item.unwrap().path();
                if path.is_dir() {
                    aged += walk(&path, ms);
                    continue;
                }
                let Ok(mut entry) = serde_json::from_slice::<Value>(&fs::read(&path).unwrap())
                else {
                    continue;
                };
                if let Some(at) = entry.get("at_ms").and_then(Value::as_u64)
                    && entry.get("session_id").is_some()
                {
                    entry["at_ms"] = json!(at - ms);
                    fs::write(&path, serde_json::to_vec(&entry).unwrap()).unwrap();
                    aged += 1;
                }
            }
            aged
        }
        assert!(
            walk(&self.base.join("state/journal"), ms) > 0,
            "no entry aged"
        );
    }
    /// The one line journal entry kept, once more for each of `count`
    /// sessions the coordinator does not know, in lines not known.
    fn forge_newer_writers(&self, count: u64) {
        let below = |dir: PathBuf, name: &str| {
            let mut paths = fs::read_dir(&dir).unwrap().map(|item| item.unwrap().path());
            paths
                .find(|path| path.file_name().unwrap().to_str().unwrap().contains(name))
                .unwrap_or_else(|| panic!("no {name} in {}", dir.display()))
        };
        let dir = below(self.base.join("state/journal"), "journal-by-path");
        let dir = below(dir, "journal-path");
        let kept = below(dir.clone(), "journal-entry");
        let entry: Value = serde_json::from_slice(&fs::read(&kept).unwrap()).unwrap();
        for n in 1..=count {
            let mut newer = entry.clone();
            newer["session_id"] = json!(claude_session(&format!("ended-{n}")));
            newer["at_ms"] = json!(entry["at_ms"].as_u64().unwrap() + n);
            newer["lines"] = Value::Null;
            let copy = dir.join(format!("journal-entry-forged-{n}"));
            fs::copy(&kept, &copy).unwrap();
            fs::write(&copy, serde_json::to_vec(&newer).unwrap()).unwrap();
        }
    }
    /// A complete Claude Code tool call: its pre-tool decision, and when it
    /// is admitted, the host's write and the post-tool report.
    fn claude(
        &self,
        session: &str,
        agent: Option<&str>,
        tool: &str,
        input: Value,
        after: impl FnOnce(&str) -> String,
    ) -> Run {
        let mut event = json!({
            "session_id": session, "cwd": self.base.join("work"),
            "hook_event_name": "PreToolUse", "tool_name": tool,
            "tool_use_id": self.call(), "tool_input": input,
        });
        if let Some(agent) = agent {
            event["agent_id"] = json!(agent);
            event["agent_type"] = json!("general-purpose");
        }
        let pre = self.run("claude-code", &event);
        if pre.coverage != "admitted" {
            return pre;
        }
        fs::write(self.path(), after(&self.content())).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        let post = self.run("claude-code", &event);
        assert_eq!(post.coverage, "observed", "{post:?}");
        pre
    }
    fn edit(&self, session: &str, old: &str, new: &str) -> Run {
        self.edit_as(session, None, old, new)
    }
    fn edit_as(&self, session: &str, agent: Option<&str>, old: &str, new: &str) -> Run {
        let input = json!({"file_path": self.path(), "old_string": old, "new_string": new});
        self.claude(session, agent, "Edit", input, |text| {
            text.replacen(old, new, 1)
        })
    }
    fn write(&self, session: &str, content: &str) -> Run {
        let input = json!({"file_path": self.path(), "content": content});
        self.claude(session, None, "Write", input, |_| content.to_owned())
    }
    fn read(&self, session: &str) -> Run {
        self.run(
            "claude-code",
            &json!({
                "session_id": session, "cwd": self.base.join("work"),
                "hook_event_name": "PostToolUse", "tool_name": "Read",
                "tool_use_id": self.call(), "tool_input": {"file_path": self.path()},
            }),
        )
    }
    /// A complete Codex `apply_patch` of one hunk: `old` lines replaced by
    /// `new` lines, with the context the host would send.
    fn patch(&self, session: &str, hunk: &str, old: &str, new: &str) -> Run {
        let mut event = json!({
            "session_id": session, "turn_id": "turn", "cwd": self.base.join("work"),
            "hook_event_name": "PreToolUse", "tool_name": "apply_patch",
            "tool_use_id": format!("exec-{}", self.call()),
            "tool_input": {"command": format!(
                "*** Begin Patch\n*** Update File: a.txt\n@@\n{hunk}\n*** End Patch"
            )},
        });
        let pre = self.run("codex", &event);
        if pre.coverage != "admitted" {
            return pre;
        }
        let text = self.content();
        assert!(text.contains(old), "{text:?} lacks {old:?}");
        fs::write(self.path(), text.replacen(old, new, 1)).unwrap();
        event["hook_event_name"] = json!("PostToolUse");
        event["tool_response"] = json!("Success. Updated the following files:\nM a.txt\n");
        assert_eq!(self.run("codex", &event).coverage, "observed");
        pre
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn claude_session(id: &str) -> String {
    format!("claude-code.{id}")
}

/// Benchmark row 2c: Alice (Claude Code) wrote line 3 seconds ago; Bob
/// (Codex, no reported read) patches that line.
#[test]
fn a_codex_patch_over_a_line_another_session_just_wrote_is_refused_once_naming_the_writer() {
    let f = Fixture::new();
    assert_eq!(f.read(ALICE).coverage, "read_recorded");
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");

    let hunk = " line 2\n-alice 3\n+bob 3\n line 4";
    let refused = f.patch(BOB, hunk, "alice 3", "bob 3");
    assert_eq!(refused.coverage, "denied_unread", "{refused:?}");
    let reason = refused.reason.unwrap();
    assert!(reason.contains(&claude_session(ALICE)), "{reason}");
    assert!(reason.contains("\"a.txt\": line 3,"), "{reason}");
    assert!(reason.contains("Read the file"), "{reason}");
    assert!(f.content().contains("alice 3"), "Alice's line is kept");

    let retried = f.patch(BOB, hunk, "alice 3", "bob 3");
    assert_eq!(retried.coverage, "admitted", "{retried:?}");
    assert!(f.content().contains("bob 3"));
}

/// The same case from Claude Code: after the refusal the agent reads the
/// file, and the edit goes through.
#[test]
fn after_a_refusal_for_unread_lines_a_read_lets_the_edit_through() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let refused = f.edit(CAROL, "alice 3", "carol 3");
    assert_eq!(refused.coverage, "denied_unread", "{refused:?}");
    assert!(
        refused.reason.unwrap().contains(&claude_session(ALICE)),
        "the writer is named"
    );
    assert_eq!(f.read(CAROL).coverage, "read_recorded");
    assert_eq!(f.edit(CAROL, "alice 3", "carol 3").coverage, "admitted");
}

#[test]
fn a_session_that_read_the_current_version_is_not_refused_for_unread_lines() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(f.read(CAROL).coverage, "read_recorded");
    assert_eq!(f.edit(CAROL, "alice 3", "carol 3").coverage, "admitted");
}

#[test]
fn a_write_to_other_lines_of_the_same_file_is_admitted() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let other = f.patch(BOB, " line 4\n-line 5\n+bob 5", "line 5", "bob 5");
    assert_eq!(other.coverage, "admitted", "{other:?}");
    let below = f.patch(
        ERIN,
        " alice 3\n+erin 3.5\n line 4",
        "alice 3\n",
        "alice 3\nerin 3.5\n",
    );
    assert_eq!(below.coverage, "admitted", "{below:?}");
}

#[test]
fn written_lines_move_down_with_an_insertion_above_them() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(f.read(DAVE).coverage, "read_recorded");
    assert_eq!(
        f.edit(DAVE, "line 1\n", "new a\nnew b\nline 1\n").coverage,
        "admitted"
    );
    assert_eq!(
        f.content(),
        "new a\nnew b\nline 1\nline 2\nalice 3\nline 4\nline 5\nline 6\n"
    );
    let moved_away = f.patch(BOB, " new b\n-line 1\n+bob 1", "line 1", "bob 1");
    assert_eq!(moved_away.coverage, "admitted", "{moved_away:?}");
    let carol = f.edit(CAROL, "alice 3", "carol 3");
    assert_eq!(carol.coverage, "denied_unread", "{carol:?}");
    let reason = carol.reason.unwrap();
    assert!(reason.contains("\"a.txt\": line 5,"), "{reason}");
    assert!(reason.contains(&claude_session(ALICE)), "{reason}");
    assert!(
        !reason.contains(&claude_session(DAVE)),
        "Dave's lines are not changed: {reason}"
    );
}

#[test]
fn a_whole_file_write_over_fresh_lines_is_refused_once_and_one_keeping_them_is_not() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(f.read(DAVE).coverage, "read_recorded");
    let keeping = f.write(DAVE, &f.content().replace("line 6", "dave 6"));
    assert_eq!(keeping.coverage, "admitted", "{keeping:?}");
    let stale = f.write(CAROL, "carol's file\n");
    assert_eq!(stale.coverage, "denied_stale", "{stale:?}");
    assert!(f.content().contains("alice 3"));
    let replacing = f.write(CAROL, "carol's file\n");
    assert_eq!(replacing.coverage, "admitted", "{replacing:?}");
    assert_eq!(f.content(), "carol's file\n");
}

/// A Claude Code subagent is a session of its own: its fresh lines are
/// protected from its parent, which has not read the file, and its own
/// next edit of them is not refused.
#[test]
fn a_subagents_lines_are_its_own_sessions() {
    let f = Fixture::new();
    let sub = Some("agent-one");
    assert_eq!(
        f.edit_as(ALICE, sub, "line 3", "sub 3").coverage,
        "admitted"
    );
    assert_eq!(
        f.edit_as(ALICE, sub, "sub 3", "sub 3b").coverage,
        "admitted"
    );
    let parent = f.edit(ALICE, "sub 3b", "parent 3");
    assert_eq!(parent.coverage, "denied_unread", "{parent:?}");
    let reason = parent.reason.unwrap();
    assert!(
        reason.contains(&format!("{}.agent-one", claude_session(ALICE))),
        "the subagent's own session is named: {reason}"
    );
}

/// A host that delivers one PreToolUse twice (same tool-call ID, same
/// input) gets the same answer both times: the retry rule is same request
/// ID and same input, same outcome. The refusal itself records what the
/// session was told, which must not make the second delivery a different
/// request under the same ID.
#[test]
fn a_redelivered_pre_tool_event_after_a_refusal_for_unread_lines_is_refused_again() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let event = json!({
        "session_id": CAROL, "cwd": f.base.join("work"),
        "hook_event_name": "PreToolUse", "tool_name": "Edit",
        "tool_use_id": "toolu_redelivered",
        "tool_input": {"file_path": f.path(), "old_string": "alice 3", "new_string": "carol 3"},
    });
    let first = f.run("claude-code", &event);
    assert_eq!(first.coverage, "denied_unread", "{first:?}");
    let again = f.run("claude-code", &event);
    assert_eq!(again.coverage, "denied_unread", "{again:?}");
    assert_eq!(again.reason, first.reason);
    assert!(f.content().contains("alice 3"), "Alice's line is kept");

    assert_eq!(f.read(DAVE).coverage, "read_recorded");
    assert_eq!(f.edit(ALICE, "line 5", "alice 5").coverage, "admitted");
    let mut stale = event.clone();
    stale["session_id"] = json!(DAVE);
    stale["tool_use_id"] = json!("toolu_redelivered_stale");
    stale["tool_input"] =
        json!({"file_path": f.path(), "old_string": "line 6", "new_string": "dave 6"});
    let first = f.run("claude-code", &stale);
    assert_eq!(first.coverage, "denied_stale", "{first:?}");
    let again = f.run("claude-code", &stale);
    assert_eq!(again.coverage, "denied_stale", "{again:?}");
    assert_eq!(again.reason, first.reason);
}

/// Issue #23: a shell `> path` from a session with no recorded version of
/// the file, over a line another live session wrote seconds ago, is refused
/// once, naming that session; the same command run again is admitted.
#[test]
fn a_shell_overwrite_of_a_peers_fresh_line_is_refused_once_naming_the_writer() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let command = "printf 'bob\\n' > a.txt";
    let refused = f.shell("codex", BOB, command);
    assert_eq!(refused.coverage, "denied_unread", "{refused:?}");
    let reason = refused.reason.unwrap();
    assert!(reason.contains(&claude_session(ALICE)), "{reason}");
    assert!(reason.contains("\"a.txt\": line 3,"), "{reason}");
    assert!(!reason.contains("alice 3"), "no line text: {reason}");
    assert!(f.content().contains("alice 3"), "Alice's line is kept");

    let retried = f.shell("codex", BOB, command);
    assert_eq!(retried.coverage, "admitted", "{retried:?}");
    assert_eq!(f.content(), "bob\n");
}

/// The other shell forms on each host: `tee` (Claude Code `Bash`) and
/// `sed -i` (Codex `Bash`) may change any line, so every recent line of the
/// peer is named; a Claude Code `Bash` session is refused for `>` too.
#[test]
fn tee_and_sed_on_every_host_shell_are_refused_once_over_a_peers_fresh_lines() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(f.edit(ALICE, "line 5", "alice 5").coverage, "admitted");
    for (vendor, session, command) in [
        ("claude-code", CAROL, "printf 'x\\n' | tee a.txt"),
        ("codex", BOB, "sed -i.bak 's/line 1/one/' a.txt"),
        ("claude-code", ERIN, "printf 'x\\n' > a.txt"),
    ] {
        let refused = f.shell(vendor, session, command);
        assert_eq!(refused.coverage, "denied_unread", "{vendor}: {refused:?}");
        let reason = refused.reason.unwrap();
        assert!(reason.contains("LangSpan unread lines."), "{reason}");
        assert!(reason.contains(&claude_session(ALICE)), "{reason}");
        assert!(
            reason.contains("\"a.txt\": lines 3, 5,"),
            "every recent line of hers is named: {reason}"
        );
        assert!(f.content().contains("alice 3"), "{vendor}");
    }
}

/// Issue #24: a `cat` heredoc names its target, so it is refused for
/// another session's recent lines like any `> path`. One the parser cannot
/// be sure of still gets no decision and is compared after it runs.
#[test]
fn a_heredoc_write_over_a_peers_lines_is_refused_and_an_unsure_one_gets_no_decision() {
    let f = Fixture::new();
    for vendor in ["claude-code", "codex"] {
        fs::write(f.path(), FILE).unwrap();
        assert_eq!(f.read(ALICE).coverage, "read_recorded");
        assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
        let stale = f.shell(vendor, BOB, "cat > a.txt <<'EOF'\nbob's file\nEOF");
        assert_eq!(stale.coverage, "denied_stale", "{vendor}: {stale:?}");
        assert!(f.content().contains("alice 3"), "{vendor}");
        let mut run = f.shell(vendor, BOB, "cat > a.txt <<'EOF'\nbob's file\nEOF");
        if run.coverage == "denied_stale" {
            run = f.shell(vendor, BOB, "cat > a.txt <<'EOF'\nbob's file\nEOF");
        }
        match run.coverage.as_str() {
            "denied_unread" => {
                assert!(run.reason.unwrap().contains(&claude_session(ALICE)));
                assert!(f.content().contains("alice 3"), "{vendor}");
            }
            "admitted" => assert_eq!(f.content(), "bob's file\n"),
            other => panic!("{vendor}: unexpected {other}: {run:?}"),
        }
    }
    let run = f.shell("codex", BOB, "cat > a.txt <<EOF\n$HOME\nEOF");
    assert_eq!(run.coverage, "shell_observing", "{run:?}");
    assert!(run.reason.is_none(), "{run:?}");
    assert!(run.detail.contains("write set unknown"), "{run:?}");
}

/// `Write` states the whole new content: one that keeps another
/// session's lines and only appends changes none of them.
#[test]
fn a_write_that_keeps_a_peers_lines_and_appends_is_admitted() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(f.read(CAROL).coverage, "read_recorded");
    let appended = format!("{}carol 7\n", f.content());
    let run = f.write(CAROL, &appended);
    assert_eq!(run.coverage, "admitted", "{run:?}");
    assert_eq!(f.content(), appended);
    let stale = f.write(DAVE, "dave's file\n");
    assert_eq!(stale.coverage, "denied_stale", "{stale:?}");
    assert!(f.content().contains("alice 3"));
    let overwriting = f.write(DAVE, "dave's file\n");
    assert_eq!(overwriting.coverage, "admitted", "{overwriting:?}");
    assert_eq!(f.content(), "dave's file\n");
}

#[test]
fn lines_older_than_thirty_minutes_refuse_nothing() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    f.age_journal(30 * 60 * 1000 + 1_000);
    let run = f.shell("codex", BOB, "printf 'bob\\n' > a.txt");
    assert_eq!(run.coverage, "admitted", "{run:?}");
}

#[test]
fn lines_of_an_ended_session_refuse_nothing() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let ended = f.run(
        "claude-code",
        &json!({
            "session_id": ALICE, "transcript_path": "/dev/null", "cwd": f.base.join("work"),
            "hook_event_name": "SessionEnd", "reason": "other",
        }),
    );
    assert!(!ended.coverage.starts_with("denied"), "{ended:?}");
    let run = f.shell("codex", BOB, "printf 'bob\\n' > a.txt");
    assert_eq!(run.coverage, "admitted", "{run:?}");
}

/// An admission names at most 64 writers: ended ones, however recent and
/// however many, do not take the place of a live one.
#[test]
fn lines_of_a_live_session_are_protected_behind_65_newer_ended_ones() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    f.forge_newer_writers(65);
    let run = f.shell("codex", BOB, "printf 'bob\\n' > a.txt");
    assert_eq!(run.coverage, "denied_unread", "{run:?}");
    let reason = run.reason.unwrap();
    assert!(reason.contains(&claude_session(ALICE)), "{reason}");
}

/// When the coordinator does not say who is live, the live writer may be cut
/// behind newer ended ones: the write goes through, and says what is not known.
#[test]
fn a_cut_made_without_knowing_who_is_live_is_told() {
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    f.forge_newer_writers(65);
    fail_questions_by_name(&f.base.join("state"));
    let run = f.shell("codex", BOB, "printf 'bob\\n' > a.txt");
    assert_eq!(run.coverage, "admitted", "{run:?}");
    assert!(run.detail.contains("planted"), "{run:?}");
    let told = run.context.unwrap();
    assert!(told.contains("did not say which still work"), "{told}");
}

/// Stand between the coordinator at `state` and its callers: a question
/// that starts at a named record, which asks who is live, gets an error.
fn fail_questions_by_name(state: &Path) {
    let socket = state.join("daemon.sock");
    let real = state.join("real.sock");
    fs::rename(&socket, &real).unwrap();
    let proxy = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let frame = |stream: &UnixStream| {
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    };
    std::thread::spawn(move || {
        for stream in proxy.incoming() {
            let mut stream = stream.unwrap();
            let asked = frame(&stream);
            if asked.is_empty() {
                continue;
            }
            let mut daemon = UnixStream::connect(&real).unwrap();
            daemon.write_all(asked.as_bytes()).unwrap();
            let mut reply = frame(&daemon);
            if asked.contains(":0+0+0:") {
                let mut failed: Value = serde_json::from_str(&reply).unwrap();
                failed["outcome"] = serde_json::to_value(langspan_core::Outcome::Error {
                    code: "storage".into(),
                    message: "planted".into(),
                })
                .unwrap();
                reply = format!("{failed}\n");
            }
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
}

/// A shell write whose snapshot is incomplete gives no decision, never a
/// denial, and says why.
#[test]
fn a_shell_write_with_an_incomplete_snapshot_gives_no_decision_and_says_why() {
    let f = Fixture::without_git();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let run = f.shell("codex", BOB, "printf 'bob\\n' > a.txt");
    assert_eq!(run.coverage, "shell_unobserved", "{run:?}");
    assert!(run.reason.is_none(), "{run:?}");
    assert!(
        run.detail
            .contains("no decision; workspace snapshot incomplete ("),
        "{run:?}"
    );
}

/// `langspan collisions` (roadmap B19) through the real CLI and daemon: an
/// `unread_lines` refusal is an open item naming both sessions, and the
/// refused session's admitted retry resolves it. Read from the event log by
/// the daemon, so this needs the process and the store, not just the core.
#[test]
fn an_unread_lines_refusal_is_an_open_collision_until_the_retry_is_admitted() {
    let f = Fixture::new();
    let collisions = |open: bool| -> Value {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["collisions", "work", "--json", "--state-dir"])
            .arg(f.base.join("state"));
        if open {
            command.arg("--open");
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        let answer = &answer["outcome"];
        assert_eq!(answer["type"], "collisions", "{answer}");
        answer["list"].clone()
    };
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    let refused = f.edit(CAROL, "alice 3", "carol 3");
    assert_eq!(refused.coverage, "denied_unread");
    let list = collisions(true);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{list}");
    assert_eq!(items[0]["kind"], "unread_lines");
    assert_eq!(items[0]["state"], "open");
    assert_eq!(
        items[0]["sessions"],
        json!([claude_session(CAROL), claude_session(ALICE)])
    );
    assert!(items[0]["id"].as_str().unwrap().starts_with("c-"));
    let (recap, dashboard) = f.open_items();
    assert_eq!(recap.len(), 1, "{recap:?}");
    assert_eq!(recap[0].id, items[0]["id"].as_str().unwrap());
    assert_eq!(dashboard, recap);
    assert_eq!(f.read(CAROL).coverage, "read_recorded");
    assert_eq!(f.edit(CAROL, "alice 3", "carol 3").coverage, "admitted");
    assert_eq!(collisions(true)["items"], json!([]));
    let (recap, dashboard) = f.open_items();
    assert!(
        recap.is_empty() && dashboard.is_empty(),
        "{recap:?} {dashboard:?}"
    );
    let all = collisions(false);
    assert_eq!(all["items"][0]["state"], "resolved", "{all}");
}

/// `langspan collision resolve` through the real CLI and daemon: the open
/// item is marked resolved with the resolver recorded, a retry of the same
/// request appends nothing, and an unlisted ID is refused with the hint.
/// Read from and written to the event log, so this needs the process and
/// the store, not just the core.
#[test]
fn collision_resolve_marks_an_open_item_resolved_once_and_refuses_an_unknown_id() {
    let f = Fixture::new();
    let cli = |args: &[&str]| -> (Option<i32>, Value) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(args)
            .arg("--json")
            .arg("--state-dir")
            .arg(f.base.join("state"))
            .output()
            .unwrap();
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code(), answer["outcome"].clone())
    };
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(
        f.edit(CAROL, "alice 3", "carol 3").coverage,
        "denied_unread"
    );
    let (_, list) = cli(&["collisions", "work", "--open"]);
    let id = list["list"]["items"][0]["id"].as_str().unwrap().to_owned();
    let resolver = claude_session(ALICE);
    let resolve = || {
        cli(&[
            "collision",
            "resolve",
            "work",
            &id,
            "--request-id",
            "resolve-1",
            "--session",
            &resolver,
        ])
    };
    let (code, resolved) = resolve();
    assert_eq!(code, Some(0), "{resolved}");
    assert_eq!(resolved["type"], "collision_resolved");
    assert_eq!(resolved["collision"]["state"], "resolved");
    assert_eq!(resolved["collision"]["resolved_by"], json!(resolver));
    let (_, open) = cli(&["collisions", "work", "--open"]);
    assert_eq!(open["list"]["items"], json!([]));
    let (_, all) = cli(&["collisions", "work"]);
    assert_eq!(all["list"]["items"][0]["state"], "resolved", "{all}");
    assert_eq!(all["list"]["items"][0]["resolved_by"], json!(resolver));
    let (code, again) = resolve();
    assert_eq!(code, Some(0), "{again}");
    assert_eq!(again, resolved);
    let (_, events) = cli(&["events", "--limit", "1000"]);
    let recorded = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|recorded| recorded["event"]["type"] == "collision_resolved")
        .count();
    assert_eq!(recorded, 1, "{events}");
    let (code, unknown) = cli(&[
        "collision",
        "resolve",
        "work",
        "c-0",
        "--request-id",
        "resolve-2",
    ]);
    assert_ne!(code, Some(0), "{unknown}");
    assert_eq!(unknown["code"], "unknown_collision");
    assert!(
        unknown["message"]
            .as_str()
            .unwrap()
            .contains("langspan collisions work"),
        "{unknown}"
    );
}

/// `langspan_collisions` over the real MCP stdio adapter and daemon: the
/// open item a hook refusal made is the one the CLI lists. Needs the
/// adapter process, the daemon and the store, not just the core.
#[tokio::test]
async fn the_mcp_collisions_tool_lists_the_open_item_a_refusal_made() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let f = Fixture::new();
    assert_eq!(f.edit(ALICE, "line 3", "alice 3").coverage, "admitted");
    assert_eq!(
        f.edit(CAROL, "alice 3", "carol 3").coverage,
        "denied_unread"
    );
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("mcp")
        .arg("--state-dir")
        .arg(f.base.join("state"));
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    let ask = |open_only: bool| {
        let arguments = json!({"workspace_id": "work", "open_only": open_only});
        let request = CallToolRequestParams::new("langspan_collisions")
            .with_arguments(arguments.as_object().unwrap().clone());
        client.call_tool(request)
    };
    let answer = ask(true).await.unwrap();
    assert_eq!(answer.is_error, Some(false), "{answer:?}");
    let list = &answer.structured_content.unwrap()["outcome"]["list"];
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["items"][0]["kind"], "unread_lines");
    assert_eq!(list["items"][0]["state"], "open");
    let cli = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["collisions", "work", "--open", "--json", "--state-dir"])
        .arg(f.base.join("state"))
        .output()
        .unwrap();
    let cli: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(*list, cli["outcome"]["list"], "the same list as the CLI");
    let id = list["items"][0]["id"].clone();
    let arguments = json!({"request_id": "mcp-resolve-1", "workspace_id": "work",
        "collision_id": id, "session_id": "claude-code.resolver"});
    let request = CallToolRequestParams::new("langspan_collision_resolve")
        .with_arguments(arguments.as_object().unwrap().clone());
    let resolved = client.call_tool(request).await.unwrap();
    assert_eq!(resolved.is_error, Some(false), "{resolved:?}");
    let collision = &resolved.structured_content.unwrap()["outcome"]["collision"];
    assert_eq!(collision["state"], "resolved", "{collision}");
    assert_eq!(collision["resolved_by"], "claude-code.resolver");
    let answer = ask(true).await.unwrap();
    let list = &answer.structured_content.unwrap()["outcome"]["list"];
    assert_eq!(list["items"], json!([]), "{list}");
    client.cancel().await.unwrap();
}
