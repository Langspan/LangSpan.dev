//! Worked examples (issue #48): which finished task leaves one, and which
//! prompt is offered it, and what their events keep. Pure rules over
//! constructed records and event logs.

use std::collections::BTreeSet;

use langspan_core::{
    Asking, BRIEF_HORIZON_MS, CheckRecord, CheckResult, Command, EXAMPLE_DEFINITIONS,
    EXAMPLE_EXPIRY_MS, Event, Example, ExampleDefinition, ExampleFound, FinishedTask,
    FoundDefinitions, MAX_EXAMPLES, NoExample, Outcome, State, ToolResult, Workspace, WorkspaceId,
    apply, decide, example_sessions, is_test_path, keep_example, listed_examples, offer_example,
    record_example,
};

const WALL: u64 = 1_800_000_000_000;

fn def(name: &str, path: &str, signature: &str) -> ExampleDefinition {
    ExampleDefinition {
        name: name.into(),
        path: path.into(),
        signature: signature.into(),
    }
}

/// `check run tests`, passed, started at 1000 and recorded at 1500.
fn check(result: CheckResult) -> CheckRecord {
    CheckRecord {
        check_id: "check-1".into(),
        workspace_id: "ws".into(),
        name: "tests".into(),
        command: "cargo test".into(),
        tree_oid: "a".repeat(40),
        head_oid: None,
        inputs: Vec::new(),
        result,
        duration_ms: 500,
        recorded_ms: 1500,
        generation: 1,
        changed_since: false,
        symbol_findings: None,
    }
}

fn files() -> Vec<String> {
    ["src/api/invoices.rs", "src/api/mod.rs", "tests/invoices.rs"]
        .map(String::from)
        .to_vec()
}

fn task<'a>(files: &'a [String], last_write_ms: u64) -> FinishedTask<'a> {
    FinishedTask {
        session_id: "claude-code.alice",
        workspace_id: "ws",
        generation: 1,
        task: Some("Add the invoices endpoint"),
        last_write_ms,
        files,
    }
}

fn found() -> FoundDefinitions {
    FoundDefinitions {
        added: vec![
            def(
                "list_invoices",
                "src/api/invoices.rs",
                "pub fn list_invoices(req: &Request) -> Json",
            ),
            def(
                "invoice_fixture",
                "tests/invoices.rs",
                "fn invoice_fixture()",
            ),
        ],
        used: vec![
            def(
                "paginate",
                "src/api/page.rs",
                "pub fn paginate<T>(items: Vec<T>) -> Page<T>",
            ),
            def(
                "require_role",
                "src/auth.rs",
                "pub fn require_role(req: &Request, role: Role)",
            ),
            // Its own definition, called from another: not a helper it used.
            def(
                "list_invoices",
                "src/api/invoices.rs",
                "pub fn list_invoices(req: &Request) -> Json",
            ),
        ],
    }
}

fn invoices_example() -> Example {
    let files = files();
    record_example(
        &task(&files, 900),
        &check(CheckResult::Passed {}),
        found(),
        "example-1".into(),
        WALL,
    )
    .unwrap()
}

#[test]
fn a_passing_check_after_the_last_write_leaves_one_example_naming_the_helpers() {
    let example = invoices_example();
    assert_eq!(example.session_id, "claude-code.alice");
    assert_eq!(example.task, "Add the invoices endpoint");
    assert_eq!(example.check_name, "tests");
    assert_eq!(example.files, files());
    // The test file's helper is not what the task added.
    let names = |defs: &[ExampleDefinition]| -> Vec<String> {
        defs.iter().map(|d| d.name.clone()).collect()
    };
    assert_eq!(names(&example.added), ["list_invoices"]);
    assert_eq!(names(&example.used), ["paginate", "require_role"]);
    assert_eq!(example.offered_wall_ms, WALL);
}

#[test]
fn a_failed_or_inconclusive_check_leaves_no_example() {
    let files = files();
    for result in [
        CheckResult::Failed { exit_code: 101 },
        CheckResult::Inconclusive {},
    ] {
        let made = record_example(
            &task(&files, 900),
            &check(result),
            found(),
            "e".into(),
            WALL,
        );
        assert_eq!(made, Err(NoExample::NotPassed));
    }
}

