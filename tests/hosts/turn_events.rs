#![cfg(unix)]
//! The end of a reply (Stop, StopFailure, SubagentStop), the end of a tool
//! batch (PostToolBatch), Codex's Stop and SessionEnd, and the version a
//! Codex session is given of a file it first patches, through the real hook
//! executable and a real daemon. Claude Code events are the ones captured
//! from Claude Code 2.1.330 (`fixtures/claude-code-2.1.330`), with paths and
//! session IDs rewritten for each test. Codex events are the ones a real
//! Codex sent in the capture of `scripts/capture-codex.sh`
//! (`fixtures/codex-2026-11-26`), replayed in their order with this
//! fixture's checkout put in; the coordinator record of that run is
//! `docs/evidence/codex-turn-events/langspan-events.txt`.

use crate::support;
use support::{HookRun, World};

use langspan::{ipc::client, protocol::Request};
use langspan_core::{Command, Event, LeaseStatus, Outcome, State};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};

const ALICE: &str = "00000000-0000-4000-8000-00000000000a";
const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const CAPTURED_AGENT: &str = "a8830b110c1d1bfdf";

const FILES: &[(&str, &str)] = &[
    ("a.txt", "hello\n"),
    ("b.txt", "hello\n"),
    ("README.md", "hello\n"),
    ("src/lib.rs", "fn greet() {}\n"),
    ("notes.txt", "alpha\nbeta\n"),
    ("cart.py", CART),
];

const CART: &str = "TAX = 0.2\n\n\ndef total(prices):\n    subtotal = sum(prices)\n    return round(subtotal * (1 + TAX), 2)\n";

impl World {
    /// These files in a plain directory: no Git here.
    fn in_a_plain_directory() -> Self {
        World::files("ls-turn", FILES).started(&[])
    }
    /// Every record: these tests read closed admissions, which `status`
    /// only counts.
    fn state(&self) -> State {
        client::full_state(&self.state_dir()).unwrap()
    }
    fn events(&self) -> Vec<Event> {
        let request = Request::new(
            "read",
            Command::Events {
                after: 0,
                limit: 1000,
            },
        );
        match client::call(&self.state_dir(), &request).unwrap().outcome {
            Outcome::Events { events } => events.into_iter().map(|e| e.event).collect(),
            other => panic!("{other:?}"),
        }
    }
    /// Lease statuses of one LangSpan session, by path.
    fn leases(&self, session: &str) -> Vec<(Vec<String>, LeaseStatus)> {
        self.state()
            .leases()
            .values()
            .filter(|lease| lease.session_id == session)
            .map(|lease| (lease.paths.clone(), lease.status.clone()))
            .collect()
    }
    /// A captured Claude Code event, moved into this fixture's checkout and
    /// given `session` as its session ID.
    fn captured(&self, name: &str, session: &str) -> Value {
        let path = format!(
            "{}/fixtures/claude-code-2.1.330/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = fs::read_to_string(path)
            .unwrap()
            .replace("/work/demo", self.work().to_str().unwrap());
        let mut event: Value = serde_json::from_str(&text).unwrap();
        event["session_id"] = json!(session);
        event
    }
    /// A Claude Code `Write` hook. A present file is read first on
    /// `PreToolUse` so this is the write itself, not the one-time refusal
    /// of a file the session has never seen.
    fn claude_tool(
        &self,
        session: &str,
        agent: Option<&str>,
        name: &str,
        call: &str,
        file: &str,
    ) -> HookRun {
        let path = self.work().join(file);
        let hook = |phase: &str, call: &str, tool: &str, input: Value| {
            let mut event = self.tool_event(session, phase, call, tool, input);
            if let Some(agent) = agent {
                event["agent_id"] = json!(agent);
                event["agent_type"] = json!("Explore");
            }
            self.hook("claude-code", event)
        };
        if name == "PreToolUse" && path.is_file() {
            let input = json!({"file_path": path});
            let read = hook("PostToolUse", &format!("{call}-read"), "Read", input);
            assert_eq!(read.coverage, "read_recorded");
        }
        let input = json!({"file_path": path, "content": "x\n"});
        hook(name, call, "Write", input)
    }
    /// Event `number` (from 1) of the real Codex capture, in this fixture's
    /// checkout.
    fn codex_captured(&self, number: usize) -> Value {
        let line = include_str!("../../fixtures/codex-2026-11-26/events.jsonl")
            .lines()
            .nth(number - 1)
            .unwrap()
            .replace("/work/repo", self.work().to_str().unwrap());
        serde_json::from_str(&line).unwrap()
    }
    /// Send captured Codex events `numbers` in order; the last one's run.
    fn codex_replay(&self, numbers: std::ops::RangeInclusive<usize>) -> HookRun {
        let mut last = None;
        for number in numbers {
            last = Some(self.hook("codex", self.codex_captured(number)));
        }
        last.unwrap()
    }
    fn grok_captured(&self, number: usize) -> Value {
        let line = include_str!("../../fixtures/grok-build-1.0.116.jsonl")
            .lines()
            .nth(number - 1)
            .unwrap()
            .replace("/work/demo", self.work().to_str().unwrap());
        serde_json::from_str(&line).unwrap()
    }
    fn grok(&self, event: &Value) -> HookRun {
        let (state, work) = (self.state_dir(), self.work());
        let extra = ["--caller", "grok"];
        support::hook_run(&state, "claude-code", "work", &work, &extra, event)
    }
    fn grok_edits(&self, number: usize) {
        let input = &self.grok_captured(number)["tool_input"];
        let (old, new) = (&input["old_string"], &input["new_string"]);
        let path = self.work().join("cart.py");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            text.replace(old.as_str().unwrap(), new.as_str().unwrap()),
        )
        .unwrap();
    }
    /// The capture's peer: the Claude Code `Write` of `notes.txt` that
    /// `scripts/capture-codex.sh` sends between the two Codex turns, with the
    /// file written between its two events as the script writes it.
    fn capture_peer(&self) {
        let text = "alpha\nbeta\npeer\n";
        self.claude_writes(CAPTURE_PEER, "capture-peer-write", "notes.txt", text);
    }
    /// The capture's CLI holder of `notes.txt`, as the script starts it.
    fn capture_holder(&self) {
        for args in [
            &[
                "session",
                "start",
                CAPTURE_HOLDER,
                "work",
                "--request-id",
                "hold-start",
            ][..],
            &[
                "admit",
                CAPTURE_HOLDER,
                "notes.txt",
                "--ttl-ms",
                "60000",
                "--request-id",
                "hold",
            ],
        ] {
            let (code, stdout, stderr) = self.cli(args);
            assert_eq!(code, 0, "{stdout}{stderr}");
        }
    }
}

