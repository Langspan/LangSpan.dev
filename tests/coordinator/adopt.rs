#![cfg(unix)]
//! A session that continues an ended session's task takes over its
//! uncommitted work (issue #161), through the real hook executable, a real
//! daemon, a real Git repository and a real process standing in for the
//! ended session's host.

use crate::support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command as Process, Output, Stdio},
    time::{Duration, Instant},
};

const ALICE: &str = "00000000-0000-4000-8000-0000000000a1";
const BOB: &str = "00000000-0000-4000-8000-0000000000b2";
const CAROL: &str = "00000000-0000-4000-8000-0000000000c3";
const DAVE: &str = "00000000-0000-4000-8000-0000000000d4";
const TASK: &str = "Fix the upload handler";

fn id(session: &str) -> String {
    format!("claude-code.{session}")
}

struct Fixture {
    base: PathBuf,
    daemon: Option<support::Owned>,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    context: Option<String>,
    reason: Option<String>,
}

fn numbered() -> String {
    (1..=20).map(|n| format!("line {n}\n")).collect()
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-adopt");
        let work = base.join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("a.txt"), "alpha\n").unwrap();
        fs::write(work.join("b.txt"), "beta\n").unwrap();
        fs::write(work.join("shared.txt"), numbered()).unwrap();
        git(&work, &["init", "-q"]);
        git(&work, &["config", "user.name", "Owner"]);
        git(&work, &["config", "user.email", "owner@example.invalid"]);
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "start"]);
        let mut fixture = Self { base, daemon: None };
        fixture.start_daemon();
        fixture
    }

    fn start_daemon(&mut self) {
        self.daemon = Some(support::coordinator(&self.state()));
    }

    fn restart_daemon(&mut self) {
        self.daemon.take();
        let _ = fs::remove_file(self.state().join("daemon.sock"));
        self.start_daemon();
    }

    fn state(&self) -> PathBuf {
        self.base.join("state")
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn hook(&self, event: Value) -> Run {
        let mut command =
            support::hook_command(&self.state(), "claude-code", "work", &self.work(), &[]);
        command
            .env("LANGSPAN_TEST_HOOK_BUDGET_MS", "20000")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        let output = support::hook_output(&mut command, &event);
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        let said = |field: &str| {
            let text = reply["hookSpecificOutput"][field].as_str();
            text.map(str::to_owned)
        };
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            context: said("additionalContext"),
            reason: said("permissionDecisionReason"),
        }
    }

    fn lifecycle(&self, session: &str, name: &str, prompt: Option<&str>) -> Run {
        let mut event = json!({
            "session_id": session, "transcript_path": "/dev/null", "cwd": self.work(),
            "hook_event_name": name,
        });
        match name {
            "SessionStart" => event["source"] = json!("startup"),
            "SessionEnd" => event["reason"] = json!("other"),
            _ => event["prompt"] = json!(prompt.unwrap_or("continue")),
        }
        self.hook(event)
    }

    fn edit(&self, session: &str, call: &str, file: &str, old: &str, new: &str) {
        self.edit_as(session, None, call, file, old, new);
    }

    /// An edit by `session`, or by its subagent `agent` when given.
    fn edit_as(
        &self,
        session: &str,
        agent: Option<&str>,
        call: &str,
        file: &str,
        old: &str,
        new: &str,
    ) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "old_string": old, "new_string": new});
        let event = |phase: &str| {
            let mut event = json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": "Edit", "tool_use_id": call, "tool_input": input,
            });
            if phase == "PostToolUse" {
                event["tool_response"] = json!({"filePath": path});
            }
            if let Some(agent) = agent {
                event["agent_id"] = json!(agent);
                event["agent_type"] = json!("general-purpose");
            }
            event
        };
        let pre = self.hook(event("PreToolUse"));
        assert_eq!(pre.coverage, "admitted", "{pre:?}");
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains(old), "{file} lacks {old:?}");
        fs::write(&path, content.replacen(old, new, 1)).unwrap();
        let post = self.hook(event("PostToolUse"));
        assert_eq!(post.coverage, "observed", "{post:?}");
    }

    fn bash(&self, session: &str, phase: &str, call: &str, command: &str) -> Run {
        self.bash_as(session, None, phase, call, command)
    }

    fn bash_as(
        &self,
        session: &str,
        agent: Option<&str>,
        phase: &str,
        call: &str,
        command: &str,
    ) -> Run {
        let mut event = json!({
            "session_id": session, "cwd": self.work(), "hook_event_name": phase,
            "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": command, "description": "test command"},
            "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
        });
        if let Some(agent) = agent {
            event["agent_id"] = json!(agent);
            event["agent_type"] = json!("general-purpose");
        }
        self.hook(event)
    }

    /// A whole Bash call that runs `langspan ARGS` in the checkout: the
    /// pre hook, the command, and the post hook.
    fn langspan(&self, session: &str, call: &str, args: &str) -> Output {
        self.langspan_as(session, None, call, args)
    }

    fn langspan_as(&self, session: &str, agent: Option<&str>, call: &str, args: &str) -> Output {
        self.langspan_env(session, agent, call, args, &[])
    }

    fn langspan_env(
        &self,
        session: &str,
        agent: Option<&str>,
        call: &str,
        args: &str,
        env: &[(&str, &str)],
    ) -> Output {
        let command = format!(
            "'{}' --state-dir '{}' {args}",
            env!("CARGO_BIN_EXE_langspan"),
            self.state().display()
        );
        let pre = self.bash_as(session, agent, "PreToolUse", call, &command);
        assert!(!pre.coverage.starts_with("denied"), "{pre:?}");
        let output = Process::new("/bin/sh")
            .args(["-c", &command])
            .current_dir(self.work())
            .env("LANGSPAN_AUTOSTART", "off")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        self.bash_as(session, agent, "PostToolUse", call, &command);
        output
    }

    fn status_mine(&self, session: &str, call: &str) -> Value {
        let output = self.langspan(session, call, "status --mine --json");
        assert!(output.status.success(), "{}", said(&output));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn cli(&self, args: &[&str]) -> Output {
        Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.state())
            .args(args)
            .output()
            .unwrap()
    }

    fn adoptions(&self) -> usize {
        let output = self.cli(&["events", "--json"]);
        assert!(output.status.success(), "{}", said(&output));
        String::from_utf8_lossy(&output.stdout)
            .matches("\"session_adopted\"")
            .count()
    }

    /// A process standing in for `session`'s host, attached as its own.
    fn host(&self, session: &str) -> Child {
        let host = Process::new("sleep")
            .arg("120")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let attached = self.cli(&[
            "session",
            "attach-pid",
            &id(session),
            &host.id().to_string(),
            "--request-id",
            &format!("attach-{session}"),
        ]);
        assert!(attached.status.success(), "{}", said(&attached));
        host
    }

    /// Kill `host` and wait until the daemon has seen its process exit.
    fn kill(&self, mut host: Child, session: &str) {
        host.kill().unwrap();
        host.wait().unwrap();
        let session_id = id(session);
        support::wait_for("the exit was observed", Duration::from_secs(30), || {
            let request = langspan::protocol::Request::new("read", langspan_core::Command::Status);
            let outcome = langspan::ipc::client::call(&self.state(), &request)
                .map_err(|error| error.to_string())?
                .outcome;
            let state = match outcome {
                langspan_core::Outcome::Status { state, .. } => state,
                other => panic!("{other:?}"),
            };
            if state
                .session_liveness()
                .get(&session_id)
                .is_some_and(|liveness| liveness.status == langspan_core::LivenessStatus::Exited)
            {
                Ok(())
            } else {
                Err("session still alive".into())
            }
        });
    }

    fn status(&self) -> String {
        git(&self.work(), &["status", "--porcelain=v1"])
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.daemon.take();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn owners(status: &Value) -> Vec<(String, String)> {
    status["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["path"].as_str().unwrap().to_owned(),
                file["owner"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn pair(path: &str, owner: &str) -> (String, String) {
    (path.to_owned(), owner.to_owned())
}

#[test]
fn a_session_continuing_a_killed_sessions_task_is_told_once_adopts_its_work_and_commits_exactly_it()
{
    let mut f = Fixture::new();
    f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
    let alices_host = f.host(ALICE);
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(ALICE, "alice-2", "b.txt", "beta", "beta, by Alice");
    f.edit(
        ALICE,
        "alice-3",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.edit(
        CAROL,
        "carol-1",
        "shared.txt",
        "line 18\n",
        "line 18, by Carol\n",
    );
    f.kill(alices_host, ALICE);

    let start = f.lifecycle(BOB, "SessionStart", None);
    let context = start.context.unwrap_or_default();
    let told = format!(
        "Session {} ended and left uncommitted work in this checkout",
        id(ALICE)
    );
    assert!(context.contains(&told), "{context}");
    assert!(context.contains(TASK), "{context}");
    assert!(
        context.contains(&format!("langspan adopt -- {}", id(ALICE))),
        "{context}"
    );
    assert!(
        !context.contains(&format!("Session {} ended", id(CAROL))),
        "{context}"
    );
    let again = f.lifecycle(BOB, "UserPromptSubmit", Some("carry on"));
    assert!(
        !again.context.unwrap_or_default().contains(&told),
        "told only once"
    );
    assert_eq!(owners(&f.status_mine(BOB, "bob-1")), Vec::new());

    let adopted = f.langspan(BOB, "bob-2", &format!("adopt {}", id(ALICE)));
    let text = said(&adopted);
    assert!(adopted.status.success(), "{text}");
    assert!(text.contains("adopted the uncommitted work"), "{text}");
    assert!(text.contains("a.txt, b.txt, shared.txt"), "{text}");
    assert_eq!(f.adoptions(), 1);

    let expected = vec![
        pair("a.txt", "mine"),
        pair("b.txt", "mine"),
        pair("shared.txt", "mixed"),
    ];
    let mine = f.status_mine(BOB, "bob-3");
    assert_eq!(owners(&mine), expected, "{mine}");
    let shown = |f: &Fixture| {
        let status = String::from_utf8(f.cli(&["status"]).stdout).unwrap();
        assert!(
            status.contains(&format!(
                "session {} took over the uncommitted work of ended session {}",
                id(BOB),
                id(ALICE)
            )),
            "{status}"
        );
    };
    shown(&f);
    f.restart_daemon();
    shown(&f);
    assert_eq!(owners(&f.status_mine(BOB, "bob-4")), expected);
    let again = f.langspan(BOB, "bob-5", &format!("adopt -- {}", id(ALICE)));
    assert!(again.status.success(), "{}", said(&again));
    assert!(
        said(&again).contains("had already adopted"),
        "{}",
        said(&again)
    );
    assert_eq!(f.adoptions(), 1);

    let committed = f.langspan(BOB, "bob-6", "commit --mine -m 'Alice and Bob'");
    assert!(committed.status.success(), "{}", said(&committed));
    let head = git(&f.work(), &["show", "--name-only", "--format=%s", "HEAD"]);
    assert_eq!(
        head.trim(),
        "Alice and Bob\n\na.txt\nb.txt\nshared.txt",
        "{head}"
    );
    let shared = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert!(shared.contains("line 2, by Alice\n"), "{shared}");
    assert!(!shared.contains("by Carol"), "{shared}");
    assert_eq!(f.status(), " M shared.txt\n");
    let carols = f.status_mine(CAROL, "carol-2");
    assert_eq!(
        owners(&carols),
        vec![pair("shared.txt", "mine")],
        "{carols}"
    );
}

/// Issue #729, through the real hook, daemon and Git, because what is
/// verified is the journal on disk and the commit Git makes: `commit --mine
/// --same-task` commits the lines of an ended session of the same task, and
/// leaves an ended session of another task and a live one of the same task
/// as they are; `--adopt SESSION` then takes the other task's by name.
#[test]
fn commit_mine_takes_over_an_ended_same_task_sessions_lines_and_no_live_sessions() {
    let f = Fixture::new();
    f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(DAVE, "UserPromptSubmit", Some("Write the release notes"));
    f.edit(DAVE, "dave-1", "b.txt", "beta", "beta, by Dave");
    f.lifecycle(DAVE, "SessionEnd", None);
    f.lifecycle(CAROL, "UserPromptSubmit", Some(TASK));
    f.edit(
        CAROL,
        "carol-1",
        "shared.txt",
        "line 18\n",
        "line 18, by Carol\n",
    );
    f.lifecycle(BOB, "UserPromptSubmit", Some(TASK));

    let committed = f.langspan(
        BOB,
        "bob-1",
        "commit --mine --same-task -m 'Alice, for Bob'",
    );
    let text = said(&committed);
    assert!(committed.status.success(), "{text}");
    assert!(
        text.contains(&format!(
            "Session {} adopted the uncommitted work of ended session {}. Reason: both sessions have the same task line.",
            id(BOB),
            id(ALICE)
        )),
        "{text}"
    );
    let head = git(&f.work(), &["show", "--name-only", "--format=%s", "HEAD"]);
    assert_eq!(head.trim(), "Alice, for Bob\n\na.txt", "{head}");
    assert_eq!(f.status(), " M b.txt\n M shared.txt\n");
    assert_eq!(f.adoptions(), 1);
    let carols = f.status_mine(CAROL, "carol-2");
    assert_eq!(
        owners(&carols),
        vec![pair("shared.txt", "mine")],
        "{carols}"
    );

    let again = f.langspan(BOB, "bob-2", "commit --mine --same-task -m again --json");
    assert!(again.status.success(), "{}", said(&again));
    let report: Value = serde_json::from_slice(&again.stdout).unwrap();
    assert_eq!(report["result"], "nothing_to_commit", "{report}");
    assert!(report.get("adopted").is_none(), "{report}");

    let named = f.langspan(
        BOB,
        "bob-3",
        &format!(
            "commit --mine --adopt {} -m 'Dave, for Bob' --json",
            id(DAVE)
        ),
    );
    assert!(named.status.success(), "{}", said(&named));
    let report: Value = serde_json::from_slice(&named.stdout).unwrap();
    assert_eq!(report["adopted"][0]["from"], id(DAVE), "{report}");
    assert_eq!(report["paths"], json!(["b.txt"]), "{report}");
    assert_eq!(f.status(), " M shared.txt\n");
    assert_eq!(f.adoptions(), 2);
}

#[test]
fn adopting_a_live_session_is_refused_and_changes_nothing() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let before = owners(&f.status_mine(BOB, "bob-2"));
    let refused = f.langspan(BOB, "bob-3", &format!("adopt {}", id(ALICE)));
    let text = said(&refused);
    assert!(!refused.status.success(), "{text}");
    assert!(text.contains("session_live"), "{text}");
    assert_eq!(f.adoptions(), 0);
    assert_eq!(owners(&f.status_mine(BOB, "bob-4")), before);
    assert_eq!(before, vec![pair("b.txt", "mine")]);
    let alices = f.status_mine(ALICE, "alice-2");
    assert_eq!(owners(&alices), vec![pair("a.txt", "mine")]);
}

#[tokio::test]
async fn the_mcp_tool_adopts_an_ended_sessions_work_and_a_retry_is_safe() {
    use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_langspan"));
    command
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("mcp")
        .arg("--state-dir")
        .arg(f.state())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    let client = ().serve(TokioChildProcess::new(command).unwrap()).await.unwrap();
    for (attempt, result, paths) in [
        ("adopt-1", "adopted", json!(["a.txt"])),
        ("adopt-2", "already_adopted", json!([])),
    ] {
        let request = CallToolRequestParams::new("langspan_adopt").with_arguments(
            json!({"request_id": attempt, "session_id": id(BOB), "from": id(ALICE)})
                .as_object()
                .unwrap()
                .clone(),
        );
        let reply = tokio::time::timeout(Duration::from_secs(60), client.call_tool(request))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reply.is_error, Some(false), "{reply:?}");
        let value = reply.structured_content.unwrap();
        assert_eq!(value["result"], result, "{value}");
        assert_eq!(value["paths"], paths, "{value}");
    }
    client.cancel().await.unwrap();
    let mine = f.status_mine(BOB, "bob-2");
    assert_eq!(
        owners(&mine),
        vec![pair("a.txt", "mine"), pair("b.txt", "mine")],
        "{mine}"
    );
}

/// `adopt` with `--json`, as `session`, with `request_id`.
fn adopt_json(f: &Fixture, session: &str, from: &str, request_id: &str) -> Output {
    let work = f.work();
    f.cli(&[
        "adopt",
        &id(from),
        "--session",
        &id(session),
        "--request-id",
        request_id,
        "--root",
        work.to_str().unwrap(),
        "--json",
    ])
}

/// A retry of an adoption's request ID is decided again: once the ended
/// session has resumed and written more, the retry is refused and credits
/// none of its new lines (review of #176).
#[test]
fn a_retried_adoption_after_the_ended_session_resumes_is_refused_and_moves_nothing() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(BOB, "SessionStart", None);
    let first = adopt_json(&f, BOB, ALICE, "adopt-once");
    assert!(first.status.success(), "{}", said(&first));
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");

    f.lifecycle(ALICE, "UserPromptSubmit", Some("carry on"));
    f.edit(ALICE, "alice-2", "b.txt", "beta", "beta, by Alice");

    let retry = adopt_json(&f, BOB, ALICE, "adopt-once");
    let text = said(&retry);
    assert!(!retry.status.success(), "{text}");
    assert!(text.contains("session_live"), "{text}");
    assert_eq!(
        owners(&f.status_mine(BOB, "bob-1")),
        vec![pair("a.txt", "mine")]
    );
    assert_eq!(
        owners(&f.status_mine(ALICE, "alice-3")),
        vec![pair("b.txt", "mine")]
    );
}

/// Ending a session does not end its subagents: adopting it credits its
/// own lines and leaves a still-running subagent's lines with that
/// subagent (review of #176).
#[test]
fn adopting_an_ended_session_leaves_its_live_subagents_lines_with_the_subagent() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit_as(
        ALICE,
        Some("agent-one"),
        "alice-sub-1",
        "b.txt",
        "beta",
        "beta, by the subagent",
    );
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(BOB, "SessionStart", None);
    let adopted = adopt_json(&f, BOB, ALICE, "adopt-parent");
    assert!(adopted.status.success(), "{}", said(&adopted));
    let report: Value = serde_json::from_slice(&adopted.stdout).unwrap();
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");
    assert_eq!(
        owners(&f.status_mine(BOB, "bob-1")),
        vec![pair("a.txt", "mine")]
    );
}

/// An adopter that ends after the coordinator records its adoption but
/// before the line journal is rewritten leaves the original session's lines
/// under that session. Adopting the adopter credits them too, so the
/// successor's `commit --mine` takes all of the work (review of #176).
#[test]
fn adopting_an_adopter_that_ended_mid_transfer_credits_the_original_sessions_lines() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(BOB, "SessionStart", None);
    let request = langspan::protocol::Request::new(
        "bob-adopts",
        langspan_core::Command::Adopt {
            session_id: id(BOB),
            from: id(ALICE),
            same_task: false,
        },
    );
    let recorded = langspan::ipc::client::call(&f.state(), &request)
        .unwrap()
        .outcome;
    assert!(
        matches!(
            recorded,
            langspan_core::Outcome::Adopted { recorded: true, .. }
        ),
        "{recorded:?}"
    );
    f.edit(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    f.lifecycle(BOB, "SessionEnd", None);
    assert_eq!(f.adoptions(), 1);

    f.lifecycle(CAROL, "SessionStart", None);
    let adopted = adopt_json(&f, CAROL, BOB, "carol-adopts");
    assert!(adopted.status.success(), "{}", said(&adopted));
    let report: Value = serde_json::from_slice(&adopted.stdout).unwrap();
    assert_eq!(report["paths"], json!(["a.txt", "b.txt"]), "{report}");
    assert_eq!(
        owners(&f.status_mine(CAROL, "carol-1")),
        vec![pair("a.txt", "mine"), pair("b.txt", "mine")]
    );
    let committed = f.langspan(CAROL, "carol-2", "commit --mine -m 'all of it'");
    assert!(committed.status.success(), "{}", said(&committed));
    assert_eq!(f.status(), "");
}

/// Bob's adoption of Alice's ended subagent is recorded, but Bob's adapter
/// stops before it credits the subagent's lines. Carol's adoption of Alice
/// leaves those lines under the subagent, for Bob's retry to credit; Carol's
/// `commit --mine` takes only Alice's own lines (review of #176).
#[test]
fn adopting_a_parent_leaves_a_subagent_another_live_session_adopted_with_that_session() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit_as(
        ALICE,
        Some("agent-one"),
        "alice-sub-1",
        "b.txt",
        "beta",
        "beta, by the subagent",
    );
    f.hook(json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "SubagentStop",
        "agent_id": "agent-one", "agent_type": "general-purpose",
        "stop_hook_active": false, "transcript_path": "/dev/null",
    }));
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(BOB, "SessionStart", None);
    let helper = format!("{ALICE}.agent-one");
    let request = langspan::protocol::Request::new(
        "bob-adopts-helper",
        langspan_core::Command::Adopt {
            session_id: id(BOB),
            from: id(&helper),
            same_task: false,
        },
    );
    let recorded = langspan::ipc::client::call(&f.state(), &request)
        .unwrap()
        .outcome;
    assert!(
        matches!(
            recorded,
            langspan_core::Outcome::Adopted { recorded: true, .. }
        ),
        "{recorded:?}"
    );

    f.lifecycle(CAROL, "SessionStart", None);
    let carol = adopt_json(&f, CAROL, ALICE, "carol-adopts");
    assert!(carol.status.success(), "{}", said(&carol));
    let report: Value = serde_json::from_slice(&carol.stdout).unwrap();
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");

    let bob = adopt_json(&f, BOB, &helper, "bob-adopts-helper");
    assert!(bob.status.success(), "{}", said(&bob));
    let report: Value = serde_json::from_slice(&bob.stdout).unwrap();
    assert_eq!(report["paths"], json!(["b.txt"]), "{report}");
    assert_eq!(
        owners(&f.status_mine(BOB, "bob-1")),
        vec![pair("b.txt", "mine")]
    );
    let committed = f.langspan(CAROL, "carol-1", "commit --mine -m 'Alice only'");
    assert!(committed.status.success(), "{}", said(&committed));
    assert_eq!(f.status(), " M b.txt\n");
}