#[test]
fn a_check_whose_tree_may_predate_the_last_write_leaves_no_example() {
    let files = files();
    let passed = check(CheckResult::Passed {});
    // The command started at 1000; a write at 1001 may not be in its tree.
    let late = record_example(&task(&files, 1001), &passed, found(), "e".into(), WALL);
    assert_eq!(late, Err(NoExample::NotAfterLastWrite));
    let at_start = record_example(&task(&files, 1000), &passed, found(), "e".into(), WALL);
    assert!(at_start.is_ok());
    let changed = CheckRecord {
        changed_since: true,
        ..passed.clone()
    };
    let made = record_example(&task(&files, 900), &changed, found(), "e".into(), WALL);
    assert_eq!(made, Err(NoExample::NotAfterLastWrite));
    // Another generation's clock is not comparable.
    let earlier = CheckRecord {
        generation: 2,
        ..passed.clone()
    };
    let made = record_example(&task(&files, 900), &earlier, found(), "e".into(), WALL);
    assert_eq!(made, Err(NoExample::NotAfterLastWrite));
    let named = CheckRecord {
        inputs: vec!["src/api/invoices.rs".into()],
        ..passed
    };
    let made = record_example(&task(&files, 900), &named, found(), "e".into(), WALL);
    assert_eq!(made, Err(NoExample::NotWorkingTree));
}

#[test]
fn no_task_line_test_files_alone_or_nothing_added_leave_no_example() {
    let files = files();
    let passed = check(CheckResult::Passed {});
    for line in [None, Some("  ")] {
        // `--prompt-summary off` keeps no task line.
        let off = FinishedTask {
            task: line,
            ..task(&files, 900)
        };
        let made = record_example(&off, &passed, found(), "e".into(), WALL);
        assert_eq!(made, Err(NoExample::NoTask));
    }
    let tests_only = vec!["tests/invoices.rs".to_string()];
    let made = record_example(&task(&tests_only, 900), &passed, found(), "e".into(), WALL);
    assert_eq!(made, Err(NoExample::OnlyTests));
    let bodies_only = FoundDefinitions {
        added: vec![def(
            "invoice_fixture",
            "tests/invoices.rs",
            "fn invoice_fixture()",
        )],
        used: found().used,
    };
    let made = record_example(&task(&files, 900), &passed, bodies_only, "e".into(), WALL);
    assert_eq!(made, Err(NoExample::NothingAdded));
    let other = CheckRecord {
        workspace_id: "elsewhere".into(),
        ..passed
    };
    let made = record_example(&task(&files, 900), &other, found(), "e".into(), WALL);
    assert_eq!(made, Err(NoExample::OtherWorkspace));
}

#[test]
fn an_example_keeps_a_bounded_number_of_definitions() {
    let files = files();
    let many = FoundDefinitions {
        added: (0..20)
            .map(|n| def(&format!("f{n:02}"), "src/a.rs", "pub fn f()"))
            .collect(),
        used: (0..20)
            .map(|n| def(&format!("g{n:02}"), "src/b.rs", "pub fn g()"))
            .collect(),
    };
    let passed = check(CheckResult::Passed {});
    let example = record_example(&task(&files, 900), &passed, many, "e".into(), WALL).unwrap();
    assert_eq!(example.added.len(), EXAMPLE_DEFINITIONS);
    assert_eq!(example.used.len(), EXAMPLE_DEFINITIONS);
    assert_eq!(example.added.first().map(|d| d.name.as_str()), Some("f00"));
}