/// The capture's two Codex sessions, as LangSpan names them, and the peer
/// and holder sessions the capture script adds.
const CODEX_A: &str = "codex.00000000-0000-7000-8000-00000000000a";
const CODEX_B: &str = "codex.00000000-0000-7000-8000-00000000000b";
const CAPTURE_PEER: &str = "capture-peer-repo-XXXXXX";
const CAPTURE_HOLDER: &str = "work.holder";
/// The real run's digest of `notes.txt` as `alpha\nbeta\n`, and of the
/// identical patch input refused and then admitted in turn 2.
const REAL_FIRST_VERSION: &str = "e49c81e2d2f84e259d40e2fb8192f3bcd198b355184845d76d8f58807d0d78ee";
const REAL_RETRIED_INPUT: &str = "14104956626e1f6dc00a8f26c87bff39503f8042eb39a5b2b719d38256d88004";

/// The coordinating events of a log, in order, with session names reduced
/// to the part a replay shares with the real run: what each admission,
/// version, refusal, stop and end was, not its IDs or times.
fn coordination(events: impl IntoIterator<Item = Value>) -> Vec<String> {
    let who = |session: &Value| {
        let session = session.as_str().unwrap();
        if session.contains("capture-peer") {
            "peer".to_owned()
        } else if session.ends_with(".holder") {
            "holder".to_owned()
        } else {
            session.to_owned()
        }
    };
    events
        .into_iter()
        .filter_map(|event| {
            Some(match event["type"].as_str()? {
                "lease_granted" => {
                    let lease = &event["lease"];
                    format!(
                        "granted {} {} base_unknown={} regions={}",
                        who(&lease["session_id"]),
                        lease["paths"],
                        lease["base_unknown"],
                        lease["regions"].is_array()
                    )
                }
                "lease_completed" => "completed".into(),
                "source_observed" => format!(
                    "version {} {} {}",
                    who(&event["session_id"]),
                    event["origin"],
                    event["files"]
                ),
                "write_refused" => format!(
                    "refused {} {} {} by {}",
                    who(&event["session_id"]),
                    event["kind"],
                    event["paths"],
                    who(&event["peer_session_id"])
                ),
                "operation_observed" => format!(
                    "observed {} {}",
                    who(&event["observation"]["session_id"]),
                    event["observation"]["result"]
                ),
                "session_stopped" => format!(
                    "stopped {} released {}",
                    who(&event["session_id"]),
                    event["released"].as_array()?.len()
                ),
                "session_ended" => format!("ended {}", who(&event["session_id"])),
                "session_prompted" => format!(
                    "prompted {} {}",
                    who(&event["session_id"]),
                    event["line_digests"]
                ),
                _ => return None,
            })
        })
        .collect()
}

fn claude(session: &str) -> String {
    format!("claude-code.{session}")
}

const GROK: &str = "grok.00000000-0000-7000-8000-00000000000a";
const GROK_FIRST: &str = "grok.00000000-0000-7000-8000-00000000000b";
const GROK_SECOND: &str = "grok.00000000-0000-7000-8000-00000000000c";

#[test]
fn a_captured_grok_session_is_followed_through_its_own_tools_and_subagents() {
    let f = World::in_a_plain_directory();
    let mut answers = Vec::new();
    for number in 1..=29 {
        let event = f.grok_captured(number);
        let before = event["hook_event_name"] == "PreToolUse";
        let tool = event["tool_name"].as_str().unwrap_or_default().to_owned();
        if number == 10 || number == 22 {
            f.grok_edits(number);
        }
        let run = f.grok(&event);
        if !(tool == "grep" || before && tool == "read_file") {
            assert_ne!(run.coverage, "unsupported", "event {number}: {run:?}");
        }
        if !tool.is_empty() || number == 13 || number == 23 {
            answers.push((number, run.coverage));
        }
        if number == 9 {
            let held = [(vec!["cart.py".to_owned()], LeaseStatus::Active)];
            assert_eq!(f.leases(GROK_FIRST), held);
        }
    }
    let of = |number| {
        let found = answers.iter().find(|(at, _)| *at == number);
        found.unwrap().1.as_str()
    };
    for (number, coverage) in [
        (4, "read_recorded"),
        (8, "read_recorded"),
        (9, "admitted"),
        (10, "observed"),
        (13, "subagent_ended"),
        (20, "read_recorded"),
        (21, "admitted"),
        (22, "observed"),
        (23, "subagent_ended"),
    ] {
        assert_eq!(of(number), coverage, "event {number}: {answers:?}");
    }
    let state = f.state();
    let mut sessions: Vec<_> = state
        .sessions()
        .values()
        .map(|session| (session.session_id.as_str(), session.parent.as_deref()))
        .collect();
    sessions.sort_unstable();
    assert_eq!(
        sessions,
        [
            (GROK, None),
            (GROK_FIRST, Some(GROK)),
            (GROK_SECOND, Some(GROK))
        ]
    );
}

#[test]
fn a_grok_parents_commit_says_how_to_take_an_ended_subagents_file() {
    let f = World::files("ls-turn-grok-adopt", &[("cart.py", CART)]);
    let f = f.committed().started(&[]);
    let work = f.work();
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid")] {
        support::git(&work, &["config", key, value]);
    }
    for number in 1..=13 {
        if number == 10 {
            f.grok_edits(number);
        }
        f.grok(&f.grok_captured(number));
    }
    let root = work.to_str().unwrap();
    let commit = [
        "commit",
        "--mine",
        "--session",
        GROK,
        "-m",
        "p",
        "--root",
        root,
    ];
    let (_, out, _) = f.cli(&commit);
    assert!(out.contains(&format!("cart.py ({GROK_FIRST})")), "{out}");
    assert!(
        out.contains("`langspan commit --mine --adopt ID -m MESSAGE`"),
        "{out}"
    );
    let (code, out, error) = f.cli(&[&commit[..], &["--adopt", GROK_FIRST]].concat());
    assert_eq!(code, 0, "{out}{error}");
    assert_eq!(support::git(&work, &["status", "--porcelain"]), "", "{out}");
}