/// Bob adopts Alice; Alice resumes and writes more; Bob ends. Carol's
/// adoption of Bob credits Bob's lines, and Alice's new lines stay hers:
/// a session that has resumed is not an earlier source (review of #176).
#[test]
fn adopting_an_adopter_leaves_a_resumed_earlier_sessions_new_lines_with_it() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(BOB, "SessionStart", None);
    let first = adopt_json(&f, BOB, ALICE, "bob-adopts");
    assert!(first.status.success(), "{}", said(&first));

    f.lifecycle(ALICE, "UserPromptSubmit", Some("carry on"));
    f.edit(ALICE, "alice-2", "b.txt", "beta", "beta, by Alice");
    f.lifecycle(BOB, "SessionEnd", None);

    f.lifecycle(CAROL, "SessionStart", None);
    let adopted = adopt_json(&f, CAROL, BOB, "carol-adopts");
    assert!(adopted.status.success(), "{}", said(&adopted));
    let report: Value = serde_json::from_slice(&adopted.stdout).unwrap();
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");
    assert_eq!(
        owners(&f.status_mine(CAROL, "carol-1")),
        vec![pair("a.txt", "mine")]
    );
    assert_eq!(
        owners(&f.status_mine(ALICE, "alice-3")),
        vec![pair("b.txt", "mine")]
    );
}