#[test]
fn a_workspace_keeps_one_example_per_session_and_at_most_the_bound() {
    let mut kept = Vec::new();
    for n in 0..MAX_EXAMPLES as u64 + 3 {
        keep_example(
            &mut kept,
            Example {
                example_id: format!("e{n}"),
                session_id: format!("s{n}"),
                offered_wall_ms: WALL + n,
                ..invoices_example()
            },
        );
    }
    assert_eq!(kept.len(), MAX_EXAMPLES);
    // The three offered least recently went.
    assert!(
        !kept
            .iter()
            .any(|e| ["e0", "e1", "e2"].contains(&e.example_id.as_str()))
    );
    keep_example(
        &mut kept,
        Example {
            example_id: "again".into(),
            session_id: "s5".into(),
            ..invoices_example()
        },
    );
    assert_eq!(kept.len(), MAX_EXAMPLES);
    let of_s5: Vec<&str> = kept
        .iter()
        .filter(|e| e.session_id == "s5")
        .map(|e| e.example_id.as_str())
        .collect();
    assert_eq!(of_s5, ["again"]);
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Bob's prompt: "Add list_orders to src/api/orders.rs; paginate it".
struct Prompt {
    names: BTreeSet<String>,
    files: BTreeSet<String>,
    peer_editing: BTreeSet<String>,
    offered: BTreeSet<String>,
}

impl Prompt {
    fn orders() -> Self {
        Prompt {
            names: set(&["list_orders", "paginate"]),
            files: set(&["src/api/orders.rs"]),
            peer_editing: BTreeSet::new(),
            offered: BTreeSet::new(),
        }
    }

    fn asking(&self, wall_ms: u64) -> Asking<'_> {
        Asking {
            session_id: "claude-code.bob",
            names: &self.names,
            files: &self.files,
            peer_editing: &self.peer_editing,
            offered: &self.offered,
            wall_ms,
        }
    }
}

#[test]
fn a_prompt_naming_a_used_helper_in_the_same_module_is_offered_the_example_once() {
    let examples = vec![invoices_example()];
    let mut prompt = Prompt::orders();
    let offered = offer_example(&examples, &prompt.asking(WALL + 1), |_| true);
    assert_eq!(offered.map(|e| e.example_id.as_str()), Some("example-1"));
    // The caller records the offer; the same session is not offered it again.
    prompt.offered.insert("example-1".into());
    assert!(offer_example(&examples, &prompt.asking(WALL + 2), |_| true).is_none());
}

#[test]
fn an_example_needs_a_shared_name_and_a_shared_directory() {
    let examples = vec![invoices_example()];
    let mut elsewhere = Prompt::orders();
    elsewhere.files = set(&["src/billing/orders.rs"]);
    assert!(offer_example(&examples, &elsewhere.asking(WALL), |_| true).is_none());
    let mut unrelated = Prompt::orders();
    unrelated.names = set(&["list_orders"]);
    assert!(offer_example(&examples, &unrelated.asking(WALL), |_| true).is_none());
    // A name it added counts as much as one it used.
    let mut added = Prompt::orders();
    added.names = set(&["list_invoices"]);
    assert!(offer_example(&examples, &added.asking(WALL), |_| true).is_some());
}

#[test]
fn an_example_whose_helper_changed_or_went_is_not_offered() {
    let examples = vec![invoices_example()];
    let prompt = Prompt::orders();
    let offered = offer_example(&examples, &prompt.asking(WALL), |helper| {
        helper.name != "require_role"
    });
    assert!(offered.is_none());
}

#[test]
fn a_live_peer_on_the_same_files_wins_over_the_example() {
    let examples = vec![invoices_example()];
    for path in ["src/api/mod.rs", "src/api/orders.rs"] {
        let mut prompt = Prompt::orders();
        prompt.peer_editing = set(&[path]);
        assert!(offer_example(&examples, &prompt.asking(WALL), |_| true).is_none());
    }
}

#[test]
fn an_example_expires_unoffered_and_is_not_offered_to_its_own_session() {
    let examples = vec![invoices_example()];
    let prompt = Prompt::orders();
    let expired = WALL + EXAMPLE_EXPIRY_MS;
    assert!(offer_example(&examples, &prompt.asking(expired), |_| true).is_none());
    assert!(offer_example(&examples, &prompt.asking(expired - 1), |_| true).is_some());
    let own = Asking {
        session_id: "claude-code.alice",
        ..prompt.asking(WALL)
    };
    assert!(offer_example(&examples, &own, |_| true).is_none());
}