#[test]
fn another_agent_is_refused_a_file_a_grok_subagent_edits_until_it_read_the_result() {
    let f = World::in_a_plain_directory();
    for number in 1..=9 {
        f.grok(&f.grok_captured(number));
    }
    let peer = |call: &str| f.claude_tool(BOB, None, "PreToolUse", call, "cart.py");
    let held = peer("call-held");
    assert_eq!(held.coverage, "denied", "{held:?}");
    assert!(held.stdout.contains(GROK_FIRST), "{held:?}");
    f.grok_edits(10);
    assert_eq!(f.grok(&f.grok_captured(10)).coverage, "observed");
    let input = json!({"file_path": f.work().join("cart.py"), "content": "x\n"});
    let late = f.tool_event(BOB, "PreToolUse", "call-late", "Write", input);
    let late = f.hook("claude-code", late);
    assert_eq!(late.coverage, "denied_stale", "{late:?}");
    assert!(late.stdout.contains(GROK_FIRST), "{late:?}");
}

#[test]
fn a_grok_edit_of_a_held_file_is_denied_in_the_form_groks_guide_gives() {
    let f = World::in_a_plain_directory();
    f.grok(&f.grok_captured(4));
    let held = f.claude_tool(BOB, None, "PreToolUse", "call-b", "cart.py");
    assert_eq!(held.coverage, "admitted", "{held:?}");
    let run = f.grok(&f.grok_captured(9));
    assert_eq!(run.coverage, "denied", "{run:?}");
    assert_eq!(run.event_name().as_deref(), Some("PreToolUse"));
    assert_eq!(run.decision().as_deref(), Some("deny"));
    let reply: Value = serde_json::from_str(&run.stdout).unwrap();
    let reason = &reply["hookSpecificOutput"]["permissionDecisionReason"];
    assert!(reason.as_str().unwrap().contains("cart.py"), "{reply}");
}

#[test]
fn a_captured_grok_session_reads_again_after_a_refusal_and_then_edits() {
    let f = World::in_a_plain_directory();
    let events: Vec<Value> = include_str!("../../fixtures/grok-build-1.0.116-refused.jsonl")
        .replace("/work/demo", f.work().to_str().unwrap())
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let refused = &events[0]["tool_use_id"];
    let of_refused = events.iter().filter(|e| e["tool_use_id"] == *refused);
    assert_eq!(of_refused.count(), 1, "no result: Grok did not make it");
    let peer = |phase: &str| {
        f.claude_tool(BOB, None, phase, "call-b", "cart.py")
            .coverage
    };
    assert_eq!(peer("PreToolUse"), "admitted");
    let mut answers = vec![f.grok(&events[0]).coverage];
    assert_eq!(peer("PostToolUse"), "observed");
    answers.extend(events[1..].iter().map(|event| f.grok(event).coverage));
    assert_eq!(answers[0], "denied");
    assert_eq!(answers[2..], ["read_recorded", "admitted", "observed"]);
}

#[test]
fn a_grok_edit_whose_text_was_cut_holds_the_whole_file() {
    let regions = |cut: bool| {
        let f = World::in_a_plain_directory();
        f.grok(&f.grok_captured(8));
        let mut event = f.grok_captured(9);
        event["toolInputTruncated"] = json!(cut);
        let run = f.grok(&event);
        assert_eq!(run.coverage, "admitted", "{run:?}");
        let state = f.state();
        state.leases().values().next().unwrap().regions.clone()
    };
    assert!(!regions(false).is_empty(), "its lines are known");
    assert!(regions(true).is_empty(), "the cut text was read");
}

fn grok_write(f: &World, cut: bool) -> String {
    let mut event = f.grok_captured(9);
    event["tool_name"] = json!("write");
    event["tool_use_id"] = json!("call-write");
    let file = event["tool_input"]["file_path"].clone();
    event["tool_input"] = json!({"file_path": file, "content": "TAX = 0.25\n"});
    event["toolInputTruncated"] = json!(cut);
    f.grok(&event).coverage
}

#[test]
fn a_cut_grok_write_of_a_file_the_agent_never_read_is_refused_too() {
    for cut in [false, true] {
        assert_eq!(
            grok_write(&World::in_a_plain_directory(), cut),
            "denied_stale",
            "cut: {cut}"
        );
    }
}

#[test]
fn a_grok_edit_or_read_counts_only_when_its_result_says_it_worked() {
    const READ: usize = 8;
    const EDIT: usize = 10;
    let missing = json!({"file_path": "cart.py", "message": "The string to replace was not found in the file"});
    for (number, result, counts) in [
        (
            EDIT,
            json!({"type": "SearchReplace", "NoMatchesFound": missing}),
            false,
        ),
        (
            EDIT,
            json!({"type": "SearchReplace", "MultipleMatchesFound": "found multiple times"}),
            false,
        ),
        (
            EDIT,
            json!({"type": "SearchReplace", "InvalidInput": "Old string and new string are the same"}),
            false,
        ),
        (
            EDIT,
            json!("The string to replace was not found in the file"),
            false,
        ),
        (
            READ,
            json!({"type": "ReadFile", "FileTooLarge": "too large"}),
            false,
        ),
        (
            EDIT,
            json!({"type": "SearchReplace", "EditsApplied": {}}),
            true,
        ),
        (
            EDIT,
            json!("The file cart.py has been updated successfully."),
            true,
        ),
        (EDIT, json!("The file cart.py has been created."), true),
        (EDIT, json!("Wrote file successfully to cart.py"), true),
        (READ, json!("1\u{2192}TAX = 0.2"), true),
    ] {
        let f = World::in_a_plain_directory();
        if number == EDIT {
            assert_eq!(f.grok(&f.grok_captured(9)).coverage, "admitted");
        }
        let mut done = f.grok_captured(number);
        done["tool_response"] = result.clone();
        f.grok(&done);
        let next = if counts { "admitted" } else { "denied_stale" };
        assert_eq!(grok_write(&f, false), next, "event {number}: {result}");
    }
}

#[test]
fn a_grok_edit_whose_result_has_an_unknown_form_is_told_each_time_and_holds_nothing() {
    let f = World::in_a_plain_directory();
    for result in [Value::Null, json!({"EditsMade": {}})] {
        let call = json!(f.call_id());
        let [mut edit, mut done] = [9, 10].map(|number| f.grok_captured(number));
        (edit["tool_use_id"], done["tool_use_id"]) = (call.clone(), call);
        assert_eq!(f.grok(&edit).coverage, "admitted");
        done["tool_response"] = result;
        let done = f.grok(&done);
        assert_eq!(done.coverage, "not_read", "{done:?}");
        let says = "LangSpan could not read this search_replace call";
        assert_eq!(done.stdout.matches(says).count(), 1, "{done:?}");
    }
    let peer = f.claude_tool(BOB, None, "PreToolUse", "call-b", "cart.py");
    assert_eq!(peer.coverage, "admitted", "{peer:?}");
}