fn taken(f: &Fixture, session: &str, call: &str, args: &str) -> (Value, String) {
    let done = f.langspan(
        session,
        call,
        &format!("commit --mine -m work --json {args}"),
    );
    assert!(matches!(done.status.code(), Some(0 | 3)), "{}", said(&done));
    let report: Value = serde_json::from_slice(&done.stdout).unwrap();
    (report["paths"].clone(), f.status())
}

#[test]
fn a_parents_commit_leaves_out_the_files_a_running_subagent_changed_unless_named() {
    let f = Fixture::new();
    let worker = format!("{}.worker-1", id(ALICE));
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 2\n",
        "line 2, by Alice\n",
    );
    f.hook(json!({
        "session_id": ALICE, "agent_id": "worker-1", "agent_type": "general-purpose",
        "cwd": f.work(), "hook_event_name": "PostToolUse", "tool_name": "Read",
        "tool_use_id": "sub-read", "tool_input": {"file_path": f.work().join("shared.txt")},
    }));
    let sub = Some("worker-1");
    f.edit_as(ALICE, sub, "sub-1", "b.txt", "beta", "beta, half done");
    f.edit_as(
        ALICE,
        sub,
        "sub-2",
        "shared.txt",
        "line 18\n",
        "line 18, half done\n",
    );

    let done = f.langspan(ALICE, "alice-3", "commit --mine -m work");
    let text = said(&done);
    assert_eq!(done.status.code(), Some(3), "partial: {text}");
    assert_eq!(f.status(), " M b.txt\n M shared.txt\n", "{text}");
    let none = said(&f.langspan(ALICE, "alice-none", "commit --mine -m work"));
    let left = "Nothing was committed: the files below are left out.\n";
    assert!(none.starts_with(left), "{none}");
    for file in ["b.txt", "shared.txt"] {
        let left = format!(
            "{file} is left out: {worker}, a subagent that may still run, changed it too. Wait until it ends and commit again, or name the file to take it anyway."
        );
        assert!(text.contains(&left), "{text}");
    }

    let named = f.langspan(ALICE, "alice-4", "commit --mine -m work b.txt");
    let text = said(&named);
    assert!(named.status.success(), "{text}");
    assert_eq!(f.status(), " M shared.txt\n", "{text}");
    let along = format!("b.txt was taken because you named it, with the lines of {worker}");
    assert!(text.contains(&along), "{text}");
}