#[test]
fn the_most_recently_recorded_fitting_example_is_offered() {
    let older = invoices_example();
    let newer = Example {
        example_id: "example-2".into(),
        session_id: "codex.carol".into(),
        recorded_wall_ms: WALL + 10,
        ..invoices_example()
    };
    let examples = vec![newer, older];
    let prompt = Prompt::orders();
    let offered = offer_example(&examples, &prompt.asking(WALL + 20), |_| true);
    assert_eq!(offered.map(|e| e.example_id.as_str()), Some("example-2"));
}

#[test]
fn test_files_are_known_by_their_path() {
    for path in [
        "tests/invoices.rs",
        "crates/core/tests/a.rs",
        "pkg/api/handler_test.go",
        "test_api.py",
        "app/api_test.py",
        "web/src/__tests__/a.tsx",
        "web/src/api.test.ts",
        "web/src/api.spec.js",
        "src/main/java/ApiTest.java",
        "Api.Tests/InvoiceTests.cs",
    ] {
        assert!(is_test_path(path), "{path}");
    }
    for path in [
        "src/api/invoices.rs",
        "src/testing.rs",
        "src/contest/a.rs",
        "latest.py",
    ] {
        assert!(!is_test_path(path), "{path}");
    }
}

/// The state a log of `events` folds to, after registering workspace "ws".
fn fold(events: &[Event]) -> Result<State, String> {
    let mut state = State::default();
    let registered = Event::WorkspaceRegistered {
        workspace: Workspace {
            workspace_id: "ws".into(),
            root: "/repos/ws".into(),
            verified_overlaps: Vec::new(),
        },
    };
    for event in std::iter::once(&registered).chain(events) {
        apply(&mut state, event).map_err(|e| e.to_string())?;
    }
    Ok(state)
}

fn ws() -> WorkspaceId {
    "ws".into()
}

fn offered(state: &State, session_id: &str) -> BTreeSet<String> {
    state.examples_offered(&ws(), &session_id.into())
}

fn recorded(example: Example) -> Event {
    Event::ExampleRecorded { example }
}

fn shown(example_id: &str, session_id: &str, wall_ms: u64) -> Event {
    Event::ExampleShown {
        workspace_id: "ws".into(),
        example_id: example_id.into(),
        session_id: session_id.into(),
        wall_ms,
    }
}

#[test]
fn a_recorded_example_is_kept_and_an_offer_is_remembered_per_session() {
    let state = fold(&[
        recorded(invoices_example()),
        shown("example-1", "codex.bob", WALL + 60_000),
    ])
    .unwrap();
    let kept = state.examples(&ws());
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].offered_wall_ms, WALL + 60_000);
    assert_eq!(offered(&state, "codex.bob"), set(&["example-1"]));
    assert!(offered(&state, "codex.carol").is_empty());
    assert!(state.examples(&"other".into()).is_empty());
}

#[test]
fn a_retired_example_is_kept_no_more_and_its_offers_go_with_it() {
    let retired = Event::ExampleRetired {
        workspace_id: "ws".into(),
        example_id: "example-1".into(),
    };
    let state = fold(&[
        recorded(invoices_example()),
        shown("example-1", "codex.bob", WALL + 60_000),
        retired.clone(),
        // Shown or retired again after it went: nothing to change.
        shown("example-1", "codex.bob", WALL + 120_000),
        retired,
    ])
    .unwrap();
    assert!(state.examples(&ws()).is_empty());
    assert!(offered(&state, "codex.bob").is_empty());
}

#[test]
fn a_sessions_new_example_replaces_its_last_and_starts_unoffered() {
    let state = fold(&[
        recorded(invoices_example()),
        shown("example-1", "codex.bob", WALL + 60_000),
        recorded(Example {
            example_id: "example-2".into(),
            ..invoices_example()
        }),
    ])
    .unwrap();
    let ids: Vec<&str> = state
        .examples(&ws())
        .iter()
        .map(|e| e.example_id.as_str())
        .collect();
    assert_eq!(ids, ["example-2"]);
    assert!(offered(&state, "codex.bob").is_empty());
}

