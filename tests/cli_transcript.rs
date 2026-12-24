//! A fixed script of `langspan` commands against a real coordinator on a
//! temporary repository, each run for its human output and with `--json`
//! (issues #324 and #325). Every case checks what the output must do, not
//! its wording: the JSON answer is the outcome the case is titled for, the
//! exit code follows from that outcome and is the same both ways, the human
//! output says something, and nothing is logged. The bytes of each outcome
//! on the wire are pinned once, in `tests/outcome_vectors.rs`.

#[cfg(unix)]
mod support;

#[cfg(unix)]
use langspan_core::Outcome;
#[cfg(unix)]
use serde_json::{Value, json};
#[cfg(unix)]
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// A coordinator, its state directory and a repository, all under one
/// short directory of the test's own (a Unix socket path must fit).
/// Unix only: the transcript tests wait for the Git observer's source-graph
/// scan (`wait_for_scan`), which runs on Unix only.
#[cfg(unix)]
struct Transcript {
    swarm: Option<String>,
    base: PathBuf,
    daemon: support::Owned,
}

#[cfg(unix)]
impl Transcript {
    fn new(_name: &str) -> Self {
        let base = support::scratch_dir("lst");
        std::fs::create_dir_all(base.join("work/src")).unwrap();
        std::fs::create_dir_all(base.join("home")).unwrap();
        support::private_dir(&base.join("state"));
        std::fs::write(base.join("work/src/lib.rs"), LIB).unwrap();
        let config = base.join("state/config.json");
        std::fs::write(&config, "{\"remote_pass_ms\":600000}\n").unwrap();
        std::fs::set_permissions(&config, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .unwrap();
        let mut daemon = Command::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut daemon, &base.join("home"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("TZ", "UTC")
            .arg("daemon")
            .arg("--state-dir")
            .arg(support::socket_fits(base.join("state")))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let daemon = support::Owned::spawn(&mut daemon);
        let mut transcript = Self {
            daemon,
            base,
            swarm: None,
        };
        support::git_fixed_date(&transcript.work(), &["init", "-q", "-b", "main"]);
        support::git_fixed_date(&transcript.work(), &["add", "."]);
        support::git_fixed_date(&transcript.work(), &["commit", "-q", "-m", "start"]);
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        loop {
            let (code, _, stderr) = transcript.run(&["status"]);
            if code == Some(0) {
                break;
            }
            if let Ok(Some(exit)) = transcript.daemon.child().try_wait() {
                panic!("the coordinator exited before it answered ({exit}): {stderr}");
            }
            assert!(
                Instant::now() < deadline,
                "the coordinator did not start: {stderr}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        transcript
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    /// Runs the binary with `args`; its exit code, stdout and stderr.
    fn run(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        if let Some(id) = &self.swarm {
            command.env("LANGSPAN_SWARM", id);
        }
        let output = support::in_home(&mut command, &self.base.join("home"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("TZ", "UTC")
            .env("LANGSPAN_STATE_DIR", self.base.join("state"))
            .current_dir(&self.base)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// One case: `args` for the human output, then with `--json`. Returns
    /// the JSON answer's outcome.
    fn case(&mut self, title: &str, args: &[&str]) -> Value {
        self.case_twice(title, args, args)
    }

    /// A case whose `--json` run takes other arguments, for a command that
    /// cannot run twice the same way (`graph export` makes a new file).
    fn case_twice(&mut self, title: &str, args: &[&str], json_args: &[&str]) -> Value {
        let (code, stdout, stderr) = self.run(args);
        let json_args: Vec<&str> = json_args.iter().copied().chain(["--json"]).collect();
        let (json_code, json_stdout, json_stderr) = self.run(&json_args);
        let response: Value = serde_json::from_str(&json_stdout).unwrap_or_else(|error| {
            panic!(
                "`langspan {args:?} --json` printed no JSON ({error}): {json_stdout}{json_stderr}"
            )
        });
        if let Some(outcome) = response.get("outcome") {
            let outcome: Outcome = serde_json::from_value(outcome.clone())
                .unwrap_or_else(|error| panic!("{title}: not an outcome ({error}): {outcome}"));
            if CASES.contains(&title) {
                assert_eq!(
                    case_of(&outcome),
                    title,
                    "the case {title:?} gave {outcome:?}"
                );
            }
            let want = exit_code_of(&response);
            assert_eq!(json_code, Some(want), "{title}: {response}");
        }
        assert_eq!(code, json_code, "{title}: exit with and without --json");
        assert!(!stdout.trim().is_empty(), "{title}: no human output");
        assert!(
            stderr.is_empty() && json_stderr.is_empty(),
            "{title} logged: {stderr}{json_stderr}"
        );
        response["outcome"].clone()
    }

    /// Waits until the coordinator has scanned `workspace` once and indexed
    /// its source, so that the scan's events come at the same place in the
    /// log on every run and answers that use the index are complete.
    fn wait_for_scan(&self, workspace: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, stdout, _) = self.run(&["changes", workspace, "--json"]);
            let answer: Value = serde_json::from_str(&stdout).unwrap_or(Value::Null);
            let (_, symbols, _) = self.run(&["graph", "symbol", workspace, "parse", "--json"]);
            let symbols: Value = serde_json::from_str(&symbols).unwrap_or(Value::Null);
            if !answer["outcome"]["scan"].is_null()
                && symbols["outcome"]["symbols"]
                    .as_array()
                    .is_some_and(|found| !found.is_empty())
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "no scan of {workspace}: {stdout}"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A case for a command only hooks and MCP send: `langspan request`
    /// with the whole envelope.
    fn request(&mut self, title: &str, request_id: &str, command: Value) -> Value {
        let body = serde_json::json!({
            "version": langspan::protocol::PROTOCOL_VERSION,
            "request_id": request_id,
            "command": command,
        })
        .to_string();
        self.case(title, &["request", &body])
    }
}

#[cfg(unix)]
impl Drop for Transcript {
    fn drop(&mut self) {
        self.daemon.stop();
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// `case_of`, an exhaustive match from each `Outcome` variant to the title
/// of the transcript case that shows it, and `CASES`, every such title. A
/// new variant fails to compile until it is given a case here;
/// `every_outcome_has_a_transcript_case` then fails until a transcript has
/// a case of that title, and the case itself fails unless it produces the
/// variant.
macro_rules! cases {
    ($($variant:ident => $title:literal,)*) => {
        #[cfg(unix)]
        fn case_of(outcome: &Outcome) -> &'static str {
            match outcome {
                $(Outcome::$variant { .. } => $title,)*
            }
        }
        const CASES: &[&str] = &[$($title,)*];
    };
}

cases! {
    Workspace => "workspace add",
    Workspaces => "workspace list",
    WorkspaceMoved => "workspace move",
    WorkspaceRemoval => "workspace remove",
    Session => "session start",
    SessionLiveness => "session attach-pid",
    SessionSeen => "session seen",
    ContextRecorded => "record context",
    ToldForgotten => "forget told",
    ToldConfirmed => "confirm told",
    MessageOutputConfirmed => "confirm hook output",
    Intent => "intent set",
    IntentEnded => "intent end",
    Reserved => "reserve",
    Admitted => "admit",
    Conflict => "admit, conflict",
    SemanticConflict => "admit, semantic conflict",
    Completed => "complete",
    Observed => "observe",
    DiskObserved => "observe disk",
    BranchObserved => "observe branch",
    GitTroubleRecorded => "record git trouble",
    Status => "status",
    StatusRecords => "status --all",
    Events => "events",
    Changes => "changes",
    WorkspaceGit => "observe workspace git",
    SessionPrompted => "session prompt",
    PromptTargets => "set prompt targets",
    PresenceObserved => "observe presence",
    Presence => "set presence",
    SessionEnded => "session end",
    Adopted => "adopt",
    SessionStopped => "session stop",
    ToolBatchObserved => "observe tool batch",
    AutoCheck => "auto check enable",
    AutoCheckDisabled => "auto check disable",
    Swarm => "swarm",
    TaskLedger => "task ledger",
    Wake => "wake",
    Briefing => "brief",
    StaleBase => "admit tool, stale base",
    UnreadLines => "admit tool, unread lines",
    InterfaceHeld => "admit tool, interface held",
    LeadWrite => "admit tool, lead write",
    SourceObserved => "observe source",
    KeysReported => "report keys",
    RemoteLink => "remote enable",
    RemoteDisabled => "remote disable",
    RemoteOutbox => "remote outbox",
    RemoteSent => "remote sent",
    Compaction => "compact",
    RemoteObserved => "observe remote",
    CheckRecorded => "record check",
    Checks => "check status",
    FlakyTests => "flaky tests",
    FlakyTestForgotten => "forget flaky test",
    Examples => "examples",
    ExampleRetired => "retire example",
    ExampleShown => "show example",
    Readiness => "landing readiness",
    Landed => "record landing",
    Turn => "take turn",
    TurnBusy => "take turn, busy",
    TurnWaiting => "take turn, waiting",
    TurnUnavailable => "take turn, unavailable",
    TurnQueue => "turn queue",
    TurnQueueLeft => "leave turn queue",
    TurnReleased => "release turn",
    InterfaceObserved => "observe interface",
    InterfaceDependentsObserved => "observe interface dependents",
    Remembered => "remember",
    NoteAnchorsObserved => "observe note anchors",
    Forgotten => "forget",
    Decided => "decide",
    Decisions => "decisions",
    MessageSent => "message",
    MessageAcknowledged => "ack",
    MessageShown => "messages show",
    MessageStatus => "messages status",
    MessageRetracted => "messages retract",
    ScanObserved => "observe scan",
    HostsObserved => "observe hosts",
    CheckoutObserved => "observe checkout",
    CheckoutRunObserved => "observe checkout run",
    UncoordinatedObserved => "observe uncoordinated",
    Recap => "recap",
    Trails => "trail",
    Recall => "recall",
    History => "graph history",
    Today => "today",
    GitTrouble => "git trouble request",
    StateSummary => "state summary request",
    Collisions => "collisions request",
    CollisionResolved => "collision resolve",
    Report => "report",
    Count => "count request",
    Usage => "usage",
    StatusLine => "status line",
    RefusalRecorded => "record refusal",
    Policy => "policy",
    Holders => "holders",
    WaitRecorded => "record wait",
    UsageRecorded => "record usage",
    Dashboard => "dashboard",
    Version => "version",
    Graph => "graph symbol",
    GraphContext => "graph context",
    GraphInflight => "graph inflight",
    GraphPath => "graph path",
    GraphMap => "graph map",
    PlanWork => "plan",
    GraphExported => "graph export",
    GraphImported => "graph import",
    CallBreaks => "check calls",
    WriteCheck => "check-write",
    GraphBlindSpots => "graph blind-spots",
    InterfaceAcknowledged => "acknowledge interface",
    ReadOutline => "outline read",
    BetweenSteps => "between steps",
    Error => "complete, an unknown admission",
}

/// Every outcome's case is in a golden transcript.
#[test]
fn every_outcome_has_a_transcript_case() {
    let source = include_str!("cli_transcript.rs");
    let titles: Vec<&str> = ["t.case(", "t.request(", "t.case_twice("]
        .iter()
        .flat_map(|call| source.split(call).skip(1))
        .filter_map(|rest| rest.split('"').nth(1))
        .collect();
    for title in CASES {
        assert!(
            titles.contains(title),
            "no transcript case {title:?}: add one that produces its outcome"
        );
    }
}

/// The exit code `langspan` gives an answer: 1 for an error, 2 for a
/// conflict, 3 for an admission whose lease is no longer valid, 4 for a
/// stale base or unread lines, else 0.
#[cfg(unix)]
fn exit_code_of(response: &Value) -> i32 {
    match response["outcome"]["type"].as_str() {
        Some("error") => 1,
        Some("conflict" | "semantic_conflict") => 2,
        Some("stale_base" | "unread_lines" | "interface_held" | "lead_write") => 4,
        Some("admitted") if response["lease_valid"] != Value::Bool(true) => 3,
        _ => 0,
    }
}

/// The SHA-256 of `file` in hex, from the system's tool (`sha256sum` on
/// Linux, `shasum` on macOS).
#[cfg(unix)]
fn sha256_hex(file: &std::path::Path) -> String {
    let output = Command::new("sha256sum")
        .arg(file)
        .output()
        .or_else(|_| {
            Command::new("shasum")
                .args(["-a", "256"])
                .arg(file)
                .output()
        })
        .expect("run sha256sum or shasum");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()[..64].to_owned()
}

/// The repository's one source file.
#[cfg(unix)]
const LIB: &str = "pub fn parse(input: &str) -> usize {\n    input.len()\n}\n";

#[cfg(unix)]
fn string<'a>(value: &'a Value, path: &[&str]) -> &'a str {
    let mut value = value;
    for key in path {
        value = &value[key];
    }
    value
        .as_str()
        .unwrap_or_else(|| panic!("no string at {path:?} in {value}"))
}

/// Workspaces and sessions, admission, observation, messages and notes,
/// and the projections (issue #324).
// Unix only: it waits for the Git observer's source-graph scan, which runs on Unix only.
#[cfg(unix)]
#[test]
fn transcript_of_the_coordination_commands() {
    let mut t = Transcript::new("one");
    let work = t.work().display().to_string();
    t.case(
        "workspace add",
        &["workspace", "add", "w", &work, "--request-id", "r-ws"],
    );
    t.wait_for_scan("w");
    t.case("workspace list", &["workspace", "list"]);
    t.case(
        "session start",
        &["session", "start", "s1", "w", "--request-id", "r-s1"],
    );
    t.case(
        "session start, second",
        &["session", "start", "s2", "w", "--request-id", "r-s2"],
    );
    t.case(
        "intent set",
        &[
            "intent",
            "set",
            "s1",
            "src/lib.rs",
            "--summary",
            "parser work",
            "--request-id",
            "r-i1",
        ],
    );
    t.case(
        "intent set, overlapping another session's intent",
        &[
            "intent",
            "set",
            "s2",
            "src/lib.rs",
            "--summary",
            "parser tests",
            "--request-id",
            "r-i3",
        ],
    );
    t.case(
        "intent set, changing a contract",
        &[
            "intent",
            "set",
            "s1",
            "src/lib.rs",
            "--changes",
            "event-types",
            "--request-id",
            "r-i4",
        ],
    );
    t.case(
        "intent set, reading a contract another session changes",
        &[
            "intent",
            "set",
            "s2",
            "src/lib.rs",
            "--reads",
            "event-types",
            "--request-id",
            "r-i5",
        ],
    );
    t.case(
        "intent end",
        &["intent", "end", "s1", "--request-id", "r-i2"],
    );
    let admitted = t.case(
        "admit",
        &[
            "admit",
            "s1",
            "src/lib.rs",
            "--ttl-ms",
            "60000",
            "--request-id",
            "r-a1",
        ],
    );
    t.case(
        "admit, conflict",
        &["admit", "s2", "src/lib.rs", "--request-id", "r-a2"],
    );
    t.case("check-write", &["check-write", "s2", "src/lib.rs"]);
    let lease = string(&admitted, &["lease", "lease_id"]).to_owned();
    t.case(
        "complete",
        &["complete", "s1", &lease, "--request-id", "r-c1"],
    );
    t.case(
        "complete, an unknown admission",
        &["complete", "s1", "nothing", "--request-id", "r-c2"],
    );
    let pid = t.daemon.id().to_string();
    t.case(
        "session attach-pid",
        &["session", "attach-pid", "s1", &pid, "--request-id", "r-l1"],
    );
    t.request(
        "session seen",
        "r-h1",
        json!({"op": "session_seen", "session_id": "s1"}),
    );
    t.request(
        "record context",
        "r-h2",
        json!({"op": "record_context", "session_id": "s1", "bytes": 120, "turn": true}),
    );
    t.request(
        "forget told",
        "r-h3",
        json!({"op": "forget_told", "session_id": "s1", "keys": [1]}),
    );
    t.request(
        "confirm told",
        "r-h3c",
        json!({"op": "confirm_told", "session_id": "s1", "keys": [1]}),
    );
    t.request(
        "session prompt",
        "r-h4",
        json!({"op": "session_prompt", "session_id": "s2", "summary": "fix the parser"}),
    );
    t.request(
        "set prompt targets",
        "r-h5",
        json!({"op": "set_prompt_targets", "session_id": "s2", "paths": ["src/lib.rs"]}),
    );
    t.request(
        "observe presence",
        "r-h6",
        json!({"op": "observe_presence", "session_id": "s2", "kind": "search", "paths": ["src"]}),
    );
    t.request(
        "set presence",
        "r-h7",
        json!({"op": "set_presence", "session_id": "s2", "shown": true, "window_ms": 600000}),
    );
    t.request(
        "holders",
        "read",
        json!({"op": "holders", "session_id": "s2", "paths": ["src/lib.rs"]}),
    );
    t.request(
        "record refusal",
        "r-h8",
        json!({"op": "record_refusal", "session_id": "s2", "kind": "commit_held", "paths": ["src/lib.rs"], "peer_session_id": "s1"}),
    );
    t.case("policy", &["policy", "w"]);
    t.case(
        "policy set, before the owner allows owner grants",
        &[
            "policy",
            "set",
            "w",
            "conflict",
            "wait",
            "--request-id",
            "r-p0",
        ],
    );
    support::owner_grants(&t.base.join("state"), true);
    t.case(
        "policy set",
        &[
            "policy",
            "set",
            "w",
            "conflict",
            "wait",
            "--wait-ms",
            "100",
            "--request-id",
            "r-p1",
        ],
    );
    t.case("changes", &["changes", "w", "--limit", "3"]);
    t.case("events", &["events", "--limit", "3"]);
    t.request(
        "observe",
        "r-o1",
        json!({"op": "observe", "session_id": "s1", "operation_id": "op-1", "source": "cli",
            "tool": "Edit", "paths": ["src/lib.rs"], "result": "succeeded", "lease_id": null}),
    );
    t.request(
        "observe tool batch",
        "r-h9",
        json!({"op": "observe_tool_batch", "session_id": "s1", "operation_ids": ["op-1"], "calls": 1}),
    );
    t.request(
        "session stop",
        "r-h10",
        json!({"op": "session_stop", "session_id": "s1"}),
    );
    t.request(
        "observe disk",
        "r-o2",
        json!({"op": "observe_disk", "workspace_id": "w", "path": "src/new.rs", "before": null,
            "after": {"type": "present", "digest": "a".repeat(64)}, "related_operation_ids": []}),
    );
    t.request(
        "observe branch",
        "r-o3",
        json!({"op": "observe_branch", "workspace_id": "w", "branch_ref": "refs/heads/topic",
            "head_oid": null, "tree_oid": null}),
    );
    t.request(
        "observe workspace git",
        "r-o4",
        json!({"op": "observe_workspace_git", "workspace_id": "w", "repository_id": "repository-one",
            "branch_ref": "refs/heads/main"}),
    );
    t.case(
        "reserve",
        &["reserve", "s1", "adr", "39", "--request-id", "r-r1"],
    );
    t.case(
        "reserve, held by another session",
        &["reserve", "s2", "adr", "--request-id", "r-r2"],
    );
    let note = t.case(
        "remember",
        &[
            "remember",
            "w",
            "the parser counts bytes",
            "src/lib.rs",
            "--tag",
            "parser",
            "--request-id",
            "r-n1",
        ],
    );
    t.case("recall", &["recall", "w", "parser"]);
    let note = string(&note, &["note", "note_id"]).to_owned();
    t.case("forget", &["forget", "w", &note, "--request-id", "r-n2"]);
    t.case(
        "decide",
        &[
            "decide",
            "w",
            "The field is upload_id.",
            "src/lib.rs",
            "--avoid",
            "  uploadId: string,",
            "--keep",
            "  upload_id: string,",
            "--request-id",
            "r-d1",
        ],
    );
    t.case("decisions", &["decisions", "w"]);
    let message = t.case(
        "message",
        &[
            "message",
            "w",
            "please review the parser",
            "--to",
            "s2",
            "--from",
            "s1",
            "--request-id",
            "r-m1",
        ],
    );
    let message = string(&message, &["message", "message_id"]).to_owned();
    t.case("messages show", &["messages", "show", "w", &message]);
    t.case("messages status", &["messages", "status", "w", &message]);
    t.case("brief", &["brief", "s2", "--request-id", "r-b1"]);
    t.request("offer message for hook output", "r-b-out",
        json!({"op":"brief","session_id":"s2","max_peers":4,"deliver":true,"confirm_messages":true}));
    t.request("confirm hook output", "r-b-confirm",
        json!({"op":"confirm_message_output","session_id":"s2","brief_id":"r-b-out","message_ids":[message]}));
    t.case("ack", &["ack", "s2", &message, "--request-id", "r-m2"]);
    t.case(
        "handoff",
        &[
            "handoff",
            "s1",
            "take over the parser",
            "--request-id",
            "r-m3",
        ],
    );
    t.case(
        "messages retract",
        &[
            "messages",
            "retract",
            "w",
            "last",
            "--from",
            "s1",
            "--request-id",
            "r-m4",
        ],
    );
    t.request(
        "session end",
        "r-e1",
        json!({"op": "session_end", "session_id": "s2"}),
    );
    t.request(
        "adopt",
        "r-e2",
        json!({"op": "adopt", "session_id": "s1", "from": "s2"}),
    );
    t.request("version", "read", json!({"op": "version"}));
    t.request(
        "status line",
        "read",
        json!({"op": "status_line", "root": t.work(), "from_ms": 0}),
    );
    t.case("status", &["status"]);
    t.case("status --all", &["status", "--all"]);
    t.case("recap", &["recap", "w"]);
    t.case("recap --since-seq", &["recap", "w", "--since-seq", "0"]);
    t.case("trail", &["trail", "w"]);
    t.case("today", &["today", "w"]);
    t.case("report", &["report", "w"]);
    t.case("count", &["count"]);
    t.case("graph history", &["graph", "history", "w", "parse"]);
    t.case("compact", &["compact"]);
    t.case("workspace remove", &["workspace", "remove", "w"]);
    std::fs::rename(t.work(), t.base.join("moved")).unwrap();
    let moved = t.base.join("moved").display().to_string();
    t.case(
        "workspace move",
        &["workspace", "move", "w", &moved, "--request-id", "r-w2"],
    );
    t.case(
        "workspace remove --apply",
        &[
            "workspace",
            "remove",
            "w",
            "--apply",
            "--request-id",
            "r-w3",
        ],
    );
}

/// Graph queries, checks and landing turns, interface notices, the scan's
/// and hosts' observations, remote awareness and the dashboard (issue #325).
// Unix only: it waits for the Git observer's source-graph scan, which runs on Unix only.
#[cfg(unix)]
#[test]
fn transcript_of_the_remaining_outcomes() {
    let mut t = Transcript::new("two");
    let work = t.work().display().to_string();
    let tree = "e2dd98466274a2f79e9aaf75ddcb0a996b15fe76";
    let head = "3151388a147d1a4c8b1a5a46910ac04c7cceb909";
    t.run(&["workspace", "add", "w", &work, "--request-id", "r-ws"]);
    t.wait_for_scan("w");
    t.run(&["session", "start", "s1", "w", "--request-id", "r-s1"]);
    t.run(&["session", "start", "s2", "w", "--request-id", "r-s2"]);

    t.case("graph symbol", &["graph", "symbol", "w", "parse"]);
    t.case("graph path", &["graph", "path", "w", "parse", "parse"]);
    t.case("graph map", &["graph", "map", "w"]);
    let units = t.base.join("units.json");
    std::fs::write(&units, r#"[{"id":"a","paths":["x.rs"]},{"id":"b"}]"#).unwrap();
    t.case(
        "plan",
        &["plan", "w", "--units", &units.display().to_string()],
    );
    t.case("graph blind-spots", &["graph", "blind-spots", "w"]);
    t.case("graph inflight", &["graph", "inflight", "w"]);
    support::owner_grants(&t.base.join("state"), true);
    let index = t.base.join("index.jsonl").display().to_string();
    let index_json = t.base.join("index-json.jsonl").display().to_string();
    t.case_twice(
        "graph export",
        &["graph", "export", "w", "--out", &index],
        &["graph", "export", "w", "--out", &index_json],
    );
    t.case("graph import", &["graph", "import", "w", "--in", &index]);
    t.request(
        "graph context",
        "read",
        json!({"op": "graph_context", "workspace_id": "w", "names": ["parse"], "limit": 3}),
    );
    t.request(
        "check calls",
        "read",
        json!({"op": "check_calls", "session_id": "s1",
            "calls": [{"path": "src/lib.rs", "line": 2, "name": "parse", "args": 1, "member": false}]}),
    );
    t.request(
        "outline read",
        "r-g1",
        json!({"op": "outline_read", "session_id": "s1", "path": "src/lib.rs",
            "digest": "a".repeat(64), "lines": 3, "bytes": 60}),
    );

    let check = t.request(
        "record check",
        "r-k1",
        json!({"op": "record_check", "workspace_id": "w", "name": "unit", "command": "cargo test",
            "tree_oid": tree, "head_oid": head, "inputs": [], "result": {"type": "passed"},
            "duration_ms": 1200}),
    );
    t.request(
        "check status",
        "read",
        json!({"op": "check_status", "workspace_id": "w", "tree_oid": tree}),
    );
    t.request(
        "landing readiness",
        "read",
        json!({"op": "landing_readiness", "workspace_id": "w", "name": "unit", "tree_oid": tree}),
    );
    t.request(
        "flaky tests",
        "read",
        json!({"op": "flaky_tests", "workspace_id": "w"}),
    );
    t.request(
        "forget flaky test",
        "r-k2",
        json!({"op": "forget_flaky_test", "workspace_id": "w", "test": "parses"}),
    );
    t.request(
        "examples",
        "read",
        json!({"op": "examples", "workspace_id": "w"}),
    );
    t.request(
        "retire example",
        "r-ex1",
        json!({"op": "retire_example", "workspace_id": "w", "example_id": "ex-none"}),
    );
    t.request(
        "show example",
        "r-ex2",
        json!({"op": "show_example", "session_id": "s1", "example_id": "ex-none"}),
    );
    t.request(
        "auto check enable",
        "r-k3",
        json!({"op": "auto_check_enable", "workspace_id": "w", "name": "auto", "argv": ["true"],
            "timeout_s": 30}),
    );
    t.request(
        "auto check disable",
        "r-k4",
        json!({"op": "auto_check_disable", "workspace_id": "w"}),
    );
    t.request(
        "swarm",
        "r-swarm",
        json!({"op":"swarm_start","swarm_id":"s1","workspace_id":"w","members":[
            {"name":"claude-1","host":"claude-code","session_id":"claude-code.crew1","lead":true}]}),
    );
    t.request(
        "register swarm lead",
        "r-ledger-register",
        json!({"op":"session_register","session_id":"claude-code.crew1","workspace_id":"w"}),
    );
    t.request(
        "join swarm",
        "r-ledger-join",
        json!({"op":"swarm_attach","session_id":"claude-code.crew1","swarm_id":"s1"}),
    );
    let mut pane = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut pane, &t.base.join("home"))
        .current_dir(t.work())
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(t.base.join("state"))
        .args(["swarm", "view", "s1"]);
    let shown = pane.output().unwrap();
    assert!(shown.status.success(), "{shown:?}");
    let shown = String::from_utf8(shown.stdout).unwrap();
    assert!(shown.contains("claude-1"), "{shown}");
    t.case(
        "task ledger",
        &[
            "task",
            "add",
            "Check the parser",
            "--session",
            "claude-code.crew1",
            "--request-id",
            "r-ledger",
        ],
    );
    let lead = "claude-code.crew1";
    let list = ["task", "list", "--session", lead];
    let (code, listed, _) = t.run(&list);
    assert_eq!(code, Some(0));
    for word in ["t1", "open", "Check the parser"] {
        assert!(listed.contains(word), "{listed}");
    }
    let ledger = t.case("list swarm tasks", &list);
    assert_eq!(ledger["tasks"].as_array().unwrap().len(), 1, "retried add");
    let after = t.case(
        "list after last task",
        &["task", "list", "--session", lead, "--after", "t1"],
    );
    assert_eq!(after["tasks"], json!([]));
    let outsider = t.case("refuse nonmember", &["task", "list", "--session", "s2"]);
    assert_eq!(outsider["code"], "not_swarm_member");
    let refused = t.case(
        "refuse unverified task",
        &[
            "task",
            "done",
            "t1",
            "--session",
            lead,
            "--request-id",
            "r-early",
        ],
    );
    assert_eq!(refused["code"], "invalid_task");
    for (id, args, expected) in [
        ("r-claim", vec!["claim", "t1"], "claimed"),
        (
            "r-block",
            vec!["block", "t1", "--reason", "Needs a fixture"],
            "blocked",
        ),
        ("r-resume", vec!["claim", "t1"], "claimed"),
        (
            "r-verify",
            vec!["verify", "t1", "--evidence", "Parser test passed"],
            "verified",
        ),
        ("r-done", vec!["done", "t1"], "done"),
        ("r-reopen", vec!["reopen", "t1"], "open"),
    ] {
        let mut words = vec!["task"];
        words.extend(args);
        words.extend(["--session", lead, "--request-id", id]);
        let outcome = t.case("change swarm task", &words);
        assert_eq!(outcome["tasks"][0]["state"], expected);
        let (_, listed, _) = t.run(&list);
        for field in ["owner", "reason", "evidence"] {
            if let Some(value) = outcome["tasks"][0][field].as_str() {
                assert!(listed.contains(value), "{field}: {listed}");
            }
        }
    }
    let refused = t.request(
        "admit tool, lead write",
        "r-lead-write",
        json!({"op": "admit_tool", "session_id": lead, "paths": ["src/lib.rs"], "ttl_ms": 30000,
            "operation": {"operation_id": "op-lead", "source": "cli", "tool": "Write",
                "input_digest": "c".repeat(64)},
            "git_ignored": []}),
    );
    assert_eq!(refused["paths"], json!(["src/lib.rs"]), "{refused}");
    t.swarm = Some("s1".into());
    let ended = t.case(
        "end swarm for review",
        &[
            "swarm",
            "end",
            "--session",
            lead,
            "--summary",
            "Review the parser",
            "--request-id",
            "r-end",
        ],
    );
    assert_eq!(ended["swarm"]["ended"]["reason"], "lead_ended");
    t.swarm = None;
    t.request(
        "wake",
        "r-wk1",
        json!({"op": "wake_disable", "workspace_id": "w"}),
    );
    let check_id = check["check"]["check_id"]
        .as_str()
        .unwrap_or("check")
        .to_owned();
    t.request(
        "record landing",
        "r-k5",
        json!({"op": "record_landing", "workspace_id": "w", "onto": "main", "commit_oid": head,
            "tree_oid": tree, "inputs": [], "check_id": check_id}),
    );

    let take = |session: &str, queue: Value| {
        let mut command = json!({"op": "take_turn", "workspace_id": "w", "onto": "main",
            "session_id": session, "ttl_ms": 60000});
        if !queue.is_null() {
            command["queue"] = queue;
        }
        command
    };
    t.request("take turn", "r-t1", take("s1", Value::Null));
    t.request("take turn, busy", "r-t2", take("s2", Value::Null));
    t.request(
        "take turn, waiting",
        "r-t3",
        take(
            "s2",
            json!({"ticket": "r-t3", "wait_ms": 60000, "joined": false}),
        ),
    );
    t.request(
        "turn queue",
        "read",
        json!({"op": "turn_queue", "workspace_id": "w", "onto": "main"}),
    );
    t.request(
        "release turn",
        "r-t6",
        json!({"op": "release_turn", "workspace_id": "w", "onto": "main", "turn_id": "r-t1",
            "attempts": []}),
    );
    t.request("take turn, unavailable", "r-t4", take("s1", Value::Null));
    t.request(
        "leave turn queue",
        "r-t5",
        json!({"op": "leave_turn_queue", "workspace_id": "w", "onto": "main", "ticket": "r-t3",
            "reason": "cancelled"}),
    );

    let notice = t.request(
        "observe interface",
        "r-f1",
        json!({"op": "observe_interface", "workspace_id": "w", "path": "src/lib.rs",
            "changes": [{"name": "parse", "kind": "function", "change": "signature_changed",
                "before": "fn parse(input: &str) -> usize", "after": "fn parse(input: &[u8]) -> usize"}],
            "dependents": []}),
    );
    let notice_id = notice["notice"]["notice_id"]
        .as_str()
        .unwrap_or("notice")
        .to_owned();
    let other = t.base.join("other").display().to_string();
    support::git_fixed_date(&t.work(), &["worktree", "add", "-q", "-b", "topic", &other]);
    t.run(&["workspace", "add", "w2", &other, "--request-id", "r-ws2"]);
    t.wait_for_scan("w2");
    t.request(
        "observe interface dependents",
        "r-f2",
        json!({"op": "observe_interface_dependents", "notice_workspace_id": "w",
            "notice_id": notice_id, "workspace_id": "w2", "paths": ["src/lib.rs"]}),
    );
    t.request(
        "acknowledge interface",
        "r-f3",
        json!({"op": "acknowledge_interface", "session_id": "s2", "notice_ids": [notice_id]}),
    );
    t.request(
        "between steps",
        "r-f4",
        json!({"op": "between_steps", "session_id": "s2", "stops": 0}),
    );
    t.request(
        "observe note anchors",
        "r-f5",
        json!({"op": "observe_note_anchors", "workspace_id": "w"}),
    );

    let digest = |c: &str| c.repeat(64);
    t.request(
        "observe source",
        "r-v1",
        json!({"op": "observe_source", "session_id": "s2", "origin": "read",
            "files": [{"path": "src/lib.rs", "state": {"type": "present", "digest": digest("a")}}]}),
    );
    let admit = |id: &str, base: &str, overwrites: Value| {
        json!({"op": "admit_tool", "session_id": "s2", "paths": ["src/lib.rs"], "ttl_ms": 30000,
            "operation": {"operation_id": id, "source": "cli", "tool": "Write",
                "input_digest": digest("c")},
            "base": [{"path": "src/lib.rs", "state": {"type": "present", "digest": digest(base)}}],
            "overwrites": overwrites})
    };
    t.request(
        "admit tool, stale base",
        "r-v2",
        admit("op-2", "b", json!([])),
    );
    let open = json!({"type": "symbol", "path": "src/lib.rs", "symbol": ["parse"]});
    t.request(
        "report keys",
        "r-vk1",
        json!({"op": "report_keys", "session_id": "s2", "keys": [{"key": open,
            "kind": "body_edit", "hash": digest("d"),
            "enclosing": [{"key": {"type": "file", "path": "src/lib.rs"}, "hash": digest("a")}]}]}),
    );
    let mut stale_key = admit("op-k2", "a", json!([]));
    stale_key["keys"] = json!([{"key": open, "kind": "body_edit", "base_version": 1,
        "base_hash": digest("d"), "observed_hash": digest("e")}]);
    t.request("admit tool, stale key", "r-vk2", stale_key);
    t.run(&["session", "start", "s3", "w", "--request-id", "r-s3"]);
    let real = sha256_hex(&t.work().join("src/lib.rs"));
    let mut unread = admit(
        "op-3",
        "a",
        json!([{"path": "src/lib.rs", "session_id": "s1",
            "lines": [{"start_line": 2, "end_line": 2}], "age_ms": 2000}]),
    );
    unread["session_id"] = json!("s3");
    unread["base"][0]["state"]["digest"] = json!(real);
    t.request("admit tool, unread lines", "r-v3", unread);
    t.request(
        "observe interface, listing a dependent",
        "r-v3i",
        json!({"op": "observe_interface", "workspace_id": "w", "path": "src/api.rs",
            "changes": [{"name": "parse", "kind": "function", "change": "removed",
                "before": "fn parse(input: &str) -> usize"}],
            "dependents": ["src/lib.rs"]}),
    );
    let mut held = admit("op-3i", "a", json!([]));
    held["session_id"] = json!("s3");
    held["base"][0]["state"]["digest"] = json!(real);
    t.request("admit tool, interface held", "r-v3h", held);
    t.request(
        "record wait",
        "r-v4",
        json!({"op": "record_wait", "session_id": "s2", "paths": ["src/lib.rs"],
            "holder_session_id": "s1", "waited_ms": 100, "result": "refused_conflict"}),
    );
    t.request(
        "observe scan",
        "r-v5",
        json!({"op": "observe_scan", "workspace_id": "w", "failure": "the disk is unreadable"}),
    );
    t.request(
        "observe hosts",
        "r-v6",
        json!({"op": "observe_hosts", "not_installed": ["codex"]}),
    );
    t.request(
        "observe checkout",
        "r-v7",
        json!({"op": "observe_checkout", "workspace_id": "w", "from_branch": "refs/heads/main",
            "to_branch": "refs/heads/topic", "from_head": head, "to_head": head, "files": 2}),
    );
    t.request(
        "observe checkout run",
        "r-v8",
        json!({"op": "observe_checkout_run", "session_id": "s1", "command": "git switch topic",
            "to_branch": "refs/heads/topic", "to_head": head, "ran_ms": 50}),
    );
    t.request(
        "observe uncoordinated",
        "r-v9",
        json!({"op": "observe_uncoordinated", "workspace_id": "w",
            "files": [{"path": "src/lib.rs", "state": {"type": "present", "digest": digest("d")}}]}),
    );

    t.request(
        "remote enable",
        "r-r1",
        json!({"op": "remote_enable", "workspace_id": "w", "remote": "origin",
            "participant": "0123456789abcdef0123456789abcdef", "name": "alice", "share_task": false}),
    );
    t.request(
        "remote published",
        "r-r4",
        json!({"op": "remote_published", "workspace_id": "w", "sequence": 1,
            "signature": "signature-one", "payload": "{}", "published_at_ms": 1_800_000_000_000_u64}),
    );
    t.request(
        "remote outbox",
        "read",
        json!({"op": "remote_outbox", "workspace_id": "w"}),
    );
    t.request(
        "remote sent",
        "read",
        json!({"op": "remote_sent", "workspace_id": "w", "limit": 10}),
    );
    t.request(
        "observe remote",
        "r-r2",
        json!({"op": "observe_remote", "workspace_id": "w",
            "publication": {"participant": "fedcba9876543210fedcba9876543210", "name": "bob",
                "sequence": 1, "work": []}}),
    );
    t.request(
        "remote disable",
        "r-r3",
        json!({"op": "remote_disable", "workspace_id": "w"}),
    );
    t.request(
        "record git trouble",
        "r-g1",
        json!({"op": "record_git_trouble", "session_id": "s2", "kind": "conflict", "verb": "rebase"}),
    );
    t.request(
        "git trouble request",
        "read",
        json!({"op": "git_trouble", "workspace_id": "w2"}),
    );
    t.case(
        "state summary request",
        &["request", r#"{"version":10,"request_id":"read","command":{"op":"state_summary","root":null,"from_ms":0},"capabilities":["state_summary"]}"#],
    );
    t.request(
        "collisions request",
        "read",
        json!({"op": "collisions", "workspace_id": "w2", "open_only": true}),
    );
    let open = t.request(
        "collisions of w",
        "read",
        json!({"op": "collisions", "workspace_id": "w", "open_only": true}),
    );
    let id = open["list"]["items"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no open collision in w: {open}"))
        .to_owned();
    t.case(
        "collision resolve",
        &["collision", "resolve", "w", &id, "--request-id", "r-c1"],
    );
    t.request(
        "count request",
        "read",
        json!({"op": "count", "days": [0, 86_400_000]}),
    );
    t.request("dashboard", "read", json!({"op": "dashboard"}));
    t.request(
        "record usage",
        "r-u1",
        json!({"op": "record_usage", "session_id": "s2", "model": "claude-opus-5-5",
            "tokens": {"input": 12, "output": 340, "cache_write": 5000, "cache_read": 90000}}),
    );
    t.request("usage", "read", json!({"op": "usage", "workspace_id": "w"}));
}

/// `task release` gives a claimed task back to the pool. Another member who
/// is not the lead gets the ledger's refusal.
// Unix only, like the other transcripts: they share one daemon harness.
#[cfg(unix)]
#[test]
fn task_release_returns_an_owned_task_to_the_pool() {
    let mut t = Transcript::new("release");
    let work = t.work().display().to_string();
    t.run(&["workspace", "add", "w", &work, "--request-id", "r-ws"]);
    let (lead, owner, peer) = ("claude-code.lead", "claude-code.owner", "claude-code.peer");
    t.request(
        "swarm",
        "r-swarm",
        json!({"op":"swarm_start","swarm_id":"s1","workspace_id":"w","members":[
            {"name":"lead","host":"claude-code","session_id":lead,"lead":true},
            {"name":"owner","host":"claude-code","session_id":owner,"lead":false},
            {"name":"peer","host":"claude-code","session_id":peer,"lead":false}]}),
    );
    for (i, id) in [lead, owner, peer].into_iter().enumerate() {
        t.request(
            "register swarm lead",
            &format!("r-reg{i}"),
            json!({"op":"session_register","session_id":id,"workspace_id":"w"}),
        );
        t.request(
            "join swarm",
            &format!("r-join{i}"),
            json!({"op":"swarm_attach","session_id":id,"swarm_id":"s1"}),
        );
    }
    t.case(
        "task ledger",
        &[
            "task",
            "add",
            "Check",
            "--session",
            lead,
            "--request-id",
            "r-add",
        ],
    );
    let state = |t: &mut Transcript, id: &str, session: &str, rid: &str, action: &str| {
        t.case(
            "change swarm task",
            &[
                "task",
                action,
                id,
                "--session",
                session,
                "--request-id",
                rid,
            ],
        )
    };
    assert_eq!(
        state(&mut t, "t1", owner, "r-claim", "claim")["tasks"][0]["state"],
        "claimed"
    );
    let refused = state(&mut t, "t1", peer, "r-peer", "release");
    assert_eq!(refused["code"], "invalid_task", "{refused}");
    let released = state(&mut t, "t1", owner, "r-release", "release");
    assert_eq!(released["tasks"][0]["state"], "open", "{released}");
    assert!(released["tasks"][0]["owner"].is_null(), "{released}");
    let (code, _, stderr) = t.run(&["task", "release", "t1", "--session", owner]);
    assert_eq!(code, Some(1), "release needs --request-id");
    assert!(stderr.contains("--request-id"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn named_stop_reports_the_unknown_run_in_the_current_workspace() {
    let t = Transcript::new("stop");
    support::git_fixed_date(&t.base, &["init", "-q", "-b", "main"]);
    let root = t.base.canonicalize().unwrap();
    let id = langspan::hook::user_workspace_id(&root);
    let (code, _, error) = t.run(&[
        "workspace",
        "add",
        &id,
        root.to_str().unwrap(),
        "--request-id",
        "r-work",
    ]);
    assert_eq!(code, Some(0), "{error}");
    for json in [false, true] {
        let mut args = vec!["swarm", "stop", "missing"];
        if json {
            args.push("--json");
        }
        let (code, output, error) = t.run(&args);
        assert_eq!(code, Some(1));
        assert!(output.is_empty());
        assert!(
            error.contains("No running or ended swarm named missing"),
            "{error}"
        );
    }
}

#[cfg(unix)]
struct FixtureTranscript {
    base: PathBuf,
    server: Option<std::thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl FixtureTranscript {
    fn new(fixture: &'static str, replies: usize) -> Self {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        let base = support::scratch_dir("lst-fix");
        std::fs::create_dir_all(base.join("home")).unwrap();
        let state = base.join("state");
        support::private_dir(&state);
        let sock = support::socket_fits(state).join("daemon.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600)).unwrap();
        let server = std::thread::spawn(move || {
            let template: Value = serde_json::from_str(fixture).unwrap();
            for index in 0..replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                reader.read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                let mut response = template.clone();
                response["version"] = request["version"].clone();
                response["request_id"] = request["request_id"].clone();
                response["replayed"] = json!(index > 0);
                let mut bytes = serde_json::to_vec(&response).unwrap();
                bytes.push(b'\n');
                stream.write_all(&bytes).unwrap();
            }
        });
        Self {
            base,
            server: Some(server),
        }
    }

    fn run(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        let output = support::in_home(&mut command, &self.base.join("home"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("TZ", "UTC")
            .env("LANGSPAN_STATE_DIR", self.base.join("state"))
            .current_dir(&self.base)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn case(&mut self, title: &str, args: &[&str]) -> (String, Value) {
        let (code, stdout, stderr) = self.run(args);
        let json_args: Vec<&str> = args.iter().copied().chain(["--json"]).collect();
        let (json_code, json_stdout, json_stderr) = self.run(&json_args);
        let response: Value = serde_json::from_str(&json_stdout).unwrap_or_else(|error| {
            panic!(
                "`langspan {args:?} --json` printed no JSON ({error}): {json_stdout}{json_stderr}"
            )
        });
        let outcome: Outcome = serde_json::from_value(response["outcome"].clone())
            .unwrap_or_else(|error| panic!("{title}: not an outcome ({error}): {response}"));
        assert_eq!(case_of(&outcome), title);
        assert_eq!(
            json_code,
            Some(exit_code_of(&response)),
            "{title}: {response}"
        );
        assert_eq!(code, json_code, "{title}: exit with and without --json");
        assert!(!stdout.trim().is_empty(), "{title}: no human output");
        assert!(
            stderr.is_empty() && json_stderr.is_empty(),
            "{title} logged: {stderr}{json_stderr}"
        );
        (stdout, response["outcome"].clone())
    }
}

#[cfg(unix)]
impl Drop for FixtureTranscript {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

#[cfg(unix)]
#[test]
fn semantic_conflict_transcript_verifies_summary_json_and_exit_code() {
    let mut t = FixtureTranscript::new(
        include_str!("../fixtures/semantic-conflict-outcome-v10.json"),
        2,
    );
    let (human, outcome) = t.case(
        "admit, semantic conflict",
        &[
            "admit",
            "codex.bob",
            "src/status.rs",
            "--request-id",
            "r-sem",
        ],
    );
    let summary = "claude-code.alice holds exported symbol Clock in src/core.rs, which src/status.rs uses; retry after 80 ms or wait for release.";
    assert!(human.contains(summary), "{human}");
    assert_eq!(outcome["type"], "semantic_conflict");
    assert_eq!(outcome["holder_session_id"], "claude-code.alice");
    assert_eq!(outcome["symbol"], "Clock");
    assert_eq!(
        outcome["edge"],
        json!({"relation": "uses", "symbol": "Clock", "hops": 1})
    );
    assert_eq!(outcome["requestedScope"], "src/status.rs");
    assert_eq!(outcome["holderScope"], "src/core.rs");
    assert_eq!(outcome["retry_after_ms"], 80);
    assert_eq!(outcome["summary"], summary);
}

#[cfg(unix)]
#[path = "cli_transcript/headless_swarm.rs"]
mod headless_swarm;
#[cfg(unix)]
#[path = "cli_transcript/wcp_verbs.rs"]
mod wcp_verbs;