#[test]
fn a_parents_plain_commit_of_a_running_subagents_file_is_held_once() {
    let f = Fixture::new();
    let sub = Some("worker-1");
    let commit = |call: &str| f.bash(ALICE, "PreToolUse", call, "git commit -am work");
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    assert_ne!(commit("own").coverage, "denied_commit");
    f.edit_as(ALICE, sub, "sub-1", "b.txt", "beta", "beta, half");
    let held = commit("first");
    assert_eq!(held.coverage, "denied_commit");
    let reason = held.reason.unwrap();
    let named = format!("session {}.worker-1: \"b.txt\"", id(ALICE));
    assert!(reason.contains(&named), "{reason}");
    assert!(reason.contains("`git commit -- YOUR_FILES`"), "{reason}");
    assert_ne!(commit("again").coverage, "denied_commit");
    f.edit_as(ALICE, sub, "sub-2", "b.txt", "half", "more");
    assert_eq!(commit("changed").coverage, "denied_commit");
    f.edit_as(ALICE, sub, "sub-3", "b.txt", "more", "done");
    f.hook(json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "SubagentStop",
        "agent_id": "worker-1", "agent_type": "general-purpose",
        "stop_hook_active": false, "transcript_path": "/dev/null",
    }));
    assert_ne!(commit("ended").coverage, "denied_commit");
}

#[test]
fn a_parents_plain_commit_is_not_held_for_a_subagent_nobody_knows_to_be_live() {
    for forgotten in [false, true] {
        let mut f = Fixture::new();
        f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
        let sub = Some("worker-1");
        f.edit_as(ALICE, sub, "sub-1", "b.txt", "beta", "beta, done");
        f.daemon = None;
        if forgotten {
            for file in fs::read_dir(f.state()).unwrap().flatten() {
                if file.file_name().to_string_lossy().contains(".sqlite3") {
                    fs::remove_file(file.path()).unwrap();
                }
            }
            f.restart_daemon();
        }
        let commit = f.bash(ALICE, "PreToolUse", "all", "git commit -am work");
        assert_ne!(commit.coverage, "denied_commit", "{forgotten}: {commit:?}");
    }
}

#[test]
fn a_parents_plain_commit_is_held_for_a_subagents_uncommitted_lines_alone() {
    let f = Fixture::new();
    let sub = Some("worker-1");
    let commit = |call: &str| {
        let command = format!("git commit -am {call}");
        f.bash(ALICE, "PreToolUse", call, &command)
    };
    let line = |by: &str| format!("line 18{by}\n");
    f.edit_as(
        ALICE,
        sub,
        "sub-1",
        "shared.txt",
        &line(""),
        &line(", done"),
    );
    git(&f.work(), &["commit", "-qam", "the subagent's"]);
    f.edit(ALICE, "alice-1", "shared.txt", "line 2\n", "line 2, mine\n");
    let run = commit("committed");
    assert_ne!(run.coverage, "denied_commit", "{run:?}");

    f.hook(json!({
        "session_id": ALICE, "agent_id": sub, "agent_type": "general-purpose",
        "cwd": f.work(), "hook_event_name": "PostToolUse", "tool_name": "Read",
        "tool_use_id": "sub-read", "tool_input": {"file_path": f.work().join("shared.txt")},
    }));
    f.edit_as(
        ALICE,
        sub,
        "sub-2",
        "shared.txt",
        &line(", done"),
        &line(", half"),
    );
    let run = commit("half");
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
    let named = format!("session {}.worker-1: \"shared.txt\" (line 18)", id(ALICE));
    let reason = run.reason.unwrap();
    assert!(reason.contains(&named), "{reason}");
    let run = commit("reworded");
    assert_ne!(run.coverage, "denied_commit", "{run:?}");
    f.edit_as(
        ALICE,
        sub,
        "sub-3",
        "shared.txt",
        &line(", half"),
        &line(", more"),
    );
    let run = commit("changed");
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
}

#[test]
fn a_parents_commit_takes_the_files_of_a_subagent_that_ended() {
    let f = Fixture::new();
    f.edit_as(
        ALICE,
        Some("worker-1"),
        "sub-1",
        "b.txt",
        "beta",
        "beta, done",
    );
    f.hook(json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "SubagentStop",
        "agent_id": "worker-1", "agent_type": "general-purpose",
        "stop_hook_active": false, "transcript_path": "/dev/null",
    }));
    assert_eq!(
        taken(&f, ALICE, "alice-1", ""),
        (json!(["b.txt"]), String::new())
    );
}

#[test]
fn without_the_coordinator_only_the_files_a_subagent_changed_are_left_out() {
    let mut f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit_as(
        ALICE,
        Some("worker-1"),
        "sub-1",
        "b.txt",
        "beta",
        "beta, half done",
    );
    f.daemon = None;
    let left = (json!(["a.txt"]), " M b.txt\n".to_owned());
    assert_eq!(taken(&f, ALICE, "alice-2", ""), left);
    let named = (json!(["b.txt"]), String::new());
    assert_eq!(taken(&f, ALICE, "alice-3", "b.txt"), named);
}

#[test]
fn resumed_subagent_commits_with_adopt_after_subagent_stop_within_seen_interval() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);

    f.edit_as(
        BOB,
        Some("worker-1"),
        "bob-sub-1",
        "b.txt",
        "beta",
        "beta, by worker",
    );
    f.hook(json!({
        "session_id": BOB, "cwd": f.work(), "hook_event_name": "SubagentStop",
        "agent_id": "worker-1", "agent_type": "general-purpose",
        "stop_hook_active": false, "transcript_path": "/dev/null",
    }));

    let committed = f.langspan_as(
        BOB,
        Some("worker-1"),
        "bob-sub-2",
        &format!(
            "commit --mine --adopt {} -m 'adopt after subagent resume' --json",
            id(ALICE)
        ),
    );
    let text = said(&committed);
    assert!(committed.status.success(), "{text}");
    let report: Value = serde_json::from_slice(&committed.stdout).unwrap();
    assert_eq!(report["adopted"][0]["from"], id(ALICE), "{report}");
    assert_eq!(report["paths"], json!(["a.txt", "b.txt"]), "{report}");
    assert_eq!(f.status(), "");
}