#[test]
fn an_example_past_its_bounds_or_of_an_unknown_workspace_is_refused() {
    let mut cases = vec![
        Example {
            added: Vec::new(),
            ..invoices_example()
        },
        Example {
            example_id: String::new(),
            ..invoices_example()
        },
        Example {
            workspace_id: "nowhere".into(),
            ..invoices_example()
        },
    ];
    let mut wide = invoices_example();
    wide.files = (0..9).map(|n| format!("src/f{n}.rs")).collect();
    cases.push(wide);
    let mut many = invoices_example();
    many.used = (0..EXAMPLE_DEFINITIONS + 1)
        .map(|n| def(&format!("h{n}"), "src/h.rs", "fn h()"))
        .collect();
    cases.push(many);
    for example in cases {
        assert!(fold(&[recorded(example.clone())]).is_err(), "{example:?}");
    }
    // Another session's example may not take a kept example's ID.
    let taken = Example {
        session_id: "codex.bob".into(),
        ..invoices_example()
    };
    let error = fold(&[recorded(invoices_example()), recorded(taken)]).unwrap_err();
    assert!(error.contains("another session"), "{error}");
}

#[test]
fn a_session_offered_an_example_is_remembered_once_and_the_earliest_go_past_the_bound() {
    let mut events = vec![recorded(invoices_example())];
    events.push(shown("example-1", "s0", WALL + 1));
    for n in 0..64 {
        events.push(shown("example-1", &format!("s{n}"), WALL + 2));
    }
    let state = fold(&events).unwrap();
    assert!(!offered(&state, "s0").is_empty());
    events.push(shown("example-1", "s64", WALL + 3));
    let state = fold(&events).unwrap();
    assert!(offered(&state, "s0").is_empty());
    assert!(!offered(&state, "s1").is_empty());
    assert!(!offered(&state, "s64").is_empty());
    // An earlier offer's time never winds the example's back.
    let mut later = events.clone();
    later.push(shown("example-1", "s9", WALL));
    assert_eq!(
        fold(&later).unwrap().examples(&ws())[0].offered_wall_ms,
        WALL + 3
    );
}

// ---------------------------------------------------------------------------
// Recording at a passing check, through `decide`
// ---------------------------------------------------------------------------

fn run(state: &mut State, id: &str, command: Command, now: u64) -> Outcome {
    let before = state.clone();
    let decision = decide(state, &command, id, now);
    assert_eq!(*state, before, "decisions stay pure");
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    decision.outcome
}

/// Workspace "ws" with alice, who was asked to add the invoices endpoint
/// and wrote `files` at 900, and bob, who wrote nothing.
fn working(files: &[&str]) -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    let register = Command::WorkspaceRegister {
        workspace_id: "ws".into(),
        root: "/repos/ws".into(),
    };
    run(&mut state, "w", register, 0);
    for session in ["claude-code.alice", "codex.bob"] {
        let register = Command::SessionRegister {
            session_id: session.into(),
            workspace_id: "ws".into(),
            parent: None,
            headless: false,
        };
        run(&mut state, &format!("s-{session}"), register, 0);
    }
    let prompt = Command::SessionPrompt {
        session_id: "claude-code.alice".into(),
        summary: "Add the invoices endpoint".into(),
        line_digests: Vec::new(),
    };
    run(&mut state, "p", prompt, 100);
    let edit = Command::Observe {
        session_id: "claude-code.alice".into(),
        operation_id: "op-1".into(),
        source: "test".into(),
        tool: "Edit".into(),
        paths: files.iter().map(|path| path.to_string()).collect(),
        result: ToolResult::Succeeded,
        lease_id: None,
    };
    run(&mut state, "o", edit, 900);
    state
}