#[test]
fn a_grok_read_by_hash_lines_is_not_called_a_change() {
    let f = World::in_a_plain_directory();
    for tool in ["hashline_read", "hashline_grep"] {
        let mut read = f.grok_captured(8);
        read["tool_name"] = json!(tool);
        let read = f.grok(&read);
        let unread = ["not_read", "unknown_tool"].contains(&read.coverage.as_str());
        assert!(!unread, "{tool}: {read:?}");
        assert_eq!(read.stdout, "", "{tool}: {read:?}");
    }
}

#[test]
fn a_grok_edit_its_own_permissions_deny_no_longer_holds_the_file() {
    let f = World::in_a_plain_directory();
    f.grok(&f.grok_captured(8));
    let mut event = f.grok_captured(9);
    assert_eq!(f.grok(&event).coverage, "admitted");
    event["hook_event_name"] = json!("PermissionDenied");
    assert_eq!(f.grok(&event).coverage, "observed");
    let peer = f.claude_tool(BOB, None, "PreToolUse", "call-b", "cart.py");
    assert_eq!(peer.coverage, "admitted", "{peer:?}");
}

#[test]
fn a_grok_command_its_own_permissions_deny_is_credited_with_no_change() {
    let f = World::files("ls-turn-denied", FILES);
    let f = f.committed().started(&[]);
    let mut event = f.grok_captured(25);
    event["tool_input"] = json!({"command": "python3 check.py"});
    assert_eq!(f.grok(&event).coverage, "shell_observing");
    fs::write(f.work().join("a.txt"), "by the person\n").unwrap();
    event["hook_event_name"] = json!("PermissionDenied");
    let denied = f.grok(&event);
    assert_eq!(denied.coverage, "shell_unchanged", "{denied:?}");
    let credited = |event: &Event| matches!(event, Event::OperationObserved { .. });
    assert!(!f.events().iter().any(credited), "{:?}", f.events());
}

#[test]
fn a_fixture_leaves_a_previous_process_directory_intact() {
    let tmp = fs::canonicalize(support::scratch_root(
        std::env::var_os(support::SCRATCH_ROOT).as_deref(),
    ))
    .unwrap();
    let leftover = tmp.join(format!("ls-turn-{}-0", std::process::id()));
    let created = match fs::create_dir(&leftover) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(error) => panic!("create {}: {error}", leftover.display()),
    };
    let fixture = World::in_a_plain_directory();
    assert_eq!(fixture.base.parent(), Some(tmp.as_path()));
    assert_ne!(fixture.base, leftover);
    assert_eq!(
        fs::metadata(&fixture.base).unwrap().permissions().mode() & 0o777,
        0o700
    );
    drop(fixture);
    assert!(leftover.is_dir());
    if created {
        fs::remove_dir(leftover).unwrap();
    }
}

#[test]
fn a_claude_stop_releases_an_admission_whose_post_tool_event_never_came() {
    let f = World::in_a_plain_directory();
    assert_eq!(
        f.claude_tool(ALICE, None, "PreToolUse", "call-a", "a.txt")
            .coverage,
        "admitted"
    );
    assert_eq!(
        f.claude_tool(BOB, None, "PreToolUse", "call-b", "a.txt")
            .coverage,
        "denied",
        "the open admission still holds the file"
    );
    let batch = f.hook(
        "claude-code",
        f.captured("post-tool-batch-refused-edit", ALICE),
    );
    assert!(batch.coverage.starts_with("batch_"), "{}", batch.detail);
    assert_eq!(
        f.leases(&claude(ALICE)),
        [(vec!["a.txt".to_owned()], LeaseStatus::Active)]
    );
    let stop = f.hook("claude-code", f.captured("stop", ALICE));
    assert_eq!(stop.coverage, "stopped", "{}", stop.detail);
    assert!(stop.detail.contains("1 open admission"), "{}", stop.detail);
    assert!(stop.stdout.is_empty(), "{}", stop.stdout);
    assert_eq!(
        f.leases(&claude(ALICE)),
        [(vec!["a.txt".to_owned()], LeaseStatus::Completed)]
    );
    assert_eq!(
        f.claude_tool(BOB, None, "PreToolUse", "call-b2", "a.txt")
            .coverage,
        "admitted"
    );
    assert!(f.events().iter().any(|event| matches!(event,
        Event::SessionStopped { session_id, released, failure: None, .. }
            if *session_id == claude(ALICE) && released.len() == 1)));
}

#[test]
fn an_edit_the_person_rejects_at_the_prompt_no_longer_holds_the_file() {
    let f = World::in_a_plain_directory();
    let edit = |session, call| f.claude_tool(session, None, "PreToolUse", call, "a.txt");
    assert_eq!(edit(ALICE, "call-a").coverage, "admitted");
    assert_eq!(edit(BOB, "call-b").coverage, "denied");
    let mut rejected = f.captured("stop", ALICE);
    rejected["hook_event_name"] = json!("Interrupt");
    rejected["source"] = json!("user");
    rejected["reason"] = json!("permission_denied");
    let rejected = f.hook("claude-code", rejected);
    assert_eq!(rejected.coverage, "stopped", "{}", rejected.detail);
    assert!(rejected.stdout.is_empty(), "{}", rejected.stdout);
    assert_eq!(edit(BOB, "call-b2").coverage, "admitted");
}

#[test]
fn a_stop_while_a_subagent_runs_leaves_the_subagents_admissions_open() {
    let f = World::in_a_plain_directory();
    f.claude_tool(ALICE, None, "PreToolUse", "call-parent", "a.txt");
    f.claude_tool(
        ALICE,
        Some(CAPTURED_AGENT),
        "PreToolUse",
        "call-sub",
        "b.txt",
    );
    let stop = f.hook(
        "claude-code",
        f.captured("stop-with-running-subagent", ALICE),
    );
    assert_eq!(stop.coverage, "stopped", "{}", stop.detail);
    assert_eq!(
        f.leases(&claude(ALICE)),
        [(vec!["a.txt".to_owned()], LeaseStatus::Completed)]
    );
    let subagent = format!("{}.{CAPTURED_AGENT}", claude(ALICE));
    assert_eq!(
        f.leases(&subagent),
        [(vec!["b.txt".to_owned()], LeaseStatus::Active)]
    );
}

