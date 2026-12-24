#![cfg(unix)]
//! The Claude Code hook as a real child process against a real daemon.

use langspan::{
    hook::claude_code::identities,
    ipc::client,
    protocol::{Request, Response},
};
use langspan_core::{Command, Event, LeaseStatus, Outcome};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Child, Command as Process, Stdio},
    time::{Duration, Instant},
};

#[path = "hook/retry.rs"]
mod retry;
use crate::support;

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";

struct Fixture {
    base: PathBuf,
    child: Option<Child>,
    ttl_ms: u64,
}

struct HookRun {
    stdout: String,
    coverage: String,
    detail: String,
    code: i32,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-hook");
        fs::create_dir_all(base.join("work/src")).unwrap();
        for file in ["a.txt", "b.txt", "src/c.rs"] {
            fs::write(base.join("work").join(file), "hello\n").unwrap();
        }
        Self {
            base,
            child: None,
            ttl_ms: 30_000,
        }
    }
    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }
    fn root(&self) -> PathBuf {
        fs::canonicalize(self.base.join("work")).unwrap()
    }
    fn start(&mut self) {
        self.start_with(&[]);
    }
    fn start_with(&mut self, env: &[(&str, &str)]) {
        self.child = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .envs(env.iter().copied())
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while client::call(&self.state_dir(), &request("ready", Command::Status)).is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    fn call(&self, id: &str, command: Command) -> Response {
        client::call(&self.state_dir(), &request(id, command)).unwrap()
    }
    fn events(&self) -> Vec<Event> {
        match self
            .call(
                "read",
                Command::Events {
                    after: 0,
                    limit: 1000,
                },
            )
            .outcome
        {
            Outcome::Events { events } => events.into_iter().map(|e| e.event).collect(),
            other => panic!("{other:?}"),
        }
    }
    /// Closed admissions are only counted by `status`; `status --all` lists them.
    fn lease_status(&self, lease_id: &str) -> LeaseStatus {
        client::full_state(&self.state_dir()).unwrap().leases()[lease_id]
            .status
            .clone()
    }
    fn event(&self, name: &str, session: &str, tool_use_id: &str, file: &str) -> Value {
        let mut event = json!({
            "session_id": session,
            "transcript_path": "/dev/null",
            "cwd": self.root(),
            "permission_mode": "default",
            "hook_event_name": name,
            "tool_name": "Edit",
            "tool_input": {
                "file_path": self.root().join(file),
                "old_string": "hello",
                "new_string": "hello world",
                "replace_all": false
            },
            "tool_use_id": tool_use_id,
        });
        if name == "PostToolUseFailure" {
            event["error"] = json!("EACCES");
            event["is_interrupt"] = json!(false);
        }
        event
    }
    fn hook(&self, event: &Value) -> HookRun {
        self.hook_at(event, &self.state_dir(), 4000, false)
    }
    fn hook_at(
        &self,
        event: &Value,
        state: &std::path::Path,
        budget_ms: u64,
        user_level: bool,
    ) -> HookRun {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["hook", "claude-code", "--state-dir"])
            .arg(state);
        if !user_level {
            command
                .args(["--workspace", "demo", "--root"])
                .arg(self.root());
        }
        let mut child = command
            .args(["--budget-ms", &budget_ms.to_string()])
            .args(["--ttl-ms", &self.ttl_ms.to_string()])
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
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap())
            .unwrap_or_else(|_| panic!("structured diagnostic expected: {stderr}"));
        let run = HookRun {
            stdout: String::from_utf8(output.stdout).unwrap(),
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or_default().into(),
            code: output.status.code().unwrap(),
        };
        assert_eq!(run.code, 0, "{stderr}");
        assert!(!run.stdout.contains("\"allow\""), "{}", run.stdout);
        run
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn request(id: &str, command: Command) -> Request {
    Request::new(id, command)
}

fn denial(run: &HookRun) -> Value {
    let value: Value = serde_json::from_str(&run.stdout).expect("deny JSON");
    assert_eq!(value["hookSpecificOutput"]["permissionDecision"], "deny");
    value
}

fn granted(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::LeaseGranted { .. }))
        .count()
}