/// `check run tests` of the working tree, `duration_ms` long, prepared
/// with what the index found for alice.
fn prepared(result: CheckResult, duration_ms: u64) -> Command {
    Command::RecordCheckPrepared {
        check: Box::new(Command::RecordCheck {
            workspace_id: "ws".into(),
            name: "tests".into(),
            command: "cargo test".into(),
            tree_oid: "a".repeat(40),
            head_oid: None,
            inputs: Vec::new(),
            result,
            duration_ms,
            report: None,
            tests: None,
            rerun: None,
            writes_before: None,
            command_id: None,
            symbol_findings: None,
        }),
        examples: vec![ExampleFound {
            session_id: "claude-code.alice".into(),
            example_id: "example-1".into(),
            found: found(),
        }],
        wall_ms: WALL,
    }
}

const ALICE_FILES: [&str; 2] = ["src/api/invoices.rs", "tests/invoices.rs"];

#[test]
fn the_sessions_a_check_looks_up_wrote_outside_tests_and_have_a_task_line() {
    let state = working(&ALICE_FILES);
    let sessions = example_sessions(&state, &ws());
    assert_eq!(sessions.len(), 1, "bob wrote nothing: {sessions:?}");
    assert_eq!(sessions[0].session_id, "claude-code.alice");
    assert_eq!(sessions[0].files.len(), 2);
    assert!(example_sessions(&state, &"other".into()).is_empty());
    // Test files only: nothing to look up.
    assert!(example_sessions(&working(&["tests/invoices.rs"]), &ws()).is_empty());
}

#[test]
fn a_passing_check_after_the_last_write_records_the_example_with_the_check() {
    let mut state = working(&ALICE_FILES);
    let outcome = run(
        &mut state,
        "check-1",
        prepared(CheckResult::Passed {}, 500),
        1500,
    );
    assert!(
        matches!(outcome, Outcome::CheckRecorded { .. }),
        "{outcome:?}"
    );
    let kept = state.examples(&ws());
    assert_eq!(kept.len(), 1);
    let example = &kept[0];
    assert_eq!(example.example_id, "example-1");
    assert_eq!(example.check_name, "tests");
    assert_eq!(example.task, "Add the invoices endpoint");
    let added: Vec<&str> = example.added.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(added, ["list_invoices"]);
    let used: Vec<&str> = example.used.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(used, ["paginate", "require_role"]);
    assert_eq!(example.recorded_wall_ms, WALL);
}

#[test]
fn a_failed_check_or_one_begun_before_the_last_write_records_no_example() {
    for (result, duration_ms) in [
        (CheckResult::Failed { exit_code: 1 }, 500),
        (CheckResult::Inconclusive {}, 500),
        // Recorded at 1500 after 700 ms: its tree was taken at 800.
        (CheckResult::Passed {}, 700),
    ] {
        let mut state = working(&ALICE_FILES);
        let outcome = run(
            &mut state,
            "check-1",
            prepared(result.clone(), duration_ms),
            1500,
        );
        assert!(
            matches!(outcome, Outcome::CheckRecorded { .. }),
            "{outcome:?}"
        );
        assert!(state.examples(&ws()).is_empty(), "{result:?} {duration_ms}");
    }
}

#[test]
fn only_the_first_passing_check_after_the_last_write_records_it() {
    let mut state = working(&ALICE_FILES);
    run(
        &mut state,
        "check-1",
        prepared(CheckResult::Passed {}, 500),
        1500,
    );
    let mut again = prepared(CheckResult::Passed {}, 500);
    if let Command::RecordCheckPrepared { examples, .. } = &mut again {
        examples[0].example_id = "example-2".into();
    }
    run(&mut state, "check-2", again, 2500);
    let ids: Vec<&str> = state
        .examples(&ws())
        .iter()
        .map(|e| e.example_id.as_str())
        .collect();
    assert_eq!(ids, ["example-1"]);
}

#[test]
fn a_session_without_a_task_line_records_no_example() {
    let mut state = working(&ALICE_FILES);
    let mut activity = state.activity()["claude-code.alice"].clone();
    activity.summary = None;
    langspan_core::StatusRecord::Activity {
        key: "claude-code.alice".into(),
        activity,
    }
    .apply(&mut state)
    .unwrap();
    run(
        &mut state,
        "check-1",
        prepared(CheckResult::Passed {}, 500),
        1500,
    );
    assert!(state.examples(&ws()).is_empty());
}