#[test]
fn a_subagent_stop_releases_and_ends_that_subagent_only() {
    let f = World::in_a_plain_directory();
    f.claude_tool(ALICE, None, "PreToolUse", "call-parent", "a.txt");
    f.claude_tool(
        ALICE,
        Some(CAPTURED_AGENT),
        "PreToolUse",
        "call-sub",
        "b.txt",
    );
    let stop = f.hook("claude-code", f.captured("subagent-stop", ALICE));
    assert_eq!(stop.coverage, "subagent_ended", "{}", stop.detail);
    assert!(stop.stdout.is_empty(), "{}", stop.stdout);
    let subagent = format!("{}.{CAPTURED_AGENT}", claude(ALICE));
    assert_eq!(
        f.leases(&subagent),
        [(vec!["b.txt".to_owned()], LeaseStatus::Completed)]
    );
    assert_eq!(
        f.leases(&claude(ALICE)),
        [(vec!["a.txt".to_owned()], LeaseStatus::Active)],
        "the parent is still in its reply"
    );
    let state = f.state();
    assert!(state.activity()[&subagent].ended);
    assert!(
        state
            .activity()
            .get(&claude(ALICE))
            .is_none_or(|activity| !activity.ended)
    );
}

#[test]
fn a_stop_failure_releases_and_records_only_the_error_type() {
    let f = World::in_a_plain_directory();
    f.claude_tool(ALICE, None, "PreToolUse", "call-a", "a.txt");
    let stop = f.hook("claude-code", f.captured("stop-failure", ALICE));
    assert_eq!(stop.coverage, "stopped", "{}", stop.detail);
    assert!(stop.detail.contains("model_not_found"), "{}", stop.detail);
    assert!(f.events().iter().any(|event| matches!(event,
        Event::SessionStopped { failure: Some(failure), released, .. }
            if failure == "model_not_found" && released.len() == 1)));
    let log = serde_json::to_string(&f.events()).unwrap();
    assert!(!log.contains("issue with the selected model"), "{log}");

    let mut odd = f.captured("stop-failure", ALICE);
    odd["error"] = json!("Some Free Text: 429");
    assert_eq!(f.hook("claude-code", odd).coverage, "stopped");
    assert!(f.events().iter().any(|event| matches!(event,
        Event::SessionStopped { failure: Some(failure), .. } if failure == "unknown")));
}

#[test]
fn a_stop_from_a_session_the_coordinator_never_saw_does_nothing() {
    let f = World::in_a_plain_directory();
    let stop = f.hook("claude-code", f.captured("stop", BOB));
    assert_eq!(stop.coverage, "no_session", "{}", stop.detail);
    assert!(stop.stdout.is_empty());
    assert!(!f.state().sessions().contains_key(&claude(BOB)));
}

#[test]
fn a_tool_batch_is_recorded_and_carries_news_that_arrived_during_it() {
    let f = World::in_a_plain_directory();
    let start = json!({"session_id": ALICE, "cwd": f.work(), "hook_event_name": "SessionStart",
                       "source": "startup", "transcript_path": "/dev/null"});
    f.hook("claude-code", start);
    f.claude_tool(BOB, None, "PreToolUse", "bob-1", "src/lib.rs");
    fs::write(f.work().join("src/lib.rs"), "fn greet() -> u8 { 1 }\n").unwrap();
    assert_eq!(
        f.claude_tool(BOB, None, "PostToolUse", "bob-1", "src/lib.rs")
            .coverage,
        "observed"
    );
    let batch = f.hook("claude-code", f.captured("post-tool-batch-edit", ALICE));
    assert_eq!(batch.coverage, "batch_briefed", "{}", batch.detail);
    let context = batch.context().expect("a briefing");
    assert_eq!(batch.event_name().as_deref(), Some("PostToolBatch"));
    assert!(context.contains("src/lib.rs"), "{context}");
    let edit =
        langspan::hook::identities_for("claude-code", ALICE, "toolu_01E2qxxgrdkPhuHHkCeKZzQn");
    assert!(f.events().iter().any(|event| matches!(event,
        Event::ToolBatchObserved { session_id, operation_ids, calls: 1, .. }
            if *session_id == claude(ALICE) && *operation_ids == [edit.operation_id.clone()])));

    let again = f.hook("claude-code", f.captured("post-tool-batch-reads", ALICE));
    assert_eq!(again.coverage, "batch_recorded", "{}", again.detail);
    assert!(again.stdout.is_empty());
}

#[test]
fn a_subagent_tool_batch_is_the_subagents_own() {
    let f = World::in_a_plain_directory();
    let batch = f.hook("claude-code", f.captured("post-tool-batch-subagent", ALICE));
    assert_eq!(batch.coverage, "batch_recorded", "{}", batch.detail);
    let subagent = format!("{}.{CAPTURED_AGENT}", claude(ALICE));
    let state = f.state();
    assert_eq!(
        state.sessions()[&subagent].parent.as_deref(),
        Some(claude(ALICE).as_str())
    );
    assert!(f.events().iter().any(|event| matches!(event,
        Event::ToolBatchObserved { session_id, .. } if *session_id == subagent)));
}

#[test]
fn a_codex_stop_releases_the_turns_admissions_and_session_end_ends_it() {
    let f = World::in_a_plain_directory();
    assert_eq!(f.codex_replay(1..=5).coverage, "admitted");
    assert_eq!(
        f.leases(CODEX_A),
        [(vec!["notes.txt".to_owned()], LeaseStatus::Active)]
    );
    assert_eq!(
        f.claude_tool(BOB, None, "PreToolUse", "bob-1", "notes.txt")
            .coverage,
        "denied",
        "the open admission still holds the file"
    );
    let stop = f.hook("codex", f.codex_captured(6));
    assert_eq!(stop.coverage, "stopped", "{}", stop.detail);
    assert!(stop.detail.contains("1 open admission"), "{}", stop.detail);
    assert!(stop.stdout.is_empty(), "{}", stop.stdout);
    assert_eq!(
        f.leases(CODEX_A),
        [(vec!["notes.txt".to_owned()], LeaseStatus::Completed)]
    );
    assert!(f.events().iter().any(|event| matches!(event,
        Event::SessionStopped { session_id, released, failure: None, .. }
            if session_id == CODEX_A && released.len() == 1)));
    assert_eq!(
        f.claude_tool(BOB, None, "PreToolUse", "bob-2", "notes.txt")
            .coverage,
        "admitted"
    );
    let end = f.hook("codex", f.codex_captured(7));
    assert_eq!(end.coverage, "session_ended", "{}", end.detail);
    assert!(end.stdout.is_empty(), "{}", end.stdout);
    assert!(f.state().activity()[CODEX_A].ended);
    assert_eq!(f.codex_replay(8..=8).coverage, "briefed");
    assert!(!f.state().activity()[CODEX_A].ended);

    let nameless = json!({"session_id": ALICE, "cwd": f.work(), "turn_id": "t",
                          "hook_event_name": "SubagentStop"});
    assert_eq!(f.hook("codex", nameless).coverage, "unsupported");
}