#[test]
fn resumed_subagent_commits_with_adopt_after_daemon_restart() {
    let mut f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);

    f.edit_as(
        BOB,
        Some("worker-2"),
        "bob-sub-1",
        "b.txt",
        "beta",
        "beta, by worker",
    );
    f.hook(json!({
        "session_id": BOB, "cwd": f.work(), "hook_event_name": "SubagentStop",
        "agent_id": "worker-2", "agent_type": "general-purpose",
        "stop_hook_active": false, "transcript_path": "/dev/null",
    }));

    f.restart_daemon();

    let committed = f.langspan_as(
        BOB,
        Some("worker-2"),
        "bob-sub-2",
        &format!(
            "commit --mine --adopt {} -m 'adopt after restart' --json",
            id(ALICE)
        ),
    );
    let text = said(&committed);
    assert!(committed.status.success(), "{text}");
    let report: Value = serde_json::from_slice(&committed.stdout).unwrap();
    assert_eq!(report["adopted"][0]["from"], id(ALICE), "{report}");
    assert_eq!(report["paths"], json!(["a.txt", "b.txt"]), "{report}");
    assert_eq!(f.status(), "");
}

#[test]
fn outer_command_quoting_commit_mine_does_not_resolve_as_adopter() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);

    f.lifecycle(CAROL, "SessionStart", None);
    let outer = format!(
        "codex exec \"Commit with langspan commit --mine -m msg --adopt {}\"",
        id(ALICE)
    );
    let pre = f.bash(CAROL, "PreToolUse", "carol-launch", &outer);
    assert!(!pre.coverage.starts_with("denied"), "{pre:?}");

    f.lifecycle(BOB, "SessionStart", None);
    let committed = f.langspan(
        BOB,
        "bob-adopt",
        &format!(
            "commit --mine --adopt {} -m 'Bob adopts Alice' --json",
            id(ALICE)
        ),
    );
    let text = said(&committed);
    assert!(committed.status.success(), "{text}");
    let report: Value = serde_json::from_slice(&committed.stdout).unwrap();
    assert_eq!(report["adopted"][0]["from"], id(ALICE), "{report}");
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");
    assert_eq!(f.status(), "");
}

#[test]
fn refused_adopt_from_ended_session_names_session_and_stays_ended_until_reregistered() {
    let f = Fixture::new();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.lifecycle(ALICE, "SessionEnd", None);
    f.lifecycle(BOB, "SessionStart", None);
    f.lifecycle(BOB, "SessionEnd", None);

    let work = f.work();
    let bob_id = id(BOB);
    let alice_id = id(ALICE);
    for attempt in 0..2 {
        let refused = f.cli(&[
            "commit",
            "--mine",
            "--session",
            &bob_id,
            "--adopt",
            &alice_id,
            "-m",
            "should refuse",
            "--root",
            work.to_str().unwrap(),
        ]);
        let text = said(&refused);
        assert!(
            !refused.status.success(),
            "attempt {attempt} should refuse ended adopter: {text}"
        );
        assert!(text.contains("session_ended"), "attempt {attempt}: {text}");
        assert!(
            text.contains(&bob_id),
            "attempt {attempt} refusal should name {bob_id}: {text}"
        );
        assert!(
            text.contains("langspan session start"),
            "attempt {attempt} refusal should name registration command: {text}"
        );
    }

    let reregistered = f.cli(&[
        "session",
        "start",
        &bob_id,
        "work",
        "--request-id",
        "reregister-bob",
    ]);
    assert!(reregistered.status.success(), "{}", said(&reregistered));

    let committed = f.cli(&[
        "commit",
        "--mine",
        "--session",
        &bob_id,
        "--adopt",
        &alice_id,
        "-m",
        "after reregistering Bob",
        "--root",
        work.to_str().unwrap(),
        "--json",
    ]);
    let text = said(&committed);
    assert!(committed.status.success(), "{text}");
    let report: Value = serde_json::from_slice(&committed.stdout).unwrap();
    assert_eq!(report["adopted"][0]["from"], alice_id, "{report}");
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");
}

/// Issue: a worker's last step was `commit --mine`, then a separate message
/// asking the lead to adopt what it left. `--handoff LEAD` sends that
/// message with the commit, naming the leftover files and the report.
#[test]
fn commit_mine_hands_off_what_it_left_to_the_named_lead_in_one_step() {
    let f = Fixture::new();
    f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
    f.lifecycle(BOB, "UserPromptSubmit", Some("Lead the release"));
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.hook(json!({
        "session_id": BOB, "cwd": f.work(), "hook_event_name": "PostToolUse",
        "tool_name": "Read", "tool_use_id": "bob-read",
        "tool_input": {"file_path": f.work().join("a.txt")},
        "tool_response": {"type": "text"},
    }));
    f.edit(
        BOB,
        "bob-1",
        "a.txt",
        "alpha, by Alice",
        "alpha, by Alice and Bob",
    );
    f.edit(ALICE, "alice-2", "b.txt", "beta", "beta, by Alice");

    let handed = f.langspan(
        ALICE,
        "alice-3",
        &format!(
            "commit --mine -m 'Alice, done' --handoff {} --report notes/alice.md --json",
            id(BOB)
        ),
    );
    let report: Value =
        serde_json::from_slice(&handed.stdout).unwrap_or_else(|_| panic!("{}", said(&handed)));
    assert_eq!(report["paths"], json!(["b.txt"]), "{report}");
    assert_eq!(
        report["handoff"],
        format!("Handed off to {}.", id(BOB)),
        "{report}"
    );
    let events = f.cli(&["events", "--json"]);
    let events = String::from_utf8_lossy(&events.stdout);
    let sent = events
        .lines()
        .flat_map(|line| serde_json::from_str::<Value>(line).ok())
        .flat_map(|value| match value {
            Value::Array(items) => items,
            one => vec![one],
        })
        .find(|event| event.to_string().contains("of mine left uncommitted"))
        .unwrap_or_else(|| panic!("no handoff message: {events}"));
    let text = sent.to_string();
    assert!(text.contains(&id(BOB)), "{text}");
    assert!(
        text.contains("1 file(s) of mine left uncommitted"),
        "{text}"
    );
    assert!(
        text.contains(&format!("langspan adopt -- {}", id(ALICE))),
        "{text}"
    );
    assert!(text.contains("Report: notes/alice.md"), "{text}");
    assert!(text.contains("a.txt"), "{text}");

    let lone = f.langspan(ALICE, "alice-4", "commit --mine -m x --report r.md");
    assert!(!lone.status.success());
    assert!(
        said(&lone).contains("--report goes with --handoff"),
        "{}",
        said(&lone)
    );
}

/// A gate that fails when shared.txt says "broken" (`commit --shared` runs
/// it on exactly the commit).
fn declare_gate(f: &Fixture) {
    let work = f.work();
    fs::create_dir_all(work.join(".langspan")).unwrap();
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"]}"#,
    )
    .unwrap();
    fs::write(
        work.join("gate.sh"),
        "if grep -q broken shared.txt; then echo 'error: shared.txt is broken'; exit 3; fi\n",
    )
    .unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "gate"]);
}

fn head(f: &Fixture) -> String {
    git(&f.work(), &["rev-parse", "HEAD"]).trim().to_owned()
}