#[test]
fn a_write_of_an_unseen_present_file_is_refused_once() {
    let mut f = Fixture::new();
    f.start();
    let mut event = f.event("PreToolUse", ALICE, "toolu_w1", "a.txt");
    event["tool_name"] = json!("Write");
    event["tool_input"] = json!({
        "file_path": f.root().join("a.txt"),
        "content": "replacement\n",
    });
    let denied = f.hook(&event);
    assert_eq!(denied.coverage, "denied_stale", "{}", denied.stdout);
    let reason = denial(&denied)["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(reason.contains("Read the file again and merge"), "{reason}");
    event["tool_use_id"] = json!("toolu_w2");
    let retry = f.hook(&event);
    assert_eq!(retry.coverage, "admitted", "{}", retry.stdout);
    assert!(retry.stdout.is_empty(), "{}", retry.stdout);
}

#[test]
fn a_first_write_of_a_missing_file_is_admitted() {
    let mut f = Fixture::new();
    f.start();
    let path = f.root().join("brand-new.txt");
    assert!(!path.exists());
    let mut event = f.event("PreToolUse", ALICE, "toolu_new", "brand-new.txt");
    event["tool_name"] = json!("Write");
    event["tool_input"] = json!({
        "file_path": path,
        "content": "created\n",
    });
    let run = f.hook(&event);
    assert_eq!(run.coverage, "admitted", "{}", run.stdout);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
}

#[test]
fn conflicting_edit_is_denied_and_unrelated_edit_gets_no_decision() {
    let mut f = Fixture::new();
    f.start();
    let a = f.hook(&f.event("PreToolUse", ALICE, "toolu_a1", "a.txt"));
    assert_eq!((a.coverage.as_str(), a.stdout.as_str()), ("admitted", ""));

    let b = f.hook(&f.event("PreToolUse", BOB, "toolu_b1", "a.txt"));
    assert_eq!(b.coverage, "denied");
    let reason = denial(&b)["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(reason.contains(&format!("claude-code.{ALICE}")), "{reason}");
    assert!(reason.contains("a.txt"));

    let other = f.hook(&f.event("PreToolUse", BOB, "toolu_b2", "src/c.rs"));
    assert_eq!(
        (other.coverage.as_str(), other.stdout.as_str()),
        ("admitted", "")
    );

    let done = f.hook(&f.event("PostToolUse", ALICE, "toolu_a1", "a.txt"));
    assert_eq!(done.coverage, "observed", "{}", done.detail);
    let alice = identities(ALICE, "toolu_a1");
    assert_eq!(f.lease_status(&alice.admit), LeaseStatus::Completed);

    let retry = f.hook(&f.event("PreToolUse", BOB, "toolu_b3", "a.txt"));
    assert_eq!(retry.coverage, "admitted", "a fresh attempt proceeds");
}

#[test]
fn duplicate_delivery_replays_and_changed_input_under_one_identity_is_a_mismatch() {
    let mut f = Fixture::new();
    f.start();
    let event = f.event("PreToolUse", ALICE, "toolu_dup", "a.txt");
    assert_eq!(f.hook(&event).coverage, "admitted");
    assert_eq!(f.hook(&event).coverage, "admitted");
    assert_eq!(granted(&f.events()), 1, "a duplicate delivery is a retry");

    let changed = f.hook(&f.event("PreToolUse", ALICE, "toolu_dup", "b.txt"));
    assert_eq!(changed.coverage, "unknown");
    assert!(
        changed.detail.contains("request_id_conflict"),
        "{}",
        changed.detail
    );
    assert_eq!(
        changed.stdout, "",
        "a mismatch is no decision, never a denial"
    );
    assert_eq!(granted(&f.events()), 1);

    let post = f.event("PostToolUse", ALICE, "toolu_dup", "a.txt");
    assert_eq!(f.hook(&post).coverage, "observed");
    assert_eq!(f.hook(&post).coverage, "observed");
    let observed = f
        .events()
        .iter()
        .filter(|e| matches!(e, Event::OperationObserved { .. }))
        .count();
    assert_eq!(observed, 1, "a duplicate post-tool delivery records once");
}

#[test]
fn a_call_delivered_again_after_its_lease_completed_is_not_admitted() {
    let mut f = Fixture::new();
    f.start();
    let event = f.event("PreToolUse", ALICE, "toolu_again", "a.txt");
    assert_eq!(f.hook(&event).coverage, "admitted");
    let post = f.event("PostToolUse", ALICE, "toolu_again", "a.txt");
    assert_eq!(f.hook(&post).coverage, "observed");
    let again = f.hook(&event);
    assert_eq!(again.coverage, "unknown", "{}", again.detail);
    assert!(
        again.detail.contains("no longer current"),
        "{}",
        again.detail
    );
}

#[test]
fn a_result_reported_after_expiry_is_a_late_observation_that_revives_nothing() {
    let mut f = Fixture::new();
    f.ttl_ms = 200;
    f.start();
    assert_eq!(
        f.hook(&f.event("PreToolUse", ALICE, "toolu_slow", "a.txt"))
            .coverage,
        "admitted"
    );
    let slow = identities(ALICE, "toolu_slow");
    support::wait_until(
        "alice's admission to expire",
        Duration::from_secs(10),
        || f.lease_status(&slow.admit) == LeaseStatus::Expired,
    );
    f.ttl_ms = 30_000;
    assert_eq!(
        f.hook(&f.event("PreToolUse", BOB, "toolu_next", "a.txt"))
            .coverage,
        "admitted"
    );
    let late = f.hook(&f.event("PostToolUse", ALICE, "toolu_slow", "a.txt"));
    assert_eq!(late.coverage, "late_observation", "{}", late.detail);
    let alice = identities(ALICE, "toolu_slow");
    let bob = identities(BOB, "toolu_next");
    assert_eq!(f.lease_status(&alice.admit), LeaseStatus::Expired);
    assert_eq!(f.lease_status(&bob.admit), LeaseStatus::Active);
    let holders = f
        .events()
        .into_iter()
        .find_map(|e| match e {
            Event::OperationObserved { observation } => Some(observation.concurrent_holders),
            _ => None,
        })
        .unwrap();
    assert_eq!(holders[0].session_id, format!("claude-code.{BOB}"));
}

#[test]
fn restart_between_pre_and_post_records_an_invalidated_late_observation() {
    let mut f = Fixture::new();
    f.start();
    assert_eq!(
        f.hook(&f.event("PreToolUse", ALICE, "toolu_r", "a.txt"))
            .coverage,
        "admitted"
    );
    f.stop();
    f.start();
    let late = f.hook(&f.event("PostToolUse", ALICE, "toolu_r", "a.txt"));
    assert_eq!(late.coverage, "late_observation", "{}", late.detail);
    assert!(late.detail.contains("invalidated"), "{}", late.detail);
    let alice = identities(ALICE, "toolu_r");
    assert_eq!(f.lease_status(&alice.admit), LeaseStatus::Invalidated);
    assert_eq!(
        f.hook(&f.event("PreToolUse", ALICE, "toolu_r2", "a.txt"))
            .coverage,
        "admitted"
    );
}

#[test]
fn failures_and_interruptions_are_observed_and_release_the_admission() {
    let mut f = Fixture::new();
    f.start();
    f.hook(&f.event("PreToolUse", ALICE, "toolu_f", "a.txt"));
    let failed = f.hook(&f.event("PostToolUseFailure", ALICE, "toolu_f", "a.txt"));
    assert_eq!(failed.coverage, "observed");
    assert_eq!(
        f.lease_status(&identities(ALICE, "toolu_f").admit),
        LeaseStatus::Completed
    );

    f.hook(&f.event("PreToolUse", ALICE, "toolu_i", "a.txt"));
    let mut interrupted = f.event("PostToolUseFailure", ALICE, "toolu_i", "a.txt");
    interrupted["is_interrupt"] = json!(true);
    assert_eq!(f.hook(&interrupted).coverage, "observed");
    let results: Vec<_> = f
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::OperationObserved { observation } => Some(observation.result),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        [
            langspan_core::ToolResult::Failed,
            langspan_core::ToolResult::Interrupted
        ]
    );
}

#[test]
fn a_matching_independently_committed_admission_is_completed_by_the_post_event() {
    let mut f = Fixture::new();
    f.start();
    f.hook(&f.event("PreToolUse", ALICE, "toolu_warm", "b.txt"));
    let ids = identities(ALICE, "toolu_lost");
    let post_event = f.event("PostToolUse", ALICE, "toolu_lost", "a.txt");
    let committed = f.call(
        &ids.admit,
        Command::AdmitTool {
            session_id: ids.session_id.clone(),
            paths: vec!["a.txt".into()],
            ttl_ms: 30_000,
            operation: langspan_core::ToolIdentity {
                operation_id: ids.operation_id.clone(),
                source: "claude-code".into(),
                tool: "Edit".into(),
                input_digest: langspan::hook::input_fingerprint("Edit", &post_event["tool_input"]),
            },
            base: Vec::new(),
            regions: Vec::new(),
            overwrites: Vec::new(),
            whole_file: Vec::new(),
            called: Vec::new(),
            exclusive_files: false,
            revalidated_from: Vec::new(),
            git_ignored: None,
        },
    );
    assert!(matches!(committed.outcome, Outcome::Admitted { .. }));
    let post = f.hook(&post_event);
    assert_eq!(post.coverage, "observed", "{}", post.detail);
    assert_eq!(f.lease_status(&ids.admit), LeaseStatus::Completed);
}

fn added_context(stdout: &str) -> Option<String> {
    let reply: Value = serde_json::from_str(stdout).ok()?;
    let context = reply["hookSpecificOutput"]["additionalContext"].as_str()?;
    assert!(context.chars().count() <= 256, "{context}");
    Some(context.to_owned())
}

fn allowed_uncoordinated(stdout: &str) {
    let told = added_context(stdout).expect("the agent is told");
    assert!(told.contains("your edits are not coordinated"), "{told}");
    assert!(!stdout.contains("permissionDecision"), "{told}");
}

#[test]
fn a_session_hears_once_that_the_coordinator_is_away_and_once_that_it_is_back() {
    let mut f = Fixture::new();
    for outage in ["first", "second"] {
        for session in [ALICE, BOB] {
            for call in 0..3 {
                let id = format!("{outage}-away-{call}");
                let run = f.hook(&f.event("PreToolUse", session, &id, "a.txt"));
                assert_eq!(run.coverage, "unavailable");
                let told = added_context(&run.stdout);
                assert_eq!(told.is_some(), call == 0, "{outage} {id}: {told:?}");
            }
        }
        f.start();
        for (session, file) in [(ALICE, "a.txt"), (BOB, "b.txt")] {
            for call in 0..3 {
                let id = format!("{outage}-back-{call}");
                let run = f.hook(&f.event("PreToolUse", session, &id, file));
                assert_eq!(run.coverage, "admitted", "{}", run.detail);
                let told = added_context(&run.stdout);
                assert_eq!(told.is_some(), call == 0, "{outage} {id}: {told:?}");
                assert!(told.is_none_or(|told| told.contains("LangSpan is back")));
                f.hook(&f.event("PostToolUse", session, &id, file));
            }
        }
        f.stop();
    }
}

fn user_level_hook(f: &Fixture, vendor: &str, budget_ms: &str, event: &Value) -> (String, String) {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::no_real_host(&mut command)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("HOME", &f.base)
        .args(["hook", vendor, "--budget-ms", budget_ms, "--state-dir"])
        .arg(f.state_dir());
    let output = support::hook_output(&mut command, event);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    (String::from_utf8(output.stdout).unwrap(), stderr)
}

#[test]
fn a_session_that_edits_in_a_second_worktree_hears_of_each_outage_and_its_end() {
    let mut f = Fixture::new();
    support::git(&f.root(), &["init", "-q"]);
    support::git(&f.root(), &["add", "."]);
    support::git(&f.root(), &["commit", "-q", "-m", "start"]);
    support::git(
        &f.root(),
        &["worktree", "add", "-q", "-b", "lane", "../second"],
    );
    let second = fs::canonicalize(f.base.join("second")).unwrap();
    let budget = langspan::hook::MAX_BUDGET.as_millis().to_string();
    f.start();
    let start = json!({"session_id": ALICE, "cwd": f.root(),
        "hook_event_name": "SessionStart", "source": "startup"});
    user_level_hook(&f, "claude-code", &budget, &start);
    let away = Some("your edits are not coordinated");
    let steps = [
        (true, None),
        (false, away),
        (true, Some("LangSpan is back")),
        (false, away),
    ];
    for (step, (up, heard)) in steps.into_iter().enumerate() {
        match up {
            true if step > 0 => f.start(),
            false => f.stop(),
            true => {}
        }
        for call in 0..2 {
            let mut edit = f.event("PreToolUse", ALICE, &format!("edit-{step}-{call}"), "a.txt");
            edit["cwd"] = json!(second);
            edit["tool_input"]["file_path"] = json!(second.join("a.txt"));
            let (stdout, stderr) = user_level_hook(&f, "claude-code", &budget, &edit);
            let coverage = if up { "admitted" } else { "unavailable" };
            assert!(
                stderr.contains(&format!(r#""coverage":"{coverage}""#)),
                "{stderr}"
            );
            let told = added_context(&stdout);
            match heard.filter(|_| call == 0) {
                Some(heard) => assert!(told.is_some_and(|t| t.contains(heard)), "{step}: {stdout}"),
                None => assert_eq!(told, None, "{step}"),
            }
        }
    }
}

#[test]
fn a_user_level_codex_session_hears_of_a_coordinator_that_never_answers() {
    let f = Fixture::new();
    support::git(&f.root(), &["init", "-q"]);
    let _listener = silent_coordinator(&f);
    let mut edit = f.event("PreToolUse", ALICE, "toolu_1", "a.txt");
    edit["tool_name"] = json!("apply_patch");
    edit["tool_input"] = json!({"command": "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch"});
    let (stdout, stderr) = user_level_hook(&f, "codex", "300", &edit);
    assert!(stderr.contains(r#""coverage":"timeout""#), "{stderr}");
    allowed_uncoordinated(&stdout);
}

fn silent_coordinator(f: &Fixture) -> std::os::unix::net::UnixListener {
    support::private_dir(&f.state_dir());
    let socket = f.state_dir().join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    listener
}

#[test]
fn every_host_tells_its_agent_of_an_outage_where_the_agent_hears_it() {
    let f = Fixture::new();
    let edit = |name: &str| f.event(name, ALICE, "toolu_1", "a.txt");
    let patch = json!({"command": "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch"});
    let codex = |name: &str| {
        let mut event = edit(name);
        event["tool_name"] = json!("apply_patch");
        event["tool_input"] = patch.clone();
        event["tool_response"] = json!("Success. Updated the following files:\nM a.txt\n");
        event
    };
    let agy = json!({"conversationId": ALICE, "workspacePaths": [f.root()], "stepIdx": 1,
        "toolCall": {"name": "edit_file", "args": {"Path": f.root().join("a.txt")}}});
    let grok = ["--caller", "grok"].as_slice();
    let mut grok_done = edit("PostToolUse");
    grok_done["tool_response"] = json!("The file a.txt has been updated.");
    let calls = [
        ("claude-code", [].as_slice(), edit("PostToolUse"), false),
        ("claude-code", &[], edit("PreToolUse"), true),
        ("codex", &[], codex("PostToolUse"), false),
        ("codex", &[], codex("PreToolUse"), true),
        ("claude-code", grok, edit("PreToolUse"), false),
        ("claude-code", grok, grok_done, true),
        (
            "antigravity",
            &["--event", "PreToolUse"],
            agy.clone(),
            false,
        ),
        ("antigravity", &["--event", "PreInvocation"], agy, true),
    ];
    for (host, (vendor, extra, event, heard)) in calls.iter().enumerate() {
        let state = f.base.join(format!("state-{}", host / 2));
        for first in [true, false] {
            let mut command = support::hook_command(&state, vendor, "demo", &f.root(), extra);
            let output = support::hook_output(&mut command, event);
            let stdout = String::from_utf8(output.stdout).unwrap();
            let said = String::from_utf8(output.stderr).unwrap();
            assert!(
                said.contains(r#""coverage":"unavailable""#),
                "{vendor}: {said}"
            );
            assert_eq!(
                stdout.contains("your edits are not coordinated"),
                *heard && first,
                "{vendor} {extra:?} {event}: {stdout}"
            );
        }
    }
}

#[test]
fn a_session_hears_that_an_overloaded_coordinator_does_not_coordinate_its_edit() {
    let f = Fixture::new();
    let _listener = silent_coordinator(&f);
    let edit = f.event("PreToolUse", ALICE, "toolu_slow", "a.txt");
    let run = f.hook_at(&edit, &f.state_dir(), 300, false);
    assert_eq!(run.coverage, "timeout", "{}", run.detail);
    allowed_uncoordinated(&run.stdout);
}

#[test]
fn unavailable_coordination_and_unsupported_calls_get_no_decision() {
    let mut f = Fixture::new();
    let down = f.hook(&f.event("PreToolUse", ALICE, "toolu_down", "a.txt"));
    assert_eq!(down.coverage, "unavailable");
    allowed_uncoordinated(&down.stdout);

    f.start();
    let mut no_identity = f.event("PreToolUse", ALICE, "x", "a.txt");
    no_identity.as_object_mut().unwrap().remove("tool_use_id");
    let mut bash = f.event("PreToolUse", ALICE, "toolu_bash", "a.txt");
    bash["tool_name"] = json!("Bash");
    let mut outside = f.event("PreToolUse", ALICE, "toolu_out", "a.txt");
    outside["tool_input"]["file_path"] = json!(f.base.join("outside.txt"));
    for time in ["once", "each time"] {
        let unread = f.hook(&bash);
        assert_eq!(unread.coverage, "not_read");
        let told = "LangSpan could not read this Bash call, so this change was not checked";
        assert!(unread.stdout.contains(told), "{time}: {}", unread.stdout);
    }
    for event in [no_identity, outside] {
        let run = f.hook(&event);
        assert_eq!(
            (run.coverage.as_str(), run.stdout.as_str()),
            ("unsupported", "")
        );
    }
    let mut malformed =
        support::hook_command(&f.state_dir(), "claude-code", "demo", &f.root(), &[])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
    malformed
        .stdin
        .take()
        .unwrap()
        .write_all(b"{not json")
        .unwrap();
    let output = malformed.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    assert_eq!(granted(&f.events()), 0);
}