#[test]
fn codex_subagents_are_sessions_of_their_own_below_the_one_that_started_them() {
    let cart = "TAX = 0.2\n\n\ndef total(prices):\n    subtotal = sum(prices)\n    return round(subtotal * (1 + TAX), 2)\n";
    let f = World::files("ls-turn-sub", &[("cart.py", cart)]);
    let f = f.committed().started(&[]);
    let captured = |number: usize| -> Value {
        let line = include_str!("../../fixtures/codex-0.174.0-subagents.jsonl")
            .lines()
            .nth(number - 1)
            .unwrap()
            .replace("/work/demo", f.work().to_str().unwrap());
        serde_json::from_str(&line).unwrap()
    };
    let with = |number: usize, input: &Value| {
        let mut event = captured(number);
        event["tool_input"] = input.clone();
        f.hook("codex", event)
    };
    let parent = CODEX_A.to_owned();
    let (one, two) = (
        format!("{parent}.00000000-0000-7000-8000-00000000000b"),
        format!("{parent}.00000000-0000-7000-8000-00000000000c"),
    );

    for number in 1..=6 {
        let run = f.hook("codex", captured(number));
        assert_ne!(run.coverage, "unsupported", "event {number}: {run:?}");
    }
    let docstring = captured(7)["tool_input"].clone();
    let first = f.hook("codex", captured(7));
    assert_eq!(first.coverage, "admitted", "{}", first.detail);
    let second = with(9, &docstring);
    assert_eq!(second.coverage, "denied", "{}", second.detail);
    assert!(second.stdout.contains("00000000000b"), "{}", second.stdout);
    let peer = f.claude_tool(BOB, None, "PreToolUse", "call-b", "cart.py");
    assert_eq!(peer.coverage, "denied", "{peer:?}");
    assert!(peer.stdout.contains(&one), "{peer:?}");
    for (own, held) in [(&one, 1), (&two, 0), (&parent, 0)] {
        assert_eq!(f.leases(own).len(), held, "{own}");
    }
    let sessions = f.state().sessions().clone();
    for own in [&one, &two] {
        assert_eq!(sessions[own].parent.as_deref(), Some(CODEX_A));
    }

    let made = |number: usize| {
        let mut event = captured(number);
        event["tool_use_id"] = json!("call-made");
        event["tool_input"] = json!({"command": "printf 'made\\n' > made.txt"});
        f.hook("codex", event)
    };
    assert_eq!(made(5).coverage, "admitted");
    fs::write(f.work().join("made.txt"), "made\n").unwrap();
    assert_eq!(made(6).coverage, "shell_observed");
    let wrote: Vec<_> = f
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::OperationObserved { observation } if observation.paths == ["made.txt"] => {
                Some(observation.session_id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(wrote, std::slice::from_ref(&two));

    let stop = f.hook("codex", captured(11));
    assert_eq!(stop.coverage, "subagent_ended", "{}", stop.detail);
    assert!(stop.stdout.is_empty(), "{}", stop.stdout);
    let ended = |own: &String| f.state().activity().get(own).is_some_and(|a| a.ended);
    assert!(ended(&one) && !ended(&two) && !ended(&parent));
    let mut again = captured(9);
    again["tool_use_id"] = json!("call-again");
    let again = f.hook("codex", again);
    assert_eq!(again.coverage, "admitted", "{}", again.detail);
}

#[test]
fn a_codex_subagent_is_told_its_own_id_and_commits_only_its_own_file() {
    let f = World::files("ls-turn-told", &[("cart.py", CART)]);
    let f = f.committed().started(&[]);
    let work = f.work();
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid")] {
        support::git(&work, &["config", key, value]);
    }
    let host = CODEX_A.strip_prefix("codex.").unwrap();
    let event = |agent: &str, name: &str| {
        json!({"session_id": host, "agent_id": agent, "agent_type": "default",
            "turn_id": "t", "cwd": work, "hook_event_name": name})
    };
    let mut told = Vec::new();
    for (agent, file) in [("one", "one.py"), ("two", "two.py")] {
        let start = f.hook("codex", event(agent, "SubagentStart"));
        assert_eq!(start.event_name().as_deref(), Some("SubagentStart"));
        let said = start.context().expect("the subagent is told its ID");
        let own = said.lines().next().unwrap();
        let own = own.strip_prefix("Your LangSpan session ID is ").unwrap();
        told.push(own.strip_suffix('.').unwrap().to_owned());

        let patch = format!("*** Begin Patch\n*** Add File: {file}\n+x = 1\n*** End Patch");
        for name in ["PreToolUse", "PostToolUse"] {
            let mut event = event(agent, name);
            event["tool_name"] = json!("apply_patch");
            event["tool_use_id"] = json!(format!("call-{agent}"));
            event["tool_input"] = json!({"command": patch});
            if name == "PostToolUse" {
                fs::write(work.join(file), "x = 1\n").unwrap();
                let done = format!("Success. Updated the following files:\nA {file}\n");
                event["tool_response"] = json!(done);
            }
            let run = f.hook("codex", event);
            assert!(
                ["admitted", "observed"].contains(&&*run.coverage),
                "{run:?}"
            );
        }
    }
    assert_eq!(told, [format!("{CODEX_A}.one"), format!("{CODEX_A}.two")]);

    let root = work.to_str().unwrap();
    let parent = [
        "commit",
        "--mine",
        "--session",
        CODEX_A,
        "-m",
        "p",
        "--root",
        root,
    ];
    let (code, out, error) = f.cli(&parent);
    assert_eq!(code, 0, "nothing to commit: {out}{error}");
    for (own, file) in told.iter().zip(["one.py", "two.py"]) {
        assert!(out.contains(&format!("{file} is left out: {own}")), "{out}");
    }
    let (code, out, error) = f.cli(&[
        "commit",
        "--mine",
        "--session",
        &told[0],
        "-m",
        "one",
        "--root",
        root,
    ]);
    assert_eq!(code, 0, "{out}{error}");
    let left = support::git(&work, &["status", "--porcelain"]);
    assert_eq!(left.trim(), "?? two.py", "{out}");

    let stop = f.hook("codex", event("two", "SubagentStop"));
    assert_eq!(stop.coverage, "subagent_ended", "{stop:?}");
    let (code, out, error) = f.cli(&parent);
    assert_eq!(code, 0, "{out}{error}");
    assert_eq!(support::git(&work, &["status", "--porcelain"]), "", "{out}");
}

#[test]
fn a_codex_patch_that_failed_still_makes_its_next_attempt_compared() {
    let f = World::in_a_plain_directory();
    f.codex_replay(1..=4);
    let first = f.hook("codex", f.codex_captured(5));
    assert_eq!(first.coverage, "admitted");
    assert!(
        first.detail.contains("not compared for 1 file(s)"),
        "{}",
        first.detail
    );
    assert!(
        first.detail.contains("recorded as seen"),
        "{}",
        first.detail
    );
    assert!(f.events().iter().any(|event| matches!(event,
        Event::SourceObserved { origin: langspan_core::SourceOrigin::Snapshot, files, .. }
            if files.len() == 1 && files[0].path == "notes.txt"
                && serde_json::to_string(&files[0].state).unwrap().contains(REAL_FIRST_VERSION))));
    f.codex_replay(6..=7);

    f.capture_peer();
    f.codex_replay(8..=11);
    let stale = f.hook("codex", f.codex_captured(12));
    assert_eq!(stale.coverage, "denied_stale", "{}", stale.detail);
    assert!(
        stale.stdout.contains(&claude(CAPTURE_PEER)),
        "{}",
        stale.stdout
    );
    f.codex_replay(13..=14);
    let retry = f.hook("codex", f.codex_captured(15));
    assert_eq!(retry.coverage, "admitted", "{}", retry.detail);
    let refused: Vec<_> = f
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::WriteRefused {
                session_id,
                peer_session_id,
                input_digest,
                ..
            } => Some((session_id, peer_session_id, input_digest)),
            _ => None,
        })
        .collect();
    assert_eq!(
        refused,
        [(
            CODEX_A.to_owned(),
            Some(claude(CAPTURE_PEER)),
            Some(REAL_RETRIED_INPUT.to_owned())
        )],
        "refused once, naming the peer, for the input the real run had"
    );
    fs::write(f.work().join("notes.txt"), "alpha\ngamma\npeer\n").unwrap();
    assert_eq!(f.codex_replay(16..=16).coverage, "observed");
    let stop = f.codex_replay(17..=19);
    assert_eq!(stop.coverage, "stopped", "{}", stop.detail);
    assert!(
        f.leases(CODEX_A)
            .iter()
            .all(|(_, status)| *status == LeaseStatus::Completed)
    );
}