/// Issue: with workers' lines interleaved in the files a lead needed,
/// `commit --mine` could never produce the commit, so the lead built it with
/// Git plumbing. `--shared` commits the named files whole, credits and tells
/// the live session whose lines it took, and gates exactly the commit.
#[test]
fn commit_shared_takes_a_live_sessions_lines_credits_and_tells_it_after_the_gate_passes() {
    let f = Fixture::new();
    declare_gate(&f);
    let seen = f.base.join("seen.txt");
    fs::write(
        f.work().join("gate.sh"),
        format!(
            "echo \"gate checkout=$LANGSPAN_GATE_CHECKOUT\" >> '{}'\n{}",
            seen.display(),
            fs::read_to_string(f.work().join("gate.sh")).unwrap()
        ),
    )
    .unwrap();
    git(
        &f.work(),
        &["commit", "-q", "-am", "gate notes its checkout"],
    );
    let hook = f.work().join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho \"hook gate=$LANGSPAN_COMMIT_GATE\" >> '{}'\n",
            seen.display()
        ),
    )
    .unwrap();
    Process::new("chmod").arg("+x").arg(&hook).status().unwrap();
    f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
    f.lifecycle(BOB, "UserPromptSubmit", Some("Lead the release"));
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");

    let shared = f.langspan(BOB, "bob-2", "commit --shared -m 'Both' shared.txt --json");
    let report: Value =
        serde_json::from_slice(&shared.stdout).unwrap_or_else(|_| panic!("{}", said(&shared)));
    assert!(shared.status.success(), "{report}");
    assert_eq!(report["result"], "committed", "{report}");
    assert_eq!(report["gate"], "passed", "{report}");
    assert_eq!(report["co_authors"][0]["session_id"], id(ALICE), "{report}");
    assert!(
        report["co_authors"][0]["hunks"][0]
            .as_str()
            .unwrap()
            .starts_with("shared.txt ("),
        "{report}"
    );
    assert!(
        report["co_authors"].as_array().unwrap().len() == 1,
        "{report}"
    );
    let message = git(&f.work(), &["log", "-1", "--format=%B"]);
    assert!(
        message.contains(&format!("LangSpan-Co-author: {}", id(ALICE))),
        "{message}"
    );
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert!(committed.contains("line 3, by Alice") && committed.contains("line 18, by Bob"));
    assert_eq!(f.status(), "", "the shared index and tree match the commit");
    let top = fs::canonicalize(f.work()).unwrap();
    assert_eq!(
        fs::read_to_string(&seen).unwrap(),
        format!("hook gate=declared\ngate checkout={}\n", top.display()),
        "the hook is told a gate follows; the gate where the checkout is"
    );
    assert!(
        report["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().starts_with("Told ")),
        "{report}"
    );
    let alice = f.langspan(ALICE, "alice-2", "commit --mine -m again --json");
    assert!(alice.status.success(), "{}", said(&alice));
    let again: Value = serde_json::from_slice(&alice.stdout).unwrap();
    assert_eq!(again["result"], "nothing_to_commit", "{again}");
}

#[test]
fn commit_shared_commits_nothing_when_the_gate_fails_on_exactly_its_commit() {
    let f = Fixture::new();
    declare_gate(&f);
    let before = head(&f);
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3 broken\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");

    let shared = f.langspan(BOB, "bob-2", "commit --shared -m 'Both' shared.txt");
    let text = said(&shared);
    assert_eq!(shared.status.code(), Some(1), "{text}");
    assert!(
        text.contains("the gate failed on exactly this commit"),
        "{text}"
    );
    assert!(
        text.contains(&id(ALICE)),
        "names whose lines it would take: {text}"
    );
    assert_eq!(head(&f), before);
    assert_eq!(f.status(), " M shared.txt\n");
    let log = text
        .lines()
        .find_map(|line| line.split("Its log: ").nth(1))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(
        fs::read_to_string(log)
            .unwrap()
            .contains("shared.txt is broken"),
        "{log}"
    );
}

#[test]
fn commit_shared_waits_for_no_write_in_progress_in_a_named_file() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let path = f.work().join("shared.txt");
    let pre = f.hook(json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PreToolUse",
        "tool_name": "Edit", "tool_use_id": "alice-open",
        "tool_input": {"file_path": path, "old_string": "line 3\n", "new_string": "line 3!\n"},
    }));
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    let before = head(&f);

    let held = f.langspan(
        BOB,
        "bob-2",
        "commit --shared -m x --wait-s 1 shared.txt --json",
    );
    let report: Value =
        serde_json::from_slice(&held.stdout).unwrap_or_else(|_| panic!("{}", said(&held)));
    assert_eq!(held.status.code(), Some(1), "{report}");
    assert_eq!(report["result"], "held", "{report}");
    assert_eq!(
        report["held"],
        json!([{"path": "shared.txt", "session_id": id(ALICE)}]),
        "{report}"
    );
    assert_eq!(head(&f), before);
}

/// A live co-author keeps editing the lines `commit --shared` took: its
/// later edit is a new change to the committed text, and its own next
/// `commit --mine` commits exactly that, neither re-adding nor reverting.
#[test]
fn a_co_author_editing_the_same_line_after_a_shared_commit_commits_only_its_new_change() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 10\n",
        "line 10, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let shared = f.langspan(BOB, "bob-2", "commit --shared -m 'Both' shared.txt");
    assert!(shared.status.success(), "{}", said(&shared));
    let read = json!({
        "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
        "tool_name": "Read", "tool_use_id": "alice-read",
        "tool_input": {"file_path": f.work().join("shared.txt")},
        "tool_response": {"type": "text"},
    });
    f.hook(read);
    f.edit(
        ALICE,
        "alice-2",
        "shared.txt",
        "line 10, by Alice\n",
        "line 10, by Alice, again\n",
    );
    let mine = f.langspan(ALICE, "alice-3", "commit --mine -m again --json");
    let report: Value =
        serde_json::from_slice(&mine.stdout).unwrap_or_else(|_| panic!("{}", said(&mine)));
    assert_eq!(report["result"], "committed", "{report}");
    let diff = git(&f.work(), &["show", "--format=", "-U0", "HEAD"]);
    let changed: Vec<&str> = diff
        .lines()
        .filter(|line| {
            (line.starts_with('+') || line.starts_with('-'))
                && !line.starts_with("+++")
                && !line.starts_with("---")
        })
        .collect();
    assert_eq!(
        changed,
        ["-line 10, by Alice", "+line 10, by Alice, again"],
        "{diff}"
    );
    assert_eq!(f.status(), "");
}

/// Field report: a handoff said "1 file(s) of mine left uncommitted" when 41
/// were. It counted only the files the commit attempt itself refused or
/// left; a file the commit never took is the session's too.
#[test]
fn a_handoff_counts_every_file_of_mine_left_not_only_those_the_commit_refused() {
    let f = Fixture::new();
    f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
    f.lifecycle(BOB, "UserPromptSubmit", Some("Lead the release"));
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    f.edit(ALICE, "alice-2", "b.txt", "beta", "beta, by Alice");
    f.edit(
        ALICE,
        "alice-3",
        "shared.txt",
        "line 7\n",
        "line 7, by Alice\n",
    );
    let handed = f.langspan(
        ALICE,
        "alice-4",
        &format!(
            "commit --mine -m 'Only a' --handoff {} a.txt --json",
            id(BOB)
        ),
    );
    let report: Value =
        serde_json::from_slice(&handed.stdout).unwrap_or_else(|_| panic!("{}", said(&handed)));
    assert_eq!(report["paths"], json!(["a.txt"]), "{report}");
    let events = f.cli(&["events", "--json"]);
    let events = String::from_utf8_lossy(&events.stdout);
    let text = events
        .lines()
        .flat_map(|line| serde_json::from_str::<Value>(line).ok())
        .flat_map(|value| match value {
            Value::Array(items) => items,
            one => vec![one],
        })
        .find(|event| event.to_string().contains("of mine left uncommitted"))
        .unwrap_or_else(|| panic!("no handoff message: {events}"))
        .to_string();
    assert!(
        text.contains("2 file(s) of mine left uncommitted"),
        "{text}"
    );
    assert!(
        text.contains("b.txt") && text.contains("shared.txt"),
        "{text}"
    );
}