#[test]
fn a_prepared_check_holds_a_check_record() {
    let state = working(&ALICE_FILES);
    let wrong = Command::RecordCheckPrepared {
        check: Box::new(Command::Status),
        examples: Vec::new(),
        wall_ms: WALL,
    };
    let outcome = decide(&state, &wrong, "check-1", 1500).outcome;
    assert!(
        matches!(outcome, Outcome::Error { ref code, .. } if code == "invalid_command"),
        "{outcome:?}"
    );
}

// ---------------------------------------------------------------------------
// Listing, offering once and retiring
// ---------------------------------------------------------------------------

/// Alice's example recorded by a passing check.
fn recorded_state() -> State {
    let mut state = working(&ALICE_FILES);
    run(
        &mut state,
        "check-1",
        prepared(CheckResult::Passed {}, 500),
        1500,
    );
    state
}

fn show(state: &mut State, id: &str, session: &str) -> bool {
    let command = Command::ShowExample {
        session_id: session.into(),
        example_id: "example-1".into(),
    };
    match run(state, id, command, 2000) {
        Outcome::ExampleShown { shown, .. } => shown,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_example_is_shown_once_per_session_and_listed_as_offered_to_it() {
    let mut state = recorded_state();
    assert!(show(&mut state, "show-1", "codex.bob"));
    assert!(!show(&mut state, "show-2", "codex.bob"), "once per session");
    let bob = "codex.bob".into();
    let listed = listed_examples(&state, &ws(), Some(&bob), (WALL, 2000), |_| Some(true)).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].offered && !listed[0].expired);
    assert_eq!(listed[0].fresh, Some(true));
    // Alice, live, edited its files at 900: for bob, her line wins.
    assert!(listed[0].peer_editing);
    let later = 900 + BRIEF_HORIZON_MS + 1;
    let quiet = listed_examples(&state, &ws(), Some(&bob), (WALL, later), |_| None).unwrap();
    assert!(!quiet[0].peer_editing);
    let alice = "claude-code.alice".into();
    let alice = listed_examples(&state, &ws(), Some(&alice), (WALL, 2000), |_| None).unwrap();
    assert!(!alice[0].offered && !alice[0].peer_editing);
    assert_eq!(alice[0].fresh, None);
    assert!(listed_examples(&state, &"nowhere".into(), None, (WALL, 2000), |_| None).is_err());
}

#[test]
fn an_example_unoffered_past_its_expiry_is_listed_expired() {
    let state = recorded_state();
    let later = WALL + EXAMPLE_EXPIRY_MS;
    let listed = listed_examples(&state, &ws(), None, (later, 2000), |_| Some(true)).unwrap();
    assert!(listed[0].expired);
}

#[test]
fn a_retired_example_is_listed_no_more_and_its_retirement_is_an_event() {
    let mut state = recorded_state();
    let retire = |id: &str| Command::RetireExample {
        workspace_id: "ws".into(),
        example_id: id.into(),
    };
    let decision = decide(&state, &retire("example-1"), "retire-1", 2000);
    assert_eq!(
        decision.events,
        [Event::ExampleRetired {
            workspace_id: "ws".into(),
            example_id: "example-1".into(),
        }]
    );
    run(&mut state, "retire-1", retire("example-1"), 2000);
    assert!(state.examples(&ws()).is_empty());
    let again = run(&mut state, "retire-2", retire("example-1"), 2100);
    assert!(
        matches!(again, Outcome::ExampleRetired { retired: false, .. }),
        "{again:?}"
    );
    // Shown after its retirement: nothing to record.
    assert!(!show(&mut state, "show-1", "codex.bob"));
    let refused = decide(&state, &retire("two words"), "retire-3", 2200).outcome;
    assert!(
        matches!(refused, Outcome::Error { ref code, .. } if code == "invalid_example_id"),
        "{refused:?}"
    );
}