#[test]
fn a_new_codex_session_is_refused_a_held_file_and_its_stop_releases_nothing() {
    let f = World::in_a_plain_directory();
    f.codex_replay(1..=7);
    f.capture_holder();
    f.codex_replay(21..=24);
    let held = f.hook("codex", f.codex_captured(25));
    assert_eq!(held.coverage, "denied", "{}", held.detail);
    assert!(held.stdout.contains(CAPTURE_HOLDER), "{}", held.stdout);
    let stop = f.hook("codex", f.codex_captured(26));
    assert_eq!(stop.coverage, "stopped", "{}", stop.detail);
    assert!(f.events().iter().any(|event| matches!(event,
        Event::SessionStopped { session_id, released, .. }
            if session_id == CODEX_B && released.is_empty())));
    assert_eq!(
        f.leases(CAPTURE_HOLDER),
        [(vec!["notes.txt".to_owned()], LeaseStatus::Active)]
    );
    assert_eq!(f.codex_replay(27..=27).coverage, "session_ended");
}

/// The whole capture, replayed in order with the script's peer and holder
/// where the script ran them, coordinates exactly as the real run did.
#[test]
fn the_real_codex_capture_replays_to_the_real_runs_coordination() {
    let f = World::in_a_plain_directory();
    f.codex_replay(1..=7);
    f.capture_peer();
    f.codex_replay(8..=15);
    fs::write(f.work().join("notes.txt"), "alpha\ngamma\npeer\n").unwrap();
    f.codex_replay(16..=20);
    f.capture_holder();
    f.codex_replay(21..=27);

    let real = include_str!("../../docs/evidence/codex-turn-events/langspan-events.txt")
        .lines()
        .map(|line| serde_json::from_str(line.split_once(' ').unwrap().1).unwrap());
    let replayed = f
        .events()
        .into_iter()
        .map(|event| serde_json::to_value(event).unwrap());
    assert_eq!(coordination(replayed), coordination(real));
}

#[test]
fn a_claude_edit_of_an_unread_file_is_not_given_a_snapshot() {
    let f = World::in_a_plain_directory();
    let pre = f.hook(
        "claude-code",
        json!({
            "session_id": ALICE, "cwd": f.work(), "hook_event_name": "PreToolUse",
            "tool_name": "Write", "tool_use_id": "call-1",
            "tool_input": {"file_path": f.work().join("a.txt"), "content": "x\n"},
        }),
    );
    assert_eq!(pre.coverage, "denied_stale", "{}", pre.detail);
    assert!(!pre.detail.contains("recorded as seen"), "{}", pre.detail);
    assert!(!f.events().iter().any(|event| matches!(
        event,
        Event::SourceObserved {
            origin: langspan_core::SourceOrigin::Snapshot,
            ..
        }
    )));
}

#[test]
fn a_background_tasks_notification_ends_the_limit_and_keeps_the_task() {
    let f = World::in_a_plain_directory();
    let prompt = |text: &str| {
        let event = json!({"session_id": ALICE, "cwd": f.work(),
            "hook_event_name": "UserPromptSubmit", "prompt": text});
        f.hook("claude-code", event)
    };
    prompt("Fix the upload retry");
    let mut stop = f.captured("stop-failure", ALICE);
    stop["error"] = json!("rate_limit");
    f.hook("claude-code", stop);
    assert!(f.state().activity()[&claude(ALICE)].limited.is_some());
    prompt("<task-notification>\n<task-id>b1</task-id>\n</task-notification>");
    let state = f.state();
    let alice = &state.activity()[&claude(ALICE)];
    assert!(alice.limited.is_none(), "{alice:?}");
    assert_eq!(alice.summary.as_deref(), Some("Fix the upload retry"));
}