#[test]
fn a_handoff_that_committed_nothing_says_why_and_its_command_commits_the_files() {
    for shell_made in [false, true] {
        let f = Fixture::new();
        f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
        f.lifecycle(BOB, "UserPromptSubmit", Some("Lead the release"));
        let (file, why) = if shell_made {
            fs::write(f.work().join("made by a command.txt"), "output\n").unwrap();
            ("made by a command.txt", "no session's")
        } else {
            f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
            f.hook(json!({
                "session_id": BOB, "cwd": f.work(), "hook_event_name": "PostToolUse",
                "tool_name": "Read", "tool_use_id": "bob-read",
                "tool_input": {"file_path": f.work().join("a.txt")},
                "tool_response": {"type": "text"},
            }));
            f.edit(BOB, "bob-1", "a.txt", "by Alice", "by Alice and Bob");
            (
                "a.txt",
                "a line of one session's replaced another session's",
            )
        };
        let args = format!("commit --mine -m Mine --handoff {} --json", id(BOB));
        let handed = f.langspan(ALICE, "alice-2", &args);
        let report: Value =
            serde_json::from_slice(&handed.stdout).unwrap_or_else(|_| panic!("{}", said(&handed)));
        assert_eq!(report["commit"], Value::Null, "{report}");
        let events = String::from_utf8(f.cli(&["events", "--json"]).stdout).unwrap();
        let text = events
            .split('"')
            .find(|text| text.starts_with("Done; this commit took nothing."))
            .unwrap_or_else(|| panic!("no handoff message: {events}"));
        assert!(text.contains(why), "{text}");
        let (_, command) = text.split_once("`langspan ").expect(text);
        let (command, _) = command.split_once('`').unwrap();
        let shared = f.langspan(BOB, "bob-2", &command.replace("MESSAGE", "Both"));
        assert!(shared.status.success(), "{command}: {}", said(&shared));
        assert_eq!(f.status(), "", "{command}");
        assert!(git(&f.work(), &["show", "--stat", "HEAD"]).contains(file));
    }
}

/// Review of `commit --shared`: a gate that ran longer than the Git budget
/// of the commit's steps left the branch update an expired deadline, and a
/// gate that passed still committed nothing ("not confirmed"). The budget is
/// shortened here so a short gate outlasts it.
#[test]
fn commit_shared_moves_the_branch_after_a_gate_longer_than_a_git_step() {
    let f = Fixture::new();
    declare_gate(&f);
    fs::write(
        f.work().join("gate.sh"),
        format!(
            "sleep 2\n{}",
            fs::read_to_string(f.work().join("gate.sh")).unwrap()
        ),
    )
    .unwrap();
    git(&f.work(), &["commit", "-q", "-am", "a slower gate"]);
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let shared = f.langspan_env(
        BOB,
        None,
        "bob-2",
        "commit --shared -m 'After a slow gate' shared.txt --json",
        &[("LANGSPAN_TEST_COMMIT_STEP_MS", "1000")],
    );
    let report: Value =
        serde_json::from_slice(&shared.stdout).unwrap_or_else(|_| panic!("{}", said(&shared)));
    assert_eq!(report["result"], "committed", "{report}");
    assert_eq!(report["gate"], "passed", "{report}");
    assert_eq!(f.status(), "", "{report}");
    assert!(
        report["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().starts_with("Told ")),
        "{report}"
    );
}

/// Issue #1883: `commit --shared` ran the declared gate on exactly its
/// commit, then `land` ran the same gate on the same tree again (about 14
/// minutes in the field). `land` now reuses the pass when its combined
/// result is exactly that tree on the same base and policy.
#[test]
fn land_reuses_the_gate_commit_shared_passed_on_the_same_tree_and_base() {
    let f = Fixture::new();
    declare_gate(&f);
    let runs = f.base.join("runs.txt");
    fs::write(
        f.work().join("gate.sh"),
        format!(
            "echo ran >> '{}'\n{}",
            runs.display(),
            fs::read_to_string(f.work().join("gate.sh")).unwrap()
        ),
    )
    .unwrap();
    git(
        &f.work(),
        &["commit", "-q", "-am", "a gate that counts its runs"],
    );
    let hub = f.base.join("hub.git");
    git(&f.base, &["init", "-q", "--bare", hub.to_str().unwrap()]);
    git(
        &f.work(),
        &["remote", "add", "origin", hub.to_str().unwrap()],
    );
    git(&f.work(), &["push", "-q", "origin", "HEAD:trunk"]);
    git(&f.work(), &["fetch", "-q", "origin"]);
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let shared = f.langspan(
        BOB,
        "bob-2",
        "commit --shared -m 'Gated once' shared.txt --json",
    );
    let report: Value =
        serde_json::from_slice(&shared.stdout).unwrap_or_else(|_| panic!("{}", said(&shared)));
    assert_eq!(report["gate"], "passed", "{report}");
    assert_eq!(fs::read_to_string(&runs).unwrap(), "ran\n");
    let commit = head(&f);
    let landed = f.langspan(BOB, "bob-3", &format!("land {commit}"));
    assert!(landed.status.success(), "{}", said(&landed));
    assert_eq!(
        fs::read_to_string(&runs).unwrap(),
        "ran\n",
        "land reused the pass: {}",
        said(&landed)
    );
    assert_eq!(
        git(&hub, &["rev-parse", "trunk^{tree}"]),
        git(&f.work(), &["rev-parse", &format!("{commit}^{{tree}}")])
    );
}

/// Issue #1883, reopened: `commit --shared` made its commit on a local
/// commit not yet landed, and recorded its pass against that local commit.
/// `land` of both combines them on the integration tip, so it passed the
/// record over and ran the same gate on the same tree again (17 minutes in
/// the field). The pass is now recorded against the fetched tip.
#[test]
fn land_reuses_the_gate_commit_shared_passed_on_an_unlanded_local_commit() {
    let f = Fixture::new();
    let (runs, _) = shared_then_land_on_an_unlanded_commit(&f, false);
    assert_eq!(runs, "ran\n", "land reused the pass");
}

/// Review of #1883: a pass recorded against the integration tip must come
/// from a gate run on that base, or a gate that checks the commits from
/// `LANGSPAN_GATE_BASE` (messages, diffs) never checked the unlanded one.
#[test]
fn commit_shared_runs_its_gate_on_the_integration_tip_it_records() {
    let f = Fixture::new();
    let (_, tip) = shared_then_land_on_an_unlanded_commit(&f, false);
    let bases = fs::read_to_string(f.base.join("bases.txt")).unwrap();
    assert_eq!(bases, format!("{tip}\n"), "the gate's base was the tip");
}

/// Review of #1883: when the unlanded local commit changes the gate's
/// policy, `commit --shared` ran a gate other than the one `land` runs from
/// the integration tip, so `land` must run its own.
#[test]
fn land_runs_the_gate_again_when_an_unlanded_commit_changed_its_policy() {
    let f = Fixture::new();
    let (runs, _) = shared_then_land_on_an_unlanded_commit(&f, true);
    assert_eq!(runs, "ran\nran\n", "land ran the tip's gate");
}

/// Declares a gate that counts its runs, pushes it as `trunk`, commits a
/// new file (or, with `change_gate`, a change to the gate's script) locally
/// without landing it, then has Bob
/// `commit --shared` on top and land both. Returns the gate's run log and
/// the pushed tip; each run's `LANGSPAN_GATE_BASE` is in `bases.txt`.
fn shared_then_land_on_an_unlanded_commit(f: &Fixture, change_gate: bool) -> (String, String) {
    declare_gate(f);
    let runs = f.base.join("runs.txt");
    fs::write(
        f.work().join("gate.sh"),
        format!(
            "echo ran >> '{}'\necho \"$LANGSPAN_GATE_BASE\" >> '{}'\n{}",
            runs.display(),
            f.base.join("bases.txt").display(),
            fs::read_to_string(f.work().join("gate.sh")).unwrap()
        ),
    )
    .unwrap();
    git(
        &f.work(),
        &["commit", "-q", "-am", "a gate that counts its runs"],
    );
    let tip = head(f);
    let hub = f.base.join("hub.git");
    git(&f.base, &["init", "-q", "--bare", hub.to_str().unwrap()]);
    git(
        &f.work(),
        &["remote", "add", "origin", hub.to_str().unwrap()],
    );
    git(&f.work(), &["push", "-q", "origin", "HEAD:trunk"]);
    git(&f.work(), &["fetch", "-q", "origin"]);
    let (file, content) = match change_gate {
        true => (
            "gate.sh",
            format!(
                "{}true\n",
                fs::read_to_string(f.work().join("gate.sh")).unwrap()
            ),
        ),
        false => ("local.txt", "not landed yet\n".to_owned()),
    };
    fs::write(f.work().join(file), content).unwrap();
    git(&f.work(), &["add", file]);
    git(
        &f.work(),
        &["commit", "-q", "-m", "an unlanded local commit"],
    );
    let unlanded = head(f);
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let shared = f.langspan(
        BOB,
        "bob-2",
        "commit --shared -m 'Gated once' shared.txt --json",
    );
    let report: Value =
        serde_json::from_slice(&shared.stdout).unwrap_or_else(|_| panic!("{}", said(&shared)));
    assert_eq!(report["gate"], "passed", "{report}");
    assert_eq!(fs::read_to_string(&runs).unwrap(), "ran\n");
    let commit = head(f);
    let landed = f.langspan(BOB, "bob-3", &format!("land {unlanded} {commit}"));
    assert!(landed.status.success(), "{}", said(&landed));
    assert_eq!(
        git(&hub, &["rev-parse", "trunk^{tree}"]),
        git(&f.work(), &["rev-parse", &format!("{commit}^{{tree}}")])
    );
    (fs::read_to_string(&runs).unwrap(), tip)
}

/// Review of #1866: two sessions' changes on adjacent lines fall in one Git
/// hunk. `commit --shared` takes the file whole; it does not refuse it as
/// `commit --mine` refuses a hunk it would have to split.
#[test]
fn commit_shared_takes_adjacent_lines_of_two_sessions_in_one_hunk() {
    let f = Fixture::new();
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 4\n", "line 4, by Bob\n");
    let shared = f.langspan(
        BOB,
        "bob-2",
        "commit --shared -m 'Adjacent' shared.txt --json",
    );
    let report: Value =
        serde_json::from_slice(&shared.stdout).unwrap_or_else(|_| panic!("{}", said(&shared)));
    assert_eq!(report["result"], "committed", "{report}");
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert!(
        committed.contains("line 3, by Alice\nline 4, by Bob\n"),
        "{committed}"
    );
    assert_eq!(f.status(), "");
}

/// Review of #1866: a named file is committed as it is on disk, its mode
/// included, not only its lines.
#[cfg(unix)]
#[test]
fn commit_shared_keeps_a_named_files_mode_change() {
    let f = Fixture::new();
    fs::write(f.work().join("tool.sh"), "#!/bin/sh\necho one\n").unwrap();
    git(&f.work(), &["add", "tool.sh"]);
    git(&f.work(), &["commit", "-q", "-m", "a script"]);
    f.edit(BOB, "bob-1", "tool.sh", "echo one\n", "echo two\n");
    let path = f.work().join("tool.sh");
    support::write_new_executable(&path, fs::read_to_string(&path).unwrap());
    let shared = f.langspan(
        BOB,
        "bob-2",
        "commit --shared -m 'Executable' tool.sh --json",
    );
    let report: Value =
        serde_json::from_slice(&shared.stdout).unwrap_or_else(|_| panic!("{}", said(&shared)));
    assert_eq!(report["result"], "committed", "{report}");
    let tree = git(&f.work(), &["ls-tree", "HEAD", "tool.sh"]);
    assert!(tree.starts_with("100755 "), "{tree}");
    assert!(git(&f.work(), &["show", "HEAD:tool.sh"]).contains("echo two"));
    assert_eq!(f.status(), "");
}

/// Review of #1866: `--wait-s` waits for as long as it says, past the budget
/// of one coordinator call; each check of the holders gets its own.
#[test]
fn commit_shared_waits_longer_than_one_step_for_a_write_to_end() {
    let f = Fixture::new();
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let path = f.work().join("shared.txt");
    let event = |phase: &str| {
        let mut event = json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": phase,
            "tool_name": "Edit", "tool_use_id": "alice-slow",
            "tool_input": {"file_path": path, "old_string": "line 3\n", "new_string": "line 3!\n"},
        });
        if phase == "PostToolUse" {
            event["tool_response"] = json!({"filePath": path});
        }
        event
    };
    let pre = f.hook(event("PreToolUse"));
    assert_eq!(pre.coverage, "admitted", "{pre:?}");
    let report: Value = std::thread::scope(|scope| {
        let commit = scope.spawn(|| {
            f.langspan_env(
                BOB,
                None,
                "bob-2",
                "commit --shared -m 'After the write' --wait-s 30 shared.txt --json",
                &[("LANGSPAN_TEST_COMMIT_STEP_MS", "500")],
            )
        });
        let started = Instant::now();
        support::wait_for(
            "three step budgets to pass",
            Duration::from_secs(10),
            || {
                (started.elapsed() >= Duration::from_millis(1500))
                    .then_some(())
                    .ok_or("not yet".to_owned())
            },
        );
        let content = fs::read_to_string(&path).unwrap();
        fs::write(&path, content.replacen("line 3\n", "line 3!\n", 1)).unwrap();
        let post = f.hook(event("PostToolUse"));
        assert_eq!(post.coverage, "observed", "{post:?}");
        let output = commit.join().unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}", said(&output)))
    });
    assert_eq!(report["result"], "committed", "{report}");
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert!(committed.contains("line 3!\n"), "{committed}");
}

