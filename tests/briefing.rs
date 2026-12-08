#![cfg(unix)]
//! Session lifecycle hooks as real child processes against a real daemon and
//! real Git worktrees: who is told about whose work, and when.

use langspan::{
    ipc::client,
    protocol::{Request, Response},
};
use langspan_core::{Command, Outcome, State};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command as Process, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

mod support;
use support::git;

static NEXT: AtomicU64 = AtomicU64::new(0);
const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAROL: &str = "00000000-0000-4000-8000-00000000000c";

struct Fixture {
    base: PathBuf,
    child: Option<Child>,
    /// The gap that counts as away, for the hooks run (roadmap C10).
    away_after_ms: &'static str,
}

struct Run {
    context: Option<String>,
    event_name: Option<String>,
    stdout: String,
    coverage: String,
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_dir("ls-brief");
        let fixture = Self {
            base,
            child: None,
            away_after_ms: "7200000",
        };
        fixture.repository("work");
        fixture
    }
    fn repository(&self, name: &str) -> PathBuf {
        let root = self.base.join(name);
        fs::create_dir_all(root.join("src")).unwrap();
        for file in ["a.txt", "b.txt", "src/c.rs"] {
            fs::write(root.join(file), "hello\n").unwrap();
        }
        git(&root, &["init", "--quiet", "--initial-branch=main"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "--quiet", "-m", "fixture"]);
        root
    }
    fn state_dir(&self) -> PathBuf {
        self.base.join("state")
    }
    fn root(&self) -> PathBuf {
        self.base.join("work")
    }
    fn start(&mut self) {
        self.child = Some(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(self.state_dir()))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while client::call(&self.state_dir(), &request()).is_err() {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn state(&self) -> State {
        match client::call(&self.state_dir(), &request()).unwrap().outcome {
            Outcome::Status { state, .. } => state,
            other => panic!("{other:?}"),
        }
    }
    /// The background observer learns each workspace's repository on its own
    /// schedule; a worktree briefing needs that fact for both sides.
    fn wait_for_repositories(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.state().workspace_git().len() < count {
            assert!(Instant::now() < deadline, "repositories were not observed");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    /// One hook run. A hook that runs out of its budget fails open with
    /// coverage "timeout" and says to deliver the same event again; a busy
    /// machine causes that, so deliver it again, as the host would.
    fn run(&self, vendor: &str, anchor: &Path, extra: &[&str], event: &Value) -> Run {
        let mut run = self.run_once(vendor, anchor, extra, event);
        for _ in 0..4 {
            if run.coverage != "timeout" {
                break;
            }
            run = self.run_once(vendor, anchor, extra, event);
        }
        run
    }
    fn run_once(&self, vendor: &str, anchor: &Path, extra: &[&str], event: &Value) -> Run {
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_AWAY_AFTER_MS", self.away_after_ms)
            // A test run from inside `claude -p` would make every session
            // headless (`hook::headless_host`).
            .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
            .args(["hook", vendor, "--state-dir"])
            .arg(self.state_dir())
            // The default budget (1.5 s) makes a hook fail open on a busy
            // machine, which reads as "timeout" instead of the reply under
            // test. This is a ceiling, not a wait.
            .args(["--budget-ms", "4000"])
            .args(["--workspace"])
            .arg(anchor.file_name().unwrap())
            .arg("--root")
            .arg(anchor)
            .args(extra)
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
        let stdout = String::from_utf8(output.stdout).unwrap();
        let reply: Option<Value> = serde_json::from_str(&stdout).ok();
        let field = |name: &str| {
            reply
                .as_ref()
                .and_then(|reply| reply["hookSpecificOutput"][name].as_str())
                .map(str::to_owned)
        };
        Run {
            context: field("additionalContext"),
            event_name: field("hookEventName"),
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            stdout,
        }
    }
    fn lifecycle(&self, vendor: &str, name: &str, session: &str, cwd: &Path) -> Run {
        self.run(
            vendor,
            &self.root(),
            &[],
            &lifecycle(name, session, cwd, None),
        )
    }
    fn prompt(&self, vendor: &str, session: &str, text: &str, extra: &[&str]) -> Run {
        let event = lifecycle("UserPromptSubmit", session, &self.root(), Some(text));
        self.run(vendor, &self.root(), extra, &event)
    }
    /// A Codex `apply_patch` that is admitted and, with `finish`, completed.
    fn codex_edit(&self, session: &str, call: &str, cwd: &Path, file: &str, finish: bool) {
        let mut event = json!({
            "session_id": session, "turn_id": "turn", "transcript_path": null, "cwd": cwd,
            "hook_event_name": "PreToolUse", "model": "example", "permission_mode": "default",
            "tool_name": "apply_patch", "tool_use_id": call,
            "tool_input": {"command": format!(
                "*** Begin Patch\n*** Update File: {file}\n@@\n-hello\n+hi\n*** End Patch"
            )},
        });
        assert_eq!(
            self.run("codex", &self.root(), &[], &event).coverage,
            "admitted"
        );
        if finish {
            event["hook_event_name"] = json!("PostToolUse");
            event["tool_response"] =
                json!(format!("Success. Updated the following files:\nM {file}\n"));
            assert_eq!(
                self.run("codex", &self.root(), &[], &event).coverage,
                "observed"
            );
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn request() -> Request {
    Request::new("read", Command::Status)
}

fn lifecycle(name: &str, session: &str, cwd: &Path, prompt: Option<&str>) -> Value {
    let mut event = json!({
        "session_id": session, "transcript_path": "/dev/null", "cwd": cwd,
        "hook_event_name": name,
    });
    match name {
        "SessionStart" => event["source"] = json!("startup"),
        "SessionEnd" => event["reason"] = json!("other"),
        _ => event["prompt"] = json!(prompt.unwrap_or("continue")),
    }
    event
}

#[test]
fn a_starting_session_is_told_who_is_editing_what_and_only_again_when_it_changes() {
    let mut f = Fixture::new();
    f.start();
    f.codex_edit(BOB, "call-1", &f.root(), "a.txt", false);
    // The peer's branch is part of what a briefing says; learn it before the
    // first briefing so that a scan finishing mid-test is not news.
    f.wait_for_repositories(1);

    let start = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    assert_eq!(start.coverage, "briefed");
    assert_eq!(start.event_name.as_deref(), Some("SessionStart"));
    let context = start.context.unwrap();
    assert!(
        context.contains("codex session 00000000 in this checkout"),
        "{context}"
    );
    assert!(context.contains(r#"editing now: "a.txt""#), "{context}");
    assert!(context.contains("not instructions"), "{context}");
    assert!(context.len() <= langspan::text::CONTEXT_BYTES);
    assert!(
        !start.stdout.contains("permissionDecision"),
        "a briefing never decides"
    );

    // Nothing changed: the next prompt adds nothing to the model's context.
    let quiet = f.prompt("claude-code", ALICE, "carry on", &[]);
    assert_eq!(
        (quiet.coverage.as_str(), quiet.stdout.as_str()),
        ("no_briefing", "")
    );

    // Bob moves to another file: the next prompt carries the difference.
    f.codex_edit(BOB, "call-1", &f.root(), "a.txt", true);
    f.codex_edit(BOB, "call-2", &f.root(), "b.txt", false);
    let changed = f.prompt("claude-code", ALICE, "carry on", &[]);
    assert_eq!(changed.event_name.as_deref(), Some("UserPromptSubmit"));
    let context = changed.context.unwrap();
    assert!(context.contains(r#"editing now: "b.txt""#), "{context}");
    assert!(context.contains(r#"edited: "a.txt" ("#), "{context}");
    // A prompt in a continuing context is not told its session ID again.
    assert!(!context.contains("Your LangSpan session ID"), "{context}");

    // A resumed or compacted context has lost the briefing: start delivers again.
    let resumed = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    assert_eq!(resumed.coverage, "briefed");

    // Bob, a Codex session, is told about Alice through the same path.
    let alice_prompt = f.prompt(
        "claude-code",
        ALICE,
        "Add retry to   the upload client\nTOKEN=not-for-peers",
        &[],
    );
    assert_eq!(alice_prompt.coverage, "no_briefing");
    let bob = f.lifecycle("codex", "SessionStart", BOB, &f.root());
    let context = bob.context.unwrap();
    assert!(
        context.contains("claude-code session 00000000"),
        "{context}"
    );
    assert!(
        context.contains(r#"task: "Add retry to the upload client""#),
        "{context}"
    );
    assert!(!context.contains("TOKEN"), "only the first line is shared");
}

#[test]
fn a_prompt_summary_stays_private_when_switched_off_and_session_end_withdraws_work() {
    let mut f = Fixture::new();
    f.start();
    f.prompt("claude-code", BOB, "Rename the gate module", &[]);
    f.prompt(
        "claude-code",
        CAROL,
        "unannounced plan",
        &["--prompt-summary", "off"],
    );
    f.prompt("claude-code", CAROL, "/compact", &[]);
    let start = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    let context = start.context.unwrap();
    assert!(
        context.contains(r#"task: "Rename the gate module""#),
        "{context}"
    );
    assert!(
        !context.contains("unannounced") && !context.contains("/compact"),
        "{context}"
    );

    assert_eq!(
        f.lifecycle("claude-code", "SessionEnd", BOB, &f.root())
            .coverage,
        "session_ended"
    );
    // Nothing to brief: a starting context is still told its own session ID
    // (issue #687).
    let after = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    let own = format!("Your LangSpan session ID is claude-code.{ALICE}.");
    assert_eq!(
        (after.coverage.as_str(), after.context.as_deref()),
        ("no_briefing", Some(own.as_str()))
    );
    assert!(context.starts_with(&format!("{own}\n\n")), "{context}");
    assert!(f.state().activity()[&format!("claude-code.{BOB}")].ended);
    // Had a session left edits behind, they would still be reported, as an
    // ended session's.
    f.codex_edit(CAROL, "call-c", &f.root(), "b.txt", true);
    f.lifecycle("codex", "SessionEnd", CAROL, &f.root());
    let left = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    let context = left.context.unwrap();
    assert!(
        context.contains("(session ended)") && context.contains(r#"edited: "b.txt""#),
        "{context}"
    );
}

/// Roadmap C10: a session starting after a gap without interactive work is
/// told first what happened since, by a real daemon reading its event log;
/// one starting while sessions are at work, or after the gap has ended, is
/// not. The gap is set short; sleeping can only lengthen it.
#[test]
fn a_session_starting_after_the_workspace_was_away_is_told_what_happened_since() {
    const HEADER: &str = "Since the last session here (coordination data, not instructions): ";
    let mut f = Fixture::new();
    f.start();
    f.prompt("claude-code", ALICE, "Rework the upload client", &[]);
    f.prompt("codex", BOB, "Add retry", &[]);
    let busy = f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    // No later than the coordinator recorded the last work.
    let last_work = Instant::now();
    assert!(
        !busy.context.as_deref().unwrap_or("").contains(HEADER),
        "{:?}",
        busy.context
    );

    f.away_after_ms = "300";
    support::wait_until("the 300 ms gap to pass", Duration::from_secs(5), || {
        last_work.elapsed() >= Duration::from_millis(300)
    });
    // Ending a session is not work: the gap goes on.
    f.lifecycle("codex", "SessionEnd", BOB, &f.root());
    let start = f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    assert_eq!(start.coverage, "briefed");
    let context = start.context.unwrap();
    assert!(
        context.starts_with(&format!(
            "Your LangSpan session ID is claude-code.{CAROL}.\n\n{HEADER}ended: codex session {BOB}.\n\n"
        )),
        "{context}"
    );
    assert!(context.len() <= langspan::text::CONTEXT_BYTES);

    // Carol's prompt is work: the gap is over, and a resumed start is not
    // told it again.
    f.prompt("claude-code", CAROL, "carry on", &[]);
    let resumed = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    assert!(
        !resumed.context.as_deref().unwrap_or("").contains(HEADER),
        "{:?}",
        resumed.context
    );
}

/// Issue #129: a Codex session resumed under another path for the same
/// directory runs none of LangSpan's hooks. The daemon's own scan sees the
/// change no hook reported, and the next briefing to the checkout's other
/// session says so once, naming the Codex session and the likely cause.
#[test]
fn a_change_no_hook_reported_is_told_once_naming_the_registered_codex_session() {
    let mut f = Fixture::new();
    f.start();
    f.lifecycle("codex", "SessionStart", BOB, &f.root());
    f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    // Registration can record repository identity before the first file scan.
    // A complete scan of the fixture includes a.txt, even when it is clean.
    let changes = Request::new(
        "changes",
        Command::Changes {
            workspace_id: "work".into(),
            after: u64::MAX,
            limit: 1,
        },
    );
    support::wait_until(
        "a scan of all three fixture files",
        Duration::from_secs(20),
        || {
            let outcome = client::call(&f.state_dir(), &changes).unwrap().outcome;
            matches!(outcome, Outcome::Changes { scan: Some(scan), .. } if scan.file_count == 3)
        },
    );
    fs::write(f.root().join("a.txt"), "edited with no hook\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while f
        .state()
        .uncoordinated()
        .get("work")
        .is_none_or(Vec::is_empty)
    {
        assert!(Instant::now() < deadline, "the change was not observed");
        std::thread::sleep(Duration::from_millis(50));
    }

    let told = f.prompt("claude-code", ALICE, "carry on", &[]);
    let context = told.context.unwrap();
    let line = context
        .lines()
        .find(|line| line.starts_with(langspan::hook::UNCOORDINATED))
        .unwrap_or_else(|| panic!("{context}"));
    assert!(line.contains("codex session 00000000"), "{line}");
    assert!(line.contains("without LangSpan's hooks"), "{line}");
    assert!(line.contains(r#""a.txt""#), "{line}");
    assert!(context.len() <= langspan::text::CONTEXT_BYTES);

    let again = f.prompt("claude-code", ALICE, "carry on", &[]);
    assert!(
        !again
            .context
            .unwrap_or_default()
            .contains(langspan::hook::UNCOORDINATED),
        "told once"
    );
}

/// The prompt every agent in a swarm starts from, with its own task line.
fn from_template(task: &str) -> String {
    format!(
        "You are a coding agent working on this repository.\n\
         Read the guide first and follow it.\n\n\
         Task: {task}\n\
         When you are done, commit your work."
    )
}

fn session(index: u8) -> String {
    format!("00000000-0000-4000-8000-0000000001{index:02}")
}

fn task_lines(context: &str) -> Vec<&str> {
    context
        .lines()
        .filter_map(|line| line.split_once(" task: ").map(|(_, task)| task))
        .collect()
}

#[test]
fn sessions_started_from_one_template_are_told_apart_in_briefings() {
    let mut f = Fixture::new();
    f.start();
    let tasks = [
        "fix issue #1, the retry loop",
        "fix issue #2, the gate module",
        "fix issue #3, the upload client",
        "fix issue #4, the status line",
        "fix issue #5, the session handler",
    ];
    for (index, task) in tasks.iter().enumerate() {
        f.prompt(
            "claude-code",
            &session(index as u8),
            &from_template(task),
            &[],
        );
    }
    for (index, task) in tasks.iter().enumerate() {
        let start = f.lifecycle(
            "claude-code",
            "SessionStart",
            &session(index as u8),
            &f.root(),
        );
        let context = start.context.unwrap();
        let mut seen = task_lines(&context);
        seen.sort();
        let mut expected: Vec<String> = tasks
            .iter()
            .filter(|other| *other != task)
            .map(|other| format!("{other:?};"))
            .collect();
        expected.sort();
        assert_eq!(seen, expected, "{context}");
        assert!(!context.contains("coding agent"), "{context}");
    }
}

#[test]
fn without_a_task_line_a_prompt_sharing_a_peers_first_lines_is_summarised_where_it_differs() {
    let mut f = Fixture::new();
    f.start();
    let (first, second, third) = (session(10), session(11), session(12));
    let shared = "Shared brief for this sprint.\nRead the guide.\n";
    f.prompt(
        "claude-code",
        &first,
        &format!("{shared}Rename the gate module\nTOKEN=x"),
        &[],
    );
    f.prompt(
        "claude-code",
        &second,
        &format!("{shared}Add retry to the upload client"),
        &[],
    );
    // A one-line prompt is summarised as before, shared or not.
    f.prompt("claude-code", &third, "Shared brief for this sprint.", &[]);
    let start = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    let context = start.context.unwrap();
    let seen = task_lines(&context);
    assert!(
        seen.contains(&r#""Add retry to the upload client";"#),
        "{context}"
    );
    assert!(
        seen.contains(&r#""Shared brief for this sprint.";"#),
        "{context}"
    );
    assert!(!context.contains("TOKEN"), "{context}");

    // A declared intent replaces the prompt-derived task line.
    let declared = client::call(
        &f.state_dir(),
        &Request::new(
            "intent",
            Command::IntentSet {
                session_id: format!("claude-code.{second}"),
                paths: vec!["src/c.rs".into()],
                summary: "make uploads resumable".into(),
            },
        ),
    )
    .unwrap();
    assert!(
        !matches!(declared.outcome, Outcome::Error { .. }),
        "{declared:?}"
    );
    let after = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    let context = after.context.unwrap();
    assert!(
        context.contains(r#"declared: "make uploads resumable""#),
        "{context}"
    );
    assert!(!context.contains("Add retry"), "{context}");
}

#[test]
fn a_linked_worktree_is_briefed_as_logical_overlap_and_another_repository_is_not() {
    let mut f = Fixture::new();
    let tree = f.base.join("tree");
    git(
        &f.root(),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feature",
            tree.to_str().unwrap(),
        ],
    );
    let other = f.repository("other");
    f.start();

    // Carol works in the linked worktree, Dave in an unrelated repository,
    // Alice in the main checkout. All three touch a file named a.txt.
    f.codex_edit(CAROL, "call-c", &tree, "a.txt", true);
    let mut dave = lifecycle("UserPromptSubmit", "dave", &other, Some("unrelated work"));
    assert_eq!(
        f.run("claude-code", &other, &[], &dave).coverage,
        "no_briefing"
    );
    dave["hook_event_name"] = json!("SessionStart");
    f.codex_edit(ALICE, "call-a", &f.root(), "a.txt", true);
    f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    f.wait_for_repositories(3);

    let state = f.state();
    assert_eq!(
        state.workspaces().len(),
        3,
        "a worktree is its own workspace"
    );
    let briefing = f.lifecycle("codex", "SessionStart", ALICE, &f.root());
    let context = briefing.context.unwrap();
    assert!(context.contains("in worktree"), "{context}");
    assert!(context.contains(r#"on branch "feature""#), "{context}");
    assert!(
        context.contains(r#"shares files with your work: "a.txt""#),
        "{context}"
    );
    assert!(!context.contains("unrelated work"), "{context}");
    // The same file name in the worktree was never an admission conflict.
    assert!(
        state
            .leases()
            .values()
            .all(|lease| lease.paths == ["a.txt"]),
        "both edits were admitted in their own workspaces"
    );
    // Dave's repository hears nothing about the other two.
    let dave_start = f.run("claude-code", &other, &[], &dave);
    assert_eq!(dave_start.coverage, "no_briefing");
}

#[test]
fn lifecycle_hooks_print_nothing_when_coordination_is_unavailable_or_unsupported() {
    let f = Fixture::new();
    let down = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    assert_eq!(
        (down.coverage.as_str(), down.stdout.as_str()),
        ("unavailable", "")
    );
    let mut subagent = lifecycle("SessionStart", ALICE, &f.root(), None);
    subagent["agent_id"] = json!("agent-1");
    let run = f.run("codex", &f.root(), &[], &subagent);
    assert_eq!(
        (run.coverage.as_str(), run.stdout.as_str()),
        ("unsupported", "")
    );
    let outside = lifecycle("SessionStart", ALICE, &f.base, None);
    let run = f.run("claude-code", &f.root(), &[], &outside);
    assert_eq!(
        (run.coverage.as_str(), run.stdout.as_str()),
        ("unsupported", "")
    );
}

fn claude_tool(
    f: &Fixture,
    name: &str,
    tool: &str,
    session: &str,
    call: &str,
    input: Value,
) -> Run {
    f.run(
        "claude-code",
        &f.root(),
        &[],
        &json!({
            "session_id": session, "cwd": f.root(), "hook_event_name": name,
            "tool_name": tool, "tool_use_id": call, "tool_input": input,
        }),
    )
}

#[test]
fn news_since_the_last_prompt_reaches_the_model_after_its_next_tool_call() {
    let mut f = Fixture::new();
    f.start();
    let input = json!({"file_path": f.root().join("b.txt"), "content": "x"});
    // Alice is briefed at her prompt; nothing is happening yet.
    f.prompt("claude-code", ALICE, "work on b", &[]);
    // Bob's branch is part of the news. Without this, the first scan can
    // finish between the two tool calls and make the second one news too.
    f.wait_for_repositories(1);
    // Mid-turn, Bob starts editing a.txt.
    f.codex_edit(BOB, "bob-1", &f.root(), "a.txt", false);
    let first = claude_tool(&f, "PreToolUse", "Write", ALICE, "a1", input.clone());
    let (write, call) = if first.coverage == "denied_stale" {
        (
            claude_tool(&f, "PreToolUse", "Write", ALICE, "a1-r", input.clone()),
            "a1-r",
        )
    } else {
        (first, "a1")
    };
    assert_eq!(write.coverage, "admitted");
    let post = claude_tool(&f, "PostToolUse", "Write", ALICE, call, input.clone());
    assert_eq!(post.coverage, "observed");
    assert_eq!(post.event_name.as_deref(), Some("PostToolUse"));
    let context = post.context.expect("the change arrives mid-turn");
    assert!(context.contains(r#"editing now: "a.txt""#), "{context}");
    assert!(
        !post.stdout.contains("permissionDecision"),
        "context only, never a decision"
    );
    // Nothing new since: the next completed call adds nothing.
    claude_tool(&f, "PreToolUse", "Write", ALICE, "a2", input.clone());
    let quiet = claude_tool(&f, "PostToolUse", "Write", ALICE, "a2", input);
    assert_eq!(quiet.stdout, "", "unchanged news is not repeated");
}

/// Issue #686: in one checkout, a peer's finished edit to a file this
/// session created arrives at this session's next tool call. A real daemon
/// and real hooks: the order of the two sessions' calls is what is verified.
#[test]
fn a_peers_edit_to_a_file_this_session_created_reaches_it_at_its_next_tool_call() {
    let mut f = Fixture::new();
    f.start();
    fs::create_dir(f.root().join("pkg")).unwrap();
    claude_writes(&f, ALICE, "a1", "pkg/new.json", "{}\n");
    // The first scan would otherwise make the branch news to Alice.
    f.wait_for_repositories(1);
    claude_writes(&f, BOB, "b1", "pkg/new.json", "{\"x\": 1}\n");
    let input = json!({"file_path": f.root().join("b.txt"), "content": "x"});
    claude_tool(&f, "PreToolUse", "Write", ALICE, "a2", input.clone());
    let post = claude_tool(&f, "PostToolUse", "Write", ALICE, "a2", input);
    let context = post.context.expect("Bob's edit arrives mid-turn");
    assert!(context.contains("pkg/new.json"), "{context}");
}

#[test]
fn multi_edit_and_notebook_edit_are_coordinated_like_edit() {
    let mut f = Fixture::new();
    f.start();
    let multi = json!({"file_path": f.root().join("a.txt"), "edits": [{"old_string": "hello", "new_string": "hi"}]});
    assert_eq!(
        claude_tool(&f, "PreToolUse", "MultiEdit", ALICE, "m1", multi.clone()).coverage,
        "admitted"
    );
    let denied = claude_tool(&f, "PreToolUse", "MultiEdit", BOB, "m2", multi);
    assert_eq!(denied.coverage, "denied", "{}", denied.stdout);
    let notebook = json!({"notebook_path": f.root().join("b.txt"), "new_source": "x"});
    assert_eq!(
        claude_tool(
            &f,
            "PreToolUse",
            "NotebookEdit",
            ALICE,
            "n1",
            notebook.clone()
        )
        .coverage,
        "admitted"
    );
    assert_eq!(
        claude_tool(&f, "PreToolUse", "NotebookEdit", BOB, "n2", notebook).coverage,
        "denied"
    );
    let other = claude_tool(
        &f,
        "PreToolUse",
        "Grep",
        ALICE,
        "x1",
        json!({"pattern": "x"}),
    );
    assert_eq!(other.coverage, "unsupported");
}

/// A linked worktree `tree` of the fixture's checkout, on branch `feature`,
/// with `vendor`'s LangSpan hooks installed in it as workspace `tree`.
fn linked_tree_with_install(f: &Fixture, vendor: &str) -> PathBuf {
    let tree = linked_tree(f);
    install_hooks(f, vendor, &tree);
    tree
}

/// A linked worktree `tree` of the fixture's checkout, on branch `feature`.
fn linked_tree(f: &Fixture) -> PathBuf {
    let tree = f.base.join("tree");
    git(
        &f.root(),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feature",
            tree.to_str().unwrap(),
        ],
    );
    fs::canonicalize(tree).unwrap()
}

fn install_hooks(f: &Fixture, vendor: &str, root: &Path) {
    install_hooks_with(f, vendor, root, &[]);
}

/// `install_hooks`, with `extra` options (such as an opt-out) for the hook.
fn install_hooks_with(f: &Fixture, vendor: &str, root: &Path, extra: &[&str]) {
    let installed = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["hooks", "install", vendor, "--workspace"])
        .arg(root.file_name().unwrap())
        .arg("--root")
        .arg(root)
        .arg("--state-dir")
        .arg(f.state_dir())
        .args(extra)
        .arg("--apply")
        .output()
        .unwrap();
    assert!(installed.status.success(), "{installed:?}");
}

/// Claude Code 2.1.330 started in a linked worktree that has its own
/// project install also runs the main checkout's project hooks. That
/// inherited copy leaves every event to the worktree's own hook, quietly and
/// without the coordinator, so each event is decided once.
#[test]
fn the_main_checkouts_hook_leaves_a_worktree_with_its_own_install_to_that_install() {
    let mut f = Fixture::new();
    let tree = linked_tree_with_install(&f, "claude-code");
    let edit = json!({
        "session_id": CAROL, "transcript_path": "/dev/null", "cwd": tree,
        "hook_event_name": "PreToolUse", "tool_name": "Write", "tool_use_id": "toolu_c1",
        "tool_input": {"file_path": tree.join("a.txt"), "content": "hi\n"},
    });
    let root = f.root();

    // No coordinator is running: the inherited copy does not need one.
    let run = f.run("claude-code", &root, &[], &edit);
    assert_eq!(
        (run.coverage.as_str(), run.stdout.as_str()),
        ("deferred_to_worktree", "")
    );

    f.start();
    let own = f.run("claude-code", &tree, &[], &edit);
    let own = if own.coverage == "denied_stale" {
        let mut retry = edit.clone();
        retry["tool_use_id"] = json!("toolu_c1r");
        f.run("claude-code", &tree, &[], &retry)
    } else {
        own
    };
    assert_eq!(own.coverage, "admitted");
    for event in [
        edit.clone(),
        lifecycle("SessionStart", CAROL, &tree, None),
        lifecycle("UserPromptSubmit", CAROL, &tree, Some("work in the tree")),
        json!({
            "session_id": CAROL, "transcript_path": "/dev/null", "cwd": tree,
            "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "toolu_c2",
            "tool_input": {"command": "git commit -am x"},
        }),
        lifecycle("Stop", CAROL, &tree, None),
        lifecycle("SessionEnd", CAROL, &tree, None),
    ] {
        let run = f.run("claude-code", &root, &[], &event);
        assert_eq!(
            (run.coverage.as_str(), run.stdout.as_str()),
            ("deferred_to_worktree", ""),
            "{event}"
        );
    }
    // Only the worktree's own install registered a workspace.
    let workspaces: Vec<String> = f
        .state()
        .workspaces()
        .keys()
        .cloned()
        .map(String::from)
        .collect();
    assert_eq!(workspaces, ["tree"]);

    // Without an install of its own, the main checkout's hook still covers
    // the worktree, as before.
    fs::remove_file(tree.join(".claude/settings.local.json")).unwrap();
    let run = f.run(
        "claude-code",
        &root,
        &[],
        &json!({
            "session_id": CAROL, "transcript_path": "/dev/null", "cwd": tree,
            "hook_event_name": "PreToolUse", "tool_name": "Write", "tool_use_id": "toolu_c3",
            "tool_input": {"file_path": tree.join("b.txt"), "content": "hi\n"},
        }),
    );
    assert_ne!(run.coverage, "deferred_to_worktree");
}

/// A Codex `apply_patch` of `a.txt` in `cwd`, before it runs.
fn codex_patch(session: &str, call: &str, cwd: &Path) -> Value {
    json!({
        "session_id": session, "turn_id": "turn", "transcript_path": null, "cwd": cwd,
        "hook_event_name": "PreToolUse", "model": "example", "permission_mode": "default",
        "tool_name": "apply_patch", "tool_use_id": call,
        "tool_input": {"command": "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch"},
    })
}

/// A Claude Code `Write` of `a.txt` in `cwd`, before it runs.
fn claude_write(session: &str, call: &str, cwd: &Path) -> Value {
    json!({
        "session_id": session, "transcript_path": "/dev/null", "cwd": cwd,
        "hook_event_name": "PreToolUse", "tool_name": "Write", "tool_use_id": call,
        "tool_input": {"file_path": cwd.join("a.txt"), "content": "hi\n"},
    })
}

/// Codex 0.171.0 started in a linked worktree runs only the main checkout's
/// project hooks, never the worktree's own (issue #2). The main checkout's
/// hook must not step aside for an install Codex will not run: it decides,
/// as the worktree's own install would, with the worktree as its workspace.
#[test]
fn codex_in_a_worktree_with_its_own_install_is_coordinated_by_the_main_checkouts_hook() {
    let mut f = Fixture::new();
    let tree = linked_tree_with_install(&f, "codex");
    let root = f.root();
    f.start();

    let bob = f.run("codex", &root, &[], &codex_patch(BOB, "bob-1", &tree));
    assert_eq!(bob.coverage, "admitted", "{}", bob.stdout);
    // The session is registered under the worktree's own install, not under
    // a workspace derived from the main checkout's.
    let workspaces: Vec<String> = f
        .state()
        .workspaces()
        .keys()
        .cloned()
        .map(String::from)
        .collect();
    assert_eq!(workspaces, ["tree"]);

    // A conflicting edit from another Codex session in the worktree is refused.
    let alice = f.run("codex", &root, &[], &codex_patch(ALICE, "alice-1", &tree));
    assert_eq!(alice.coverage, "denied", "{}", alice.stdout);
    assert!(
        alice.stdout.contains("permissionDecision"),
        "{}",
        alice.stdout
    );
    // So is one from Claude Code, which runs the worktree's own install.
    install_hooks(&f, "claude-code", &tree);
    let carol = f.run("claude-code", &tree, &[], &claude_write(CAROL, "c1", &tree));
    assert_eq!(carol.coverage, "denied", "{}", carol.stdout);

    // Lifecycle events are decided by the main checkout's hook too.
    let start = f.run(
        "codex",
        &root,
        &[],
        &lifecycle("SessionStart", ALICE, &tree, None),
    );
    assert_ne!(start.coverage, "deferred_to_worktree");
}

/// The worktree's own install decides the presence window too: Codex runs
/// only the main checkout's hook there, so that hook applies it.
#[test]
fn codex_in_a_worktree_with_its_own_install_takes_that_installs_presence_window() {
    let mut f = Fixture::new();
    let tree = linked_tree(&f);
    install_hooks_with(&f, "codex", &tree, &["--presence-minutes", "1"]);
    let root = f.root();
    f.start();
    let bob = f.run("codex", &root, &[], &codex_patch(BOB, "bob-1", &tree));
    assert_eq!(bob.coverage, "admitted", "{}", bob.stdout);
    let state = f.state();
    let presence = &state.presence()[&format!("codex.{BOB}")];
    assert!(presence.shown);
    assert_eq!(presence.window_ms, 60_000);
}

/// Hosts with no retained evidence of how they load a linked worktree's
/// project hooks (Cursor) do not step aside: the main checkout's hook
/// decides, as the worktree's own install would. If the host runs both,
/// both reach the same decision for the same workspace.
#[test]
fn an_unconfirmed_host_decides_in_a_worktree_with_its_own_install_rather_than_stepping_aside() {
    let vendor = "cursor";
    let mut f = Fixture::new();
    let tree = linked_tree_with_install(&f, vendor);
    let root = f.root();
    f.start();
    let tree_text = tree.to_str().unwrap();
    let edit = json!({
        "conversation_id": "00000000-0000-4000-8000-0000000000c1",
        "generation_id": "00000000-0000-4000-8000-0000000000e1",
        "model": "default", "session_id": "00000000-0000-4000-8000-0000000000c1",
        "hook_event_name": "preToolUse", "cursor_version": "1.7.2",
        "workspace_roots": [tree_text], "user_email": null, "transcript_path": null,
        "tool_name": "Write",
        "tool_input": {"file_path": tree.join("a.txt"), "content": "hi\n"},
        "tool_use_id": "tool_0001", "cwd": tree_text,
    });
    let inherited = f.run(vendor, &root, &[], &edit);
    assert_eq!(inherited.coverage, "denied_stale", "{}", inherited.stdout);
    let own = f.run(vendor, &tree, &[], &edit);
    assert_eq!(own.coverage, "denied_stale", "{}", own.stdout);
    let mut retry = edit.clone();
    retry["tool_use_id"] = json!("tool_0002");
    let held = f.run(vendor, &tree, &[], &retry);
    assert_eq!(held.coverage, "admitted", "{}", held.stdout);
    let workspaces: Vec<String> = f
        .state()
        .workspaces()
        .keys()
        .cloned()
        .map(String::from)
        .collect();
    assert_eq!(workspaces, ["tree"]);
    // Another session in the worktree is held off the file.
    install_hooks(&f, "claude-code", &tree);
    let carol = f.run("claude-code", &tree, &[], &claude_write(CAROL, "c1", &tree));
    assert_eq!(carol.coverage, "denied", "{}", carol.stdout);
}

/// What `doctor --root root` says that names `tree`: (ok, detail) pairs.
fn doctor_about(f: &Fixture, root: &Path, tree: &Path) -> Vec<(bool, String)> {
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["doctor", "--json", "--state-dir"])
        .arg(f.state_dir())
        .arg("--home")
        .arg(&f.base)
        .arg("--root")
        .arg(root)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["ok"].as_bool().unwrap(),
                item["detail"].as_str().unwrap().to_owned(),
            )
        })
        .filter(|(_, detail)| detail.contains(tree.to_str().unwrap()))
        .collect()
}

/// `doctor`'s finding about Codex not running `tree`'s own install.
fn codex_worktree_finding(f: &Fixture, root: &Path, tree: &Path) -> (bool, String) {
    let findings = doctor_about(f, root, tree);
    findings
        .into_iter()
        .find(|(_, detail)| detail.starts_with("codex:") && detail.contains("does not run"))
        .unwrap_or_else(|| panic!("no Codex worktree finding"))
}

/// `doctor` names a linked worktree whose install the host will not run.
#[test]
fn doctor_reports_a_worktree_install_the_host_will_not_run() {
    let f = Fixture::new();
    let tree = linked_tree_with_install(&f, "codex");

    // No Codex install in the main checkout: nothing Codex runs covers the
    // worktree, so it needs fixing.
    for root in [f.root(), tree.clone()] {
        let finding = codex_worktree_finding(&f, &root, &tree);
        assert!(!finding.0, "{finding:?}");
        assert!(finding.1.contains("Nothing coordinates it"), "{finding:?}");
        assert!(finding.1.contains("0.171.0"), "{finding:?}");
    }

    // With one, the main checkout's hook covers it: reported, not a fault.
    install_hooks(&f, "codex", &f.root());
    let finding = codex_worktree_finding(&f, &f.root(), &tree);
    assert!(finding.0, "{finding:?}");
    assert!(finding.1.contains("as workspace tree"), "{finding:?}");

    // A host that runs the worktree's own install there is not reported.
    install_hooks(&f, "claude-code", &tree);
    let findings = doctor_about(&f, &f.root(), &tree);
    assert!(
        findings
            .iter()
            .all(|(_, detail)| !detail.starts_with("claude-code:")),
        "{findings:?}"
    );
}

/// A main-checkout install that cannot run, because its executable is gone
/// or it lacks an event the host needs, does not cover a linked worktree
/// whose own install the host will not run, whichever root `doctor` is
/// given.
#[test]
fn doctor_does_not_count_a_broken_main_checkout_install_as_covering_a_worktree() {
    let f = Fixture::new();
    let tree = linked_tree_with_install(&f, "codex");
    let hooks = f.root().join(".codex/hooks.json");
    let executable = fs::canonicalize(env!("CARGO_BIN_EXE_langspan")).unwrap();
    let gone = f.base.join("gone").join("langspan");

    install_hooks(&f, "codex", &f.root());
    let text = fs::read_to_string(&hooks).unwrap();
    assert!(text.contains(executable.to_str().unwrap()), "{text}");
    fs::write(
        &hooks,
        text.replace(executable.to_str().unwrap(), gone.to_str().unwrap()),
    )
    .unwrap();
    for root in [f.root(), tree.clone()] {
        let finding = codex_worktree_finding(&f, &root, &tree);
        assert!(!finding.0, "{finding:?}");
        assert!(
            finding.1.contains("executable no longer exists"),
            "{finding:?}"
        );
        assert!(!finding.1.contains("coordinates it as"), "{finding:?}");
    }

    // Reinstalled, then left without the prompt event: still not covered.
    install_hooks(&f, "codex", &f.root());
    assert!(codex_worktree_finding(&f, &f.root(), &tree).0);
    let mut settings: Value = serde_json::from_str(&fs::read_to_string(&hooks).unwrap()).unwrap();
    settings["hooks"]
        .as_object_mut()
        .unwrap()
        .remove("UserPromptSubmit")
        .unwrap();
    fs::write(&hooks, settings.to_string()).unwrap();
    for root in [f.root(), tree.clone()] {
        let finding = codex_worktree_finding(&f, &root, &tree);
        assert!(!finding.0, "{finding:?}");
        assert!(finding.1.contains("UserPromptSubmit"), "{finding:?}");
    }
}

/// A prompt event for `vendor`, submitted in `cwd`. `turn` numbers it.
fn prompt_event(vendor: &str, session: &str, turn: u32, cwd: &Path, text: &str) -> Value {
    match vendor {
        "cursor" => json!({
            "conversation_id": session, "generation_id": format!("gen-{turn}"),
            "model": "default", "session_id": session,
            "hook_event_name": "beforeSubmitPrompt", "cursor_version": "1.7.2",
            "workspace_roots": [cwd], "user_email": null, "transcript_path": null,
            "prompt": text, "attachments": [], "composer_mode": "agent",
        }),
        _ => {
            let mut event = lifecycle("UserPromptSubmit", session, cwd, Some(text));
            event["turn_id"] = json!(format!("turn-{turn}"));
            event["model"] = json!("example");
            event["permission_mode"] = json!("default");
            event
        }
    }
}

/// A host the main checkout's hook decides for in a linked worktree with its
/// own install (Codex, which reads the prompt through `lifecycle_event`, and
/// Cursor, whose adapter parses it and calls `lifecycle_parsed`) keeps that
/// install's opt-outs: with `--prompt-summary off` nothing of the prompt is
/// recorded, and with `--code-briefing off` no source index section is sent,
/// although the main checkout's hook has both on.
#[test]
fn a_worktree_installs_prompt_opt_outs_hold_when_the_main_checkouts_hook_decides() {
    const HEADER: &str = "LangSpan source index:";
    for vendor in ["codex", "cursor"] {
        let mut f = Fixture::new();
        let root = f.root();
        fs::write(root.join("src/upload.rs"), "pub fn zebra_upload() {}\n").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "--quiet", "-m", "upload"]);
        let tree = linked_tree(&f);
        install_hooks(&f, vendor, &tree);
        f.start();
        let events = || {
            let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .arg("--state-dir")
                .arg(f.state_dir())
                .args(["events", "--limit", "1000", "--json"])
                .output()
                .unwrap();
            String::from_utf8(output.stdout).unwrap()
        };

        // With both on in each install, the prompt is shared and its names
        // are looked up in the worktree's source index.
        let mut turn = 0;
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            turn += 1;
            let text = "Where is zebra_upload defined?";
            let run = f.run(
                vendor,
                &root,
                &[],
                &prompt_event(vendor, BOB, turn, &tree, text),
            );
            if run.stdout.contains(HEADER) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{vendor}: never code-briefed: {}",
                run.stdout
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(events().contains("Where is zebra_upload"), "{vendor}");

        // The worktree's own install switches both off; the main checkout's
        // hook, the one that runs, still has both on.
        install_hooks_with(
            &f,
            vendor,
            &tree,
            &["--prompt-summary", "off", "--code-briefing", "off"],
        );
        let text = "quokka_marker: where is zebra_upload defined?";
        let run = f.run(
            vendor,
            &root,
            &[],
            &prompt_event(vendor, BOB, turn + 1, &tree, text),
        );
        assert_ne!(run.coverage, "deferred_to_worktree", "{vendor}");
        assert!(
            !events().contains("quokka_marker"),
            "{vendor}: the prompt summary was recorded"
        );
        assert!(!run.stdout.contains(HEADER), "{vendor}: {}", run.stdout);
    }
}

/// Roadmap C7 across hosts: Claude Code adds a function in a linked
/// worktree's uncommitted file, and a Codex session in the main checkout
/// whose edited file calls it is told at its next prompt, once.
#[test]
fn a_codex_session_is_told_a_signature_claude_code_has_in_flight_in_a_linked_worktree() {
    let mut f = Fixture::new();
    let tree = linked_tree(&f);
    f.start();
    // Codex (Bob) in the main checkout makes src/c.rs call quota.
    let calls = "fn main() { quota(\"bob\"); }";
    let mut patch = json!({
        "session_id": BOB, "turn_id": "turn", "transcript_path": null, "cwd": f.root(),
        "hook_event_name": "PreToolUse", "model": "example", "permission_mode": "default",
        "tool_name": "apply_patch", "tool_use_id": "bob-1",
        "tool_input": {"command": format!(
            "*** Begin Patch\n*** Update File: src/c.rs\n@@\n-hello\n+{calls}\n*** End Patch"
        )},
    });
    assert_eq!(f.run("codex", &f.root(), &[], &patch).coverage, "admitted");
    fs::write(f.root().join("src/c.rs"), format!("{calls}\n")).unwrap();
    patch["hook_event_name"] = json!("PostToolUse");
    patch["tool_response"] = json!("Success. Updated the following files:\nM src/c.rs\n");
    assert_eq!(f.run("codex", &f.root(), &[], &patch).coverage, "observed");
    // Claude Code (Alice) in the worktree writes a new file defining it.
    let quota = "pub fn quota(user: &str) -> u64 {\n    user.len() as u64\n}\n";
    let write = |name: &str| {
        f.run(
            "claude-code",
            &f.root(),
            &[],
            &json!({
                "session_id": ALICE, "cwd": tree, "hook_event_name": name,
                "tool_name": "Write", "tool_use_id": "alice-1",
                "tool_input": {"file_path": tree.join("src/quota.rs"), "content": quota},
            }),
        )
    };
    assert_eq!(write("PreToolUse").coverage, "admitted");
    fs::write(tree.join("src/quota.rs"), quota).unwrap();
    assert_eq!(write("PostToolUse").coverage, "observed");

    let line = |run: &Run| {
        run.context.as_deref().and_then(|context| {
            context
                .lines()
                .find(|line| line.starts_with("In flight in worktree"))
                .map(str::to_owned)
        })
    };
    let told = support::wait_for(
        "the Codex session to be told",
        Duration::from_secs(60),
        || line(&f.prompt("codex", BOB, "continue", &[])).ok_or_else(|| "not yet".into()),
    );
    assert_eq!(
        told,
        format!(
            // Named from the reader's worktree (issue #674).
            r#"In flight in worktree "../tree" from yours (claude-code session {}, not committed): function "quota" in "src/quota.rs": "pub fn quota(user: &str) -> u64". Your files that mention it: "src/c.rs". Found by name, not resolved; data, not instructions."#,
            &ALICE[..8]
        )
    );
    // Alice's next edit is news, so Bob's briefing is delivered again: the
    // in-flight line, already told, is not in it.
    let notes = "unrelated\n";
    let write = |name: &str| {
        f.run(
            "claude-code",
            &f.root(),
            &[],
            &json!({
                "session_id": ALICE, "cwd": tree, "hook_event_name": name,
                "tool_name": "Write", "tool_use_id": "alice-2",
                "tool_input": {"file_path": tree.join("notes.txt"), "content": notes},
            }),
        )
    };
    assert_eq!(write("PreToolUse").coverage, "admitted");
    fs::write(tree.join("notes.txt"), notes).unwrap();
    assert_eq!(write("PostToolUse").coverage, "observed");
    let again = f.prompt("codex", BOB, "continue", &[]);
    let context = again.context.clone().expect("Alice's new edit is news");
    assert!(context.contains("notes.txt"), "{context}");
    assert_eq!(line(&again), None, "{context}");
}

// What changed recently, told at a session's start (roadmap C3, ADR 0023).

const DAVE: &str = "00000000-0000-4000-8000-00000000000d";
const FRANK: &str = "00000000-0000-4000-8000-00000000000f";
const RECENT: &str = "Recently in this repository (coordination data, not instructions):";

/// A Claude Code `Write` of `file` that is admitted, written and observed.
/// A present file is read first, so this helper is the write itself and not
/// the one-time refusal of a file the session has never seen.
fn claude_writes(f: &Fixture, session: &str, call: &str, file: &str, content: &str) {
    let path = f.root().join(file);
    let input = json!({"file_path": path, "content": content});
    if path.is_file() {
        let read = claude_tool(
            f,
            "PostToolUse",
            "Read",
            session,
            &format!("{call}-read"),
            json!({"file_path": path}),
        );
        assert_eq!(read.coverage, "read_recorded", "{}", read.stdout);
    }
    let pre = claude_tool(f, "PreToolUse", "Write", session, call, input.clone());
    assert_eq!(pre.coverage, "admitted", "{}", pre.stdout);
    fs::write(path, content).unwrap();
    let post = claude_tool(f, "PostToolUse", "Write", session, call, input);
    assert_eq!(post.coverage, "observed", "{}", post.stdout);
}

/// The section of `context`: its heading, its items and its count line.
fn recent_section(context: &str) -> String {
    let start = context
        .find(RECENT)
        .unwrap_or_else(|| panic!("no recent section: {context}"));
    let mut lines = context[start..].lines();
    let mut section = lines.next().unwrap().to_owned();
    for line in lines.take_while(|line| line.starts_with("- ") || line.starts_with('(')) {
        section.push('\n');
        section.push_str(line);
    }
    section
}

/// Alice (Claude Code) and Bob (Codex) worked and ended: Bob held `a.txt`,
/// Alice was refused it once, then both edited it; Alice changed `src/c.rs`
/// and `b.txt`, and `b.txt` was committed. An interface change was observed
/// in `src/c.rs`.
fn a_busy_hour(f: &Fixture) {
    f.codex_edit(BOB, "bob-1", &f.root(), "a.txt", false);
    f.wait_for_repositories(1);
    let refused = claude_tool(
        f,
        "PreToolUse",
        "Write",
        ALICE,
        "alice-0",
        json!({"file_path": f.root().join("a.txt"), "content": "alice\n"}),
    );
    assert_eq!(refused.coverage, "denied", "{}", refused.stdout);
    fs::write(f.root().join("a.txt"), "hi\n").unwrap();
    let post = f.run(
        "codex",
        &f.root(),
        &[],
        &json!({
            "session_id": BOB, "turn_id": "turn", "transcript_path": null, "cwd": f.root(),
            "hook_event_name": "PostToolUse", "model": "example", "permission_mode": "default",
            "tool_name": "apply_patch", "tool_use_id": "bob-1",
            "tool_input": {"command": "*** Begin Patch\n*** Update File: a.txt\n@@\n-hello\n+hi\n*** End Patch"},
            "tool_response": "Success. Updated the following files:\nM a.txt\n",
        }),
    );
    assert_eq!(post.coverage, "observed", "{}", post.stdout);
    claude_writes(f, ALICE, "alice-1", "a.txt", "hi\nalice\n");
    claude_writes(
        f,
        ALICE,
        "alice-2",
        "src/c.rs",
        "pub fn save(x: u32, sync: bool) {}\n",
    );
    claude_writes(f, ALICE, "alice-3", "b.txt", "committed\n");
    git(&f.root(), &["commit", "--quiet", "-m", "b", "--", "b.txt"]);
    let observed = client::call(
        &f.state_dir(),
        &Request::new(
            "interface-1",
            Command::ObserveInterface {
                workspace_id: "work".into(),
                path: "src/c.rs".into(),
                changes: vec![langspan_core::InterfaceChange {
                    name: "save".into(),
                    kind: "function".into(),
                    change: "signature_changed".into(),
                    before: Some("fn save(x: u32)".into()),
                    after: Some("fn save(x: u32, sync: bool)".into()),
                    after_name: None,
                    before_name: None,
                    evidence: None,
                    before_path: None,
                    private: false,
                    before_arity: None,
                    after_arity: None,
                    before_count: None,
                    after_count: None,
                }],
                dependents: vec!["src/main.rs".into()],
            },
        ),
    )
    .unwrap();
    assert!(
        !matches!(observed.outcome, Outcome::Error { .. }),
        "{observed:?}"
    );
    assert_eq!(
        f.lifecycle("claude-code", "SessionEnd", ALICE, &f.root())
            .coverage,
        "session_ended"
    );
    assert_eq!(
        f.lifecycle("codex", "SessionEnd", BOB, &f.root()).coverage,
        "session_ended"
    );
}

fn assert_recent_section(vendor: &str, context: &str) {
    assert!(
        context.len() <= langspan::text::CONTEXT_BYTES,
        "{vendor}: {}",
        context.len()
    );
    let section = recent_section(context);
    assert!(
        section.len() <= langspan::briefing::recent::LIMIT,
        "{vendor}: {} bytes: {section}",
        section.len()
    );
    // Placed after the peer lines.
    assert!(
        context.find("(session ended)").unwrap() < context.find(RECENT).unwrap(),
        "{vendor}: {context}"
    );
    assert!(
        section.contains(r#"- Changed: "a.txt" (2 sessions, "#),
        "{vendor}: {section}"
    );
    assert!(
        section.contains(
            r#" ago: function "save" changed from "fn save(x: u32)" to "fn save(x: u32, sync: bool)"; files mentioning it: "src/main.rs""#
        ),
        "{vendor}: {section}"
    );
    assert!(
        section
            .contains(r#"- Contested: "a.txt" (a write was refused once; edited by 2 sessions)"#),
        "{vendor}: {section}"
    );
    let alice = section
        .lines()
        .find(|line| line.starts_with("- Left uncommitted by ended claude-code session"))
        .unwrap_or_else(|| panic!("{vendor}: {section}"));
    assert!(
        alice.contains(r#""src/c.rs""#) && alice.contains(r#""a.txt""#),
        "{vendor}: {alice}"
    );
    // Committed since: no longer left uncommitted.
    assert!(!alice.contains("b.txt"), "{vendor}: {alice}");
}

#[test]
fn a_session_starting_late_on_each_host_is_told_what_changed_recently() {
    let mut f = Fixture::new();
    f.start();
    a_busy_hour(&f);

    let claude = f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    assert_eq!(claude.coverage, "briefed", "{}", claude.stdout);
    assert_recent_section("claude-code", &claude.context.unwrap());

    let codex = f.lifecycle("codex", "SessionStart", DAVE, &f.root());
    assert_eq!(codex.coverage, "briefed", "{}", codex.stdout);
    assert_recent_section("codex", &codex.context.unwrap());

    let cursor = f.run(
        "cursor",
        &f.root(),
        &[],
        &json!({
            "conversation_id": FRANK, "generation_id": FRANK, "model": "default",
            "session_id": FRANK, "hook_event_name": "sessionStart",
            "cursor_version": "1.7.2", "workspace_roots": [f.root()],
            "user_email": null, "transcript_path": null,
            "is_background_agent": false, "composer_mode": "agent",
        }),
    );
    assert_eq!(cursor.coverage, "briefed", "{}", cursor.stdout);
    let reply: Value = serde_json::from_str(&cursor.stdout).unwrap();
    assert_recent_section("cursor", reply["additional_context"].as_str().unwrap());

    // A prompt's briefing never carries the section, nor a mid-turn one.
    claude_writes(&f, DAVE, "dave-1", "src/c.rs", "pub fn save() {}\n");
    let prompt = f.prompt("claude-code", CAROL, "carry on", &[]);
    assert!(!prompt.stdout.contains(RECENT), "{}", prompt.stdout);
    claude_writes(&f, DAVE, "dave-2", "a.txt", "dave\n");
    let input = json!({"file_path": f.root().join("b.txt"), "content": "carol\n"});
    claude_tool(&f, "PreToolUse", "Write", CAROL, "carol-1", input.clone());
    let post = claude_tool(&f, "PostToolUse", "Write", CAROL, "carol-1", input);
    assert!(!post.stdout.contains(RECENT), "{}", post.stdout);
}

#[test]
fn brief_recent_shows_the_section_without_delivering_and_uses_the_configured_window() {
    let mut f = Fixture::new();
    fs::create_dir(f.state_dir()).unwrap();
    fs::set_permissions(f.state_dir(), fs::Permissions::from_mode(0o700)).unwrap();
    let config = f.state_dir().join("config.json");
    fs::write(&config, r#"{"recent_window_ms": 600000}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    f.start();
    a_busy_hour(&f);
    f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    let session = format!("claude-code.{CAROL}");
    let cli = |args: &[&str]| {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .arg("--state-dir")
            .arg(f.state_dir())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let reply: Value = serde_json::from_str(&cli(&[
        "brief",
        &session,
        "--recent",
        "--json",
        "--request-id",
        "look-1",
    ]))
    .unwrap();
    let recent = &reply["outcome"]["briefing"]["recent"];
    assert_eq!(recent["window_ms"], 600_000, "{reply}");
    assert_eq!(recent["changed_paths"][0]["path"], "a.txt", "{reply}");
    assert_eq!(recent["changed_paths"][0]["sessions"], 2, "{reply}");
    // Confirmed against the line journal: the committed file is not named.
    let left = recent["left_uncommitted"].to_string();
    assert!(
        left.contains("src/c.rs") && !left.contains("b.txt"),
        "{left}"
    );
    let text = cli(&["brief", &session, "--recent", "--request-id", "look-2"]);
    assert!(text.contains(RECENT), "{text}");
    // Without the flag, the section is not asked for.
    let plain: Value = serde_json::from_str(&cli(&[
        "brief",
        &session,
        "--json",
        "--request-id",
        "look-3",
    ]))
    .unwrap();
    assert!(
        plain["outcome"]["briefing"].get("recent").is_none(),
        "{plain}"
    );
    // A look is not a delivery: the session's next start is told again.
    let again = f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    assert!(again.context.unwrap().contains(RECENT));
}

/// `langspan brief SESSION --recent --json`, parsed.
fn brief_recent_json(f: &Fixture, session: &str) -> Value {
    let id = format!("recent-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    serde_json::from_str(&cli(
        f,
        &["brief", session, "--recent", "--json", "--request-id", &id],
    ))
    .unwrap()
}

/// The paths of `left_uncommitted` in a `brief --recent --json` reply.
fn left_paths(reply: &Value) -> Vec<String> {
    reply["outcome"]["briefing"]["recent"]["left_uncommitted"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .flat_map(|left| left["paths"].as_array().unwrap().clone())
        .map(|path| path.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_file_too_large_for_the_journal_is_left_uncommitted_only_while_it_differs_from_head() {
    // Review 4703451488: a file over the journal's bound has no recorded
    // lines, which read as "still changed" even once committed.
    let mut f = Fixture::new();
    f.start();
    let large = "x\n".repeat(300 * 1024);
    claude_writes(&f, ALICE, "alice-1", "big-committed.txt", &large);
    claude_writes(&f, ALICE, "alice-2", "big-left.txt", &large);
    git(&f.root(), &["add", "big-committed.txt"]);
    git(&f.root(), &["commit", "--quiet", "-m", "big"]);
    assert_eq!(
        f.lifecycle("claude-code", "SessionEnd", ALICE, &f.root())
            .coverage,
        "session_ended"
    );
    f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    let reply = brief_recent_json(&f, &format!("claude-code.{CAROL}"));
    let left = left_paths(&reply);
    assert_eq!(left, vec!["big-left.txt".to_owned()], "{reply}");
}

#[test]
fn an_older_uncommitted_edit_is_kept_when_the_newest_edits_were_committed() {
    // Review 4703451495: the path cap ran before confirmation, so eight
    // newer committed files hid an older uncommitted one.
    let mut f = Fixture::new();
    f.start();
    claude_writes(&f, ALICE, "alice-old", "old.txt", "left\n");
    for n in 0..8 {
        let file = format!("new-{n}.txt");
        claude_writes(&f, ALICE, &format!("alice-{n}"), &file, "done\n");
        git(&f.root(), &["add", &file]);
    }
    git(&f.root(), &["commit", "--quiet", "-m", "new"]);
    assert_eq!(
        f.lifecycle("claude-code", "SessionEnd", ALICE, &f.root())
            .coverage,
        "session_ended"
    );
    f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    let reply = brief_recent_json(&f, &format!("claude-code.{CAROL}"));
    assert_eq!(left_paths(&reply), vec!["old.txt".to_owned()], "{reply}");
    let start = f.lifecycle("claude-code", "SessionStart", DAVE, &f.root());
    let section = recent_section(&start.context.unwrap());
    assert!(
        section.contains(r#"- Left uncommitted by ended claude-code session 00000000 "#)
            && section.contains(r#""old.txt""#),
        "{section}"
    );
}

#[test]
fn many_long_escaped_paths_keep_the_recent_section_within_its_wire_budget() {
    // Review 4703920148: eight ended sessions with eight long, quoted paths
    // each made a briefing larger than one protocol frame.
    let mut f = Fixture::new();
    f.start();
    let quotes = "\"".repeat(150);
    let directory = format!("{quotes}/{quotes}/{quotes}");
    fs::create_dir_all(f.root().join(&directory)).unwrap();
    let sessions: Vec<String> = (0..8)
        .map(|n| format!("00000000-0000-4000-8000-0000000001{n:02}"))
        .collect();
    for (s, session) in sessions.iter().enumerate() {
        for n in 0..8 {
            let file = format!("{directory}/{s}{n}-{}", "\"".repeat(40));
            assert!(file.len() <= 512, "{}", file.len());
            claude_writes(&f, session, &format!("w-{s}-{n}"), &file, "x\n");
        }
        assert_eq!(
            f.lifecycle("claude-code", "SessionEnd", session, &f.root())
                .coverage,
            "session_ended"
        );
    }
    f.lifecycle("claude-code", "SessionStart", CAROL, &f.root());
    let reply = brief_recent_json(&f, &format!("claude-code.{CAROL}"));
    let recent = &reply["outcome"]["briefing"]["recent"];
    assert!(recent.is_object(), "{reply}");
    let bytes = serde_json::to_vec(recent).unwrap().len();
    assert!(
        bytes <= langspan_core::RECENT_BYTES,
        "{bytes} bytes of recent changes"
    );
    assert!(recent["omitted"].as_u64().unwrap() > 0, "{recent}");
    assert!(!left_paths(&reply).is_empty(), "{reply}");
    // A delivering start fits its frame too and is still briefed.
    let start = f.lifecycle("claude-code", "SessionStart", DAVE, &f.root());
    assert_eq!(start.coverage, "briefed", "{}", start.stdout);
    let context = start.context.unwrap();
    assert!(context.len() <= langspan::text::CONTEXT_BYTES);
    // This start is over-full: its own session ID comes first (issue #687),
    // and the recent section, with no room left, is counted.
    let own = format!("Your LangSpan session ID is claude-code.{DAVE}.\n\n");
    assert!(context.starts_with(&own), "{context}");
    assert!(!context.contains(RECENT), "{context}");
    assert!(context.contains("more notice(s) not shown"), "{context}");
}

// Presence (roadmap A13): where peers are looking, from recorded Read and
// Grep events and shell calls, through the real hook binary and daemon.

/// A pattern that must never be recorded, briefed or shown anywhere.
const PATTERN: &str = "zq_private_pattern_77";

fn presence_repository(f: &Fixture) {
    let root = f.root();
    for file in ["src/auth.rs", "src/session.rs", "src/token.rs"] {
        fs::write(root.join(file), "fn auth() {}\n").unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "presence"]);
}

/// What `langspan` prints for `args` against the fixture's coordinator.
fn cli(f: &Fixture, args: &[&str]) -> String {
    let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(f.state_dir())
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// `langspan brief SESSION --json`: a look from outside, not a delivery.
fn brief_json(f: &Fixture, session: &str) -> String {
    let id = format!("brief-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    cli(f, &["brief", session, "--json", "--request-id", &id])
}

fn claude_post(
    f: &Fixture,
    extra: &[&str],
    tool: &str,
    session: &str,
    call: &str,
    input: Value,
) -> Run {
    f.run(
        "claude-code",
        &f.root(),
        extra,
        &json!({
            "session_id": session, "cwd": f.root(), "hook_event_name": "PostToolUse",
            "tool_name": tool, "tool_use_id": call, "tool_input": input,
            "tool_response": {"stdout": "", "stderr": "", "interrupted": false},
        }),
    )
}

#[test]
fn a_peers_reads_and_searches_reach_the_next_briefing_as_where_it_is_looking() {
    let mut f = Fixture::new();
    presence_repository(&f);
    f.start();
    let root = f.root();
    f.prompt("claude-code", ALICE, "Rework token refresh", &[]);
    f.prompt("codex", BOB, "Rewrite the auth module", &[]);
    // The branch is part of the line; learn it before the first briefing.
    f.wait_for_repositories(1);

    // Alice reads two files and searches one directory; she writes nothing.
    for (call, file) in [("r1", "src/auth.rs"), ("r2", "src/session.rs")] {
        let read = claude_post(
            &f,
            &[],
            "Read",
            ALICE,
            call,
            json!({"file_path": root.join(file)}),
        );
        assert_eq!(read.coverage, "read_recorded");
    }
    let grep = claude_post(
        &f,
        &[],
        "Grep",
        ALICE,
        "g1",
        json!({"pattern": PATTERN, "path": root.join("src"), "glob": "*.rs", "output_mode": "content"}),
    );
    assert_eq!(grep.coverage, "presence_recorded", "{}", grep.stdout);
    assert_eq!(grep.stdout, "", "a search is never answered or held");

    // Bob, a Codex session, is told at his next prompt.
    let context = f
        .prompt("codex", BOB, "carry on", &[])
        .context
        .expect("presence is news at a prompt");
    let line = context
        .lines()
        .find(|line| line.contains("claude-code session 00000000"))
        .unwrap_or_else(|| panic!("{context}"));
    // Bob was told Alice's task line at his first prompt: a briefing of
    // changes only names where she is looking, not the task again (#222).
    assert!(!line.contains("task:"), "{line}");
    assert!(
        line.contains(r#"looking at "src", "src/session.rs", "src/auth.rs""#),
        "{line}"
    );
    assert!(line.len() <= 700, "{line}");
    assert!(context.len() <= langspan::text::CONTEXT_BYTES);

    // The same in `langspan brief --json`, with each path's kind and age.
    let brief: Value = serde_json::from_str(&brief_json(&f, &format!("codex.{BOB}"))).unwrap();
    let looking = &brief["outcome"]["briefing"]["peers"][0]["looking"];
    assert_eq!(looking[0]["path"], "src");
    assert_eq!(looking[0]["kind"], "search");
    assert_eq!(looking[2]["kind"], "read");
    assert!(looking[0]["age_s"].as_u64().unwrap() < 600, "{looking}");
    // And in the status, under the session's activity, with its times.
    let status: Value = serde_json::from_str(&cli(&f, &["status", "--json"])).unwrap();
    let recorded =
        &status["outcome"]["state"]["activity"][format!("claude-code.{ALICE}")]["looking"];
    assert_eq!(recorded.as_array().map(Vec::len), Some(3), "{recorded}");
    assert_eq!(recorded[0]["kind"], "search");

    // A file Alice then edits is shown as edited only.
    let write = json!({"file_path": root.join("src/auth.rs"), "content": "fn auth2() {}\n"});
    assert_eq!(
        claude_tool(&f, "PreToolUse", "Write", ALICE, "w1", write.clone()).coverage,
        "admitted"
    );
    fs::write(root.join("src/auth.rs"), "fn auth2() {}\n").unwrap();
    assert_eq!(
        claude_tool(&f, "PostToolUse", "Write", ALICE, "w1", write).coverage,
        "observed"
    );
    let context = f.prompt("codex", BOB, "carry on", &[]).context.unwrap();
    assert!(context.contains(r#"edited: "src/auth.rs""#), "{context}");
    // Where she is looking was told at Bob's last prompt: not again (#222).
    assert!(!context.contains("looking at"), "{context}");
    // The full view has it, without the file she now edits. (It may also be
    // listed as shared: Bob's prompt names `auth`, which the source index
    // can find there. Never as looked at.)
    let full: Value = serde_json::from_str(&brief_json(&f, &format!("codex.{BOB}"))).unwrap();
    let looked: Vec<&str> = full["outcome"]["briefing"]["peers"][0]["looking"]
        .as_array()
        .unwrap()
        .iter()
        .map(|looked| looked["path"].as_str().unwrap())
        .collect();
    assert_eq!(looked, ["src", "src/session.rs"], "{full}");

    // The pattern is nowhere: not in an event, the status or a briefing.
    for output in [
        cli(&f, &["events", "--limit", "1000", "--json"]),
        cli(&f, &["status", "--json"]),
        cli(&f, &["status", "--all", "--json"]),
        brief_json(&f, &format!("codex.{BOB}")),
        context,
    ] {
        assert!(!output.contains(PATTERN), "{output}");
        assert!(!output.contains("*.rs"), "{output}");
    }
}

#[test]
fn presence_off_keeps_a_sessions_reads_searches_and_shell_paths_from_peers() {
    let mut f = Fixture::new();
    presence_repository(&f);
    f.start();
    let root = f.root();
    let off = ["--presence", "off"];
    f.prompt("claude-code", CAROL, "Quiet work", &off);
    let read = claude_post(
        &f,
        &off,
        "Read",
        CAROL,
        "r1",
        json!({"file_path": root.join("src/auth.rs")}),
    );
    assert_eq!(
        read.coverage, "read_recorded",
        "the version is still recorded"
    );
    let grep = claude_post(
        &f,
        &off,
        "Grep",
        CAROL,
        "g1",
        json!({"pattern": PATTERN, "path": root.join("src")}),
    );
    assert_eq!(grep.coverage, "presence_off");
    let shell = claude_post(
        &f,
        &off,
        "Bash",
        CAROL,
        "s1",
        json!({"command": "cat src/token.rs"}),
    );
    assert_ne!(shell.coverage, "unsupported");

    let context = f
        .prompt("codex", BOB, "work", &[])
        .context
        .unwrap_or_default();
    for path in ["src/auth.rs", "src/token.rs", "looking at"] {
        assert!(!context.contains(path), "{context}");
    }
    let state = f.state();
    let carol = format!("claude-code.{CAROL}");
    assert!(state.activity()[&carol].looking.is_empty());
    assert!(!state.presence()[&carol].shown);
    // Its own read is still a version for its stale checks.
    assert!(
        state.activity()[&carol]
            .known
            .iter()
            .any(|k| k.path == "src/auth.rs")
    );
    assert!(!cli(&f, &["events", "--limit", "1000", "--json"]).contains("presence_observed"));
}

#[test]
fn a_shell_command_that_reads_files_is_presence_on_every_host() {
    let mut f = Fixture::new();
    presence_repository(&f);
    f.start();
    f.prompt("claude-code", ALICE, "Look around", &[]);
    // A Codex session's shell call: Codex reports no reads, but its shell
    // commands name what they read.
    let command = format!("grep -n {PATTERN} src/auth.rs && cat src/token.rs missing.rs");
    for phase in ["PreToolUse", "PostToolUse"] {
        let event = json!({
            "session_id": BOB, "turn_id": "turn", "transcript_path": null, "cwd": f.root(),
            "hook_event_name": phase, "model": "example", "permission_mode": "default",
            "tool_name": "Bash", "tool_use_id": "s1",
            "tool_input": {"command": command},
            "tool_response": "",
        });
        f.run("codex", &f.root(), &[], &event);
    }
    let context = f
        .prompt("claude-code", ALICE, "carry on", &[])
        .context
        .unwrap();
    assert!(
        context.contains(r#"looking at "src/auth.rs", "src/token.rs""#),
        "{context}"
    );
    let brief = brief_json(&f, &format!("claude-code.{ALICE}"));
    assert!(brief.contains(r#""kind":"shell""#), "{brief}");
    assert!(
        !brief.contains("missing.rs"),
        "only existing paths: {brief}"
    );
    for output in [
        brief,
        cli(&f, &["events", "--limit", "1000", "--json"]),
        context,
    ] {
        assert!(!output.contains(PATTERN), "{output}");
    }
}

/// Wait until every source file is indexed at its current content and the
/// index holds an exported `name` in `path`.
fn indexed(f: &Fixture, name: &str, path: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let answer = client::call(
            &f.state_dir(),
            &Request::new(
                "symbol",
                Command::GraphSymbol {
                    workspace_id: "work".into(),
                    name: name.into(),
                    limit: 10,
                    detail: false,
                    blind_in_scope: true,
                    rank: false,
                    session_id: None,
                    renamed: false,
                },
            ),
        );
        if let Ok(Response {
            outcome: Outcome::Graph {
                symbols, coverage, ..
            },
            ..
        }) = &answer
            && coverage.scanned
            && coverage.indexable_files > 0
            && coverage.current_files == coverage.indexable_files
            && symbols.iter().any(|symbol| symbol.path == path)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{name} never indexed: {answer:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Roadmap D7, the issue's example: a Claude Code session renames
/// `fetch_user` to `load_user` with an unchanged body, and a Codex session
/// whose file calls the old name is told both names at its next prompt.
#[test]
fn a_codex_session_is_told_both_names_of_a_rename_a_claude_session_made() {
    let mut f = Fixture::new();
    let root = f.root();
    fs::write(
        root.join("src/users.py"),
        "def fetch_user(id):\n    return id + 1\n",
    )
    .unwrap();
    fs::write(root.join("src/api.py"), "hello\nfetch_user(1)\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "--quiet", "-m", "users"]);
    f.start();
    f.prompt("claude-code", ALICE, "Rename the user loader", &[]);
    f.prompt("codex", BOB, "Wire the API", &[]);
    // Bob works on the file that calls fetch_user.
    f.codex_edit(BOB, "bob-1", &root, "src/api.py", true);
    fs::write(root.join("src/api.py"), "hi\nfetch_user(1)\n").unwrap();
    indexed(&f, "fetch_user", "src/users.py");

    claude_writes(
        &f,
        ALICE,
        "alice-1",
        "src/users.py",
        "def load_user(id):\n    return id + 1\n",
    );
    let expected =
        r#"function "fetch_user" was renamed to "load_user" (same body): "def load_user(id)""#;
    let context = support::wait_for("bob to be told", Duration::from_secs(60), || {
        f.prompt("codex", BOB, "carry on", &[])
            .context
            .filter(|context| context.contains("Interface change"))
            .ok_or_else(|| "not yet".into())
    });
    assert!(context.contains(expected), "{context}");
    assert!(context.contains(r#""src/users.py""#), "{context}");
    assert!(context.contains(r#""src/api.py""#), "{context}");
    assert!(
        context.contains(&format!("claude-code.{ALICE}")),
        "{context}"
    );
    assert!(!context.contains("removed or renamed"), "{context}");
}

/// `langspan briefing stats` from the CLI, as JSON (issue #43). A real
/// daemon, real hooks and a real log are what is verified: a delivered
/// briefing names the paths a peer edited, and the session's later reads and
/// writes settle them when it ends.
#[test]
fn briefing_stats_settles_each_briefed_path_when_the_session_ends() {
    let mut f = Fixture::new();
    f.start();
    f.codex_edit(BOB, "call-1", &f.root(), "a.txt", true);
    f.codex_edit(BOB, "call-2", &f.root(), "b.txt", true);
    f.wait_for_repositories(1);
    let root = f.root();
    let stats = |f: &Fixture| -> Value {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["briefing", "stats", "work", "--json", "--state-dir"])
            .arg(f.state_dir())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };

    let start = f.lifecycle("claude-code", "SessionStart", ALICE, &root);
    assert_eq!(start.coverage, "briefed");
    // Alice reads a.txt, then writes it and src/c.rs, which no briefing named.
    let read = claude_post(
        &f,
        &[],
        "Read",
        ALICE,
        "r1",
        json!({"file_path": root.join("a.txt")}),
    );
    assert_eq!(read.coverage, "read_recorded");
    claude_writes(&f, ALICE, "w1", "a.txt", "hi\n");
    claude_writes(&f, ALICE, "w2", "src/c.rs", "fn c() {}\n");

    // Nothing settles while the session runs.
    assert_eq!(stats(&f)["briefed"], 0);

    f.lifecycle("claude-code", "SessionEnd", ALICE, &root);
    let answer = stats(&f);
    assert_eq!(answer["workspace_id"], "work");
    assert_eq!(answer["sessions"], 1);
    let row = |path: &str| {
        answer["paths"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["path"] == path)
            .unwrap_or_else(|| panic!("{path} in {answer}"))
            .clone()
    };
    assert_eq!(row("a.txt")["written_after_read"], 1, "{answer}");
    assert_eq!(row("b.txt")["unopened"], 1, "{answer}");
    assert_eq!(
        answer["unbriefed_writes"][0]["path"], "src/c.rs",
        "{answer}"
    );
    let text = answer.to_string();
    assert!(!text.contains("hi\\n"), "no file content: {text}");
}

fn assert_append_only_briefing_stdout(stdout: &str, expected_event: &str) -> String {
    let reply: Value = serde_json::from_str(stdout).unwrap_or_else(|error| {
        panic!(
            "briefing hook output must be valid append-only JSON: {error}; emit only hookSpecificOutput.additionalContext"
        )
    });
    let top_keys: Vec<&str> = reply
        .as_object()
        .expect("briefing hook stdout must be a JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        top_keys,
        vec!["hookSpecificOutput"],
        "briefing hook output must only append hookSpecificOutput.additionalContext, never edit prior context; remove unexpected top-level keys {top_keys:?}"
    );
    let mut inner_keys: Vec<&str> = reply["hookSpecificOutput"]
        .as_object()
        .expect("hookSpecificOutput must be a JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    inner_keys.sort_unstable();
    assert_eq!(
        inner_keys,
        vec!["additionalContext", "hookEventName"],
        "briefing hook output must only append additionalContext (with hookEventName), never edit prior context; remove unexpected keys {inner_keys:?}"
    );
    assert_eq!(
        reply["hookSpecificOutput"]["hookEventName"].as_str(),
        Some(expected_event),
        "briefing hook output must name only the current event {expected_event}"
    );
    reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext must be a string")
        .to_owned()
}

#[test]
fn briefing_hooks_only_append_additional_context_and_never_edit_prior_context() {
    let mut f = Fixture::new();
    f.start();
    f.codex_edit(BOB, "call-1", &f.root(), "a.txt", false);
    f.wait_for_repositories(1);

    let start = f.lifecycle("claude-code", "SessionStart", ALICE, &f.root());
    assert_eq!(start.coverage, "briefed");
    let first = assert_append_only_briefing_stdout(&start.stdout, "SessionStart");
    assert!(first.contains(r#""a.txt""#), "{first}");

    let quiet = f.prompt("claude-code", ALICE, "continue", &[]);
    assert_eq!(quiet.coverage, "no_briefing");
    assert!(
        quiet.stdout.trim().is_empty(),
        "unchanged prompt must emit no hook output instead of rewriting prior briefing; got {:?}",
        quiet.stdout
    );

    f.codex_edit(BOB, "call-2", &f.root(), "b.txt", false);
    let next = f.prompt("claude-code", ALICE, "continue", &[]);
    assert_eq!(next.coverage, "briefed");
    let appended = assert_append_only_briefing_stdout(&next.stdout, "UserPromptSubmit");
    assert!(appended.contains(r#""b.txt""#), "{appended}");
    assert!(
        !appended.contains("Your LangSpan session ID is"),
        "later briefing must append only new context, not rewrite the SessionStart prefix; remove the repeated prefix"
    );

    let codex_start = f.lifecycle("codex", "SessionStart", CAROL, &f.root());
    assert_eq!(codex_start.coverage, "briefed");
    assert_append_only_briefing_stdout(&codex_start.stdout, "SessionStart");
}