#[test]
fn a_rate_limit_stop_failure_is_told_to_a_peer_once_and_another_type_is_not() {
    let f = World::in_a_plain_directory();
    f.claude_tool(ALICE, None, "PreToolUse", "call-a", "a.txt");
    let intent = Request::new(
        "intent",
        Command::IntentSet {
            ttl_ms: None,
            session_id: claude(ALICE),
            paths: vec!["a.txt".into()],
            summary: "Rename upload fields".into(),
        },
    );
    client::call(&f.state_dir(), &intent).unwrap();
    let limited = |f: &World| {
        f.events()
            .iter()
            .filter(|event| matches!(event, Event::SessionLimited { .. }))
            .count()
    };
    let mut other = f.captured("stop-failure", ALICE);
    other["error"] = json!("server_error");
    f.hook("claude-code", other);
    assert_eq!(limited(&f), 0, "another error type records none");

    let mut stop = f.captured("stop-failure", ALICE);
    stop["error"] = json!("rate_limit");
    assert_eq!(f.hook("claude-code", stop).coverage, "stopped");
    assert_eq!(limited(&f), 1);
    let at_edit = f.claude_tool(BOB, None, "PreToolUse", "call-b", "a.txt");

    let prompt = |f: &World, session: &str| {
        let run = f.hook(
            "claude-code",
            json!({"session_id": session, "cwd": f.work(),
                   "hook_event_name": "UserPromptSubmit", "prompt": "continue"}),
        );
        format!("[{}: {}] {}", run.coverage, run.detail, run.stdout)
    };
    let told = format!("{} {}", at_edit.stdout, prompt(&f, BOB));
    assert_eq!(told.matches("stopped on a rate limit").count(), 1, "{told}");
    assert!(
        !prompt(&f, BOB).contains("stopped on a rate limit"),
        "told once"
    );
    prompt(&f, ALICE);
    let state = f.state();
    assert!(state.activity().values().all(|a| a.limited.is_none()));
    assert!(
        state.intents().contains_key(&claude(ALICE)),
        "the intent stays set"
    );
}

#[test]
fn a_call_of_a_tool_that_changes_files_is_told_each_time_it_cannot_be_read() {
    let f = World::in_a_plain_directory();
    let (state, work) = (f.state_dir(), f.work());
    let claude = ["Edit", "Write", "MultiEdit", "NotebookEdit", "Bash"];
    let grok = ["search_replace", "write", "run_terminal_command"];
    for (vendor, extra, tools) in [
        ("claude-code", &[][..], &claude[..]),
        ("claude-code", &["--caller", "grok"], &grok),
        ("codex", &[], &["apply_patch", "Bash"]),
    ] {
        for (tool, time) in tools.iter().flat_map(|tool| [(tool, 1), (tool, 2)]) {
            let event = json!({"session_id": "s1", "hook_event_name": "PreToolUse", "cwd": work,
                "tool_name": tool, "tool_use_id": f.call_id(), "tool_input": {}});
            let run = support::hook_run(&state, vendor, "work", &work, extra, &event);
            let says = format!("LangSpan could not read this {tool} call");
            assert!(
                run.stdout.contains(&says),
                "{vendor} {tool} {time}: {run:?}"
            );
        }
    }
}

#[test]
fn a_tool_langspan_does_not_know_is_told_once_a_session_and_counted() {
    let f = World::in_a_plain_directory();
    let (state, work) = (f.state_dir(), f.work());
    let says = "LangSpan could not read this rewrite_all call, so this change was not checked: read the file again before you write it.";
    let calls = |vendor: &str, extra: &[&str], session: &str| {
        let event = json!({"session_id": session, "hook_event_name": "PreToolUse", "cwd": work,
            "tool_name": "rewrite_all", "tool_use_id": f.call_id(), "tool_input": {}});
        let run = support::hook_run(&state, vendor, "work", &work, extra, &event);
        assert_eq!(run.coverage, "unknown_tool", "{run:?}");
        assert_eq!(run.decision(), None, "{run:?}");
        run.stdout.matches(says).count()
    };
    for (vendor, extra, own) in [
        ("claude-code", &[][..], "c1"),
        ("claude-code", &["--caller", "grok"], "g1"),
        ("codex", &[], "x1"),
    ] {
        assert_eq!(calls(vendor, extra, own), 1, "{vendor} {extra:?}");
        assert_eq!(calls(vendor, extra, own), 0, "{vendor}: once a session");
    }
    let event = json!({"conversationId": "a1", "stepIdx": 1, "workspacePaths": [work],
        "toolCall": {"name": "rewrite_all", "args": {}}});
    let args = ["--event", "PreToolUse"];
    let run = support::hook_run(&state, "antigravity", "work", &work, &args, &event);
    assert_eq!(run.stdout, r#"{"decision":"allow"}"#, "{run:?}");
    let (_, counted) = langspan::hook::unknown_tool::finding(&state).unwrap();
    assert!(
        counted.contains("rewrite_all") && counted.contains(" 4 in the last day"),
        "{counted}"
    );

    let day = std::time::Duration::from_secs(25 * 3600);
    for mark in fs::read_dir(state.join("unknown-tools")).unwrap() {
        let mark = fs::File::open(mark.unwrap().path()).unwrap();
        mark.set_modified(std::time::SystemTime::now() - day)
            .unwrap();
    }
    assert_eq!(langspan::hook::unknown_tool::finding(&state), None);
}

#[test]
fn a_read_that_names_no_file_is_not_called_a_change() {
    let f = World::in_a_plain_directory();
    let read = json!({"session_id": ALICE, "hook_event_name": "PostToolUse", "cwd": f.work(),
        "tool_name": "Read", "tool_use_id": "r1", "tool_input": {}});
    let read = f.hook("claude-code", read);
    assert_eq!((&*read.coverage, &*read.stdout), ("unsupported", ""));
    let step = json!({"conversationId": "a1", "stepIdx": 1, "workspacePaths": [f.work()],
        "toolCall": {"name": "view_file", "args": {}}});
    let args = ["--event", "PostToolUse"];
    let state = f.state_dir();
    let step = support::hook_run(&state, "antigravity", "work", &f.work(), &args, &step);
    assert_eq!(step.coverage, "unsupported", "{step:?}");
}