/// Review of `commit --shared`: a co-author writing the named file while the
/// gate runs keeps its claim on the newer lines; only the writes the commit
/// read are forgotten.
#[test]
fn a_co_authors_write_during_the_gate_stays_its_own() {
    let f = Fixture::new();
    declare_gate(&f);
    let started = f.base.join("gate-started");
    let release = f.base.join("gate-release");
    fs::write(
        f.work().join("gate.sh"),
        format!(
            "touch '{}'\nn=0; while [ ! -e '{}' ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done\n{}",
            started.display(),
            release.display(),
            fs::read_to_string(f.work().join("gate.sh")).unwrap()
        ),
    )
    .unwrap();
    git(&f.work(), &["commit", "-q", "-am", "a gate that waits"]);
    f.edit(
        ALICE,
        "alice-1",
        "shared.txt",
        "line 3\n",
        "line 3, by Alice\n",
    );
    f.edit(BOB, "bob-1", "shared.txt", "line 18\n", "line 18, by Bob\n");
    let report: Value = std::thread::scope(|scope| {
        let commit =
            scope.spawn(|| f.langspan(BOB, "bob-2", "commit --shared -m 'Both' shared.txt --json"));
        support::wait_for("the gate to start", Duration::from_secs(60), || {
            started.exists().then_some(()).ok_or("not yet".to_owned())
        });
        f.hook(json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PostToolUse",
            "tool_name": "Read", "tool_use_id": "alice-read",
            "tool_input": {"file_path": f.work().join("shared.txt")},
            "tool_response": {"type": "text"},
        }));
        f.edit(
            ALICE,
            "alice-2",
            "shared.txt",
            "line 5\n",
            "line 5, by Alice later\n",
        );
        fs::write(&release, "").unwrap();
        let output = commit.join().unwrap();
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}", said(&output)))
    });
    assert_eq!(report["result"], "committed", "{report}");
    let committed = git(&f.work(), &["show", "HEAD:shared.txt"]);
    assert!(!committed.contains("line 5, by Alice later"), "{committed}");
    let alices = f.status_mine(ALICE, "alice-3");
    assert_eq!(
        owners(&alices),
        vec![pair("shared.txt", "mine")],
        "{alices}"
    );
    let mine = f.langspan(ALICE, "alice-4", "commit --mine -m later --json");
    let again: Value = serde_json::from_slice(&mine.stdout).unwrap();
    assert_eq!(again["result"], "committed", "{again}");
    let diff = git(&f.work(), &["show", "--format=", "-U0", "HEAD"]);
    assert!(diff.contains("+line 5, by Alice later"), "{diff}");
    assert_eq!(f.status(), "");
}
