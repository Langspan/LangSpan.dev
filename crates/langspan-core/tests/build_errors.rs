//! A failing automatic check whose errors name files (issue #703): the
//! session that edited the file is told its edit is the likely cause, even
//! when another session's writes started the run, and the others told
//! learn that it is not theirs and whose it is. In-process: decisions and
//! events only.
use langspan_core::{
    BuildError, CheckNotice, CheckReport, CheckResult, Command, ErrorBlame, Event, Outcome, State,
    ToolIdentity, ToolResult, apply, decide,
};

fn run(state: &mut State, id: &str, command: Command) -> Outcome {
    let decision = decide(state, &command, id, 5);
    for event in &decision.events {
        apply(state, event).unwrap();
    }
    decision.outcome
}

/// Workspace `work` with alice, bob and carol, alice having edited
/// `src/run.rs` and bob `src/other.rs`; carol edited nothing.
fn ready() -> State {
    let mut state = State::default();
    apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
    run(
        &mut state,
        "w",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
    );
    for session in ["alice", "bob", "carol"] {
        run(
            &mut state,
            &format!("s-{session}"),
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        );
    }
    for (session, path) in [("alice", "src/run.rs"), ("bob", "src/other.rs")] {
        let outcome = run(
            &mut state,
            &format!("write-{session}"),
            Command::ObserveTool {
                session_id: session.into(),
                operation: ToolIdentity {
                    operation_id: format!("op-{session}"),
                    source: "test".into(),
                    tool: "Write".into(),
                    input_digest: "a".repeat(64),
                },
                paths: vec![path.into()],
                result: ToolResult::Succeeded,
                lease_id: None,
            },
        );
        assert!(matches!(outcome, Outcome::Observed { .. }), "{outcome:?}");
    }
    state
}

fn error_at(path: &str) -> BuildError {
    BuildError {
        path: path.into(),
        line: 12,
        message: "error[E0425]: cannot find function `missing` in this scope".into(),
    }
}

fn record(
    state: &mut State,
    sessions: &[&str],
    result: CheckResult,
    errors: Vec<BuildError>,
) -> Outcome {
    run(
        state,
        "auto-1",
        Command::RecordCheck {
            workspace_id: "work".into(),
            name: "check".into(),
            command: "cargo check".into(),
            tree_oid: "a".repeat(40),
            head_oid: None,
            inputs: Vec::new(),
            result,
            duration_ms: 900,
            symbol_findings: None,
            report: Some(Box::new(CheckReport {
                session_ids: sessions.iter().map(|s| (*s).to_owned()).collect(),
                tail: "error: could not compile `app`".into(),
                timed_out_s: None,
                interface: None,
                index_incomplete: false,
                dependent_paths: Vec::new(),
                errors,
            })),
            tests: None,
            rerun: None,
            writes_before: None,
            command_id: None,
        },
    )
}

fn failed() -> CheckResult {
    CheckResult::Failed { exit_code: 101 }
}

fn told<'a>(state: &'a State, session: &str) -> &'a [ErrorBlame] {
    &state.check_notices()[session][0].errors
}

#[test]
fn the_editor_of_the_broken_file_is_told_first_and_the_writer_that_it_is_not_theirs() {
    let mut state = ready();
    // Bob's writes started the run; the error is in alice's file.
    let outcome = record(&mut state, &["bob"], failed(), vec![error_at("src/run.rs")]);
    assert!(
        matches!(outcome, Outcome::CheckRecorded { .. }),
        "{outcome:?}"
    );
    let alice = told(&state, "alice");
    assert_eq!(alice.len(), 1);
    assert!(alice[0].yours, "{alice:?}");
    assert!(alice[0].by.is_empty(), "{alice:?}");
    assert_eq!(alice[0].error, error_at("src/run.rs"));
    let bob = told(&state, "bob");
    assert!(!bob[0].yours, "{bob:?}");
    assert_eq!(bob[0].by, ["alice"]);
    // Carol neither wrote before the run nor edited an error's file.
    assert!(!state.check_notices().contains_key("carol"));
}

#[test]
fn a_session_told_of_its_own_error_hears_who_else_edited_that_file() {
    let mut state = ready();
    let outcome = record(
        &mut state,
        &["alice", "bob"],
        failed(),
        vec![error_at("src/run.rs"), error_at("src/other.rs")],
    );
    assert!(
        matches!(outcome, Outcome::CheckRecorded { .. }),
        "{outcome:?}"
    );
    let alice = told(&state, "alice");
    assert!(alice[0].yours && alice[0].by.is_empty(), "{alice:?}");
    assert!(!alice[1].yours, "{alice:?}");
    assert_eq!(alice[1].by, ["bob"]);
    let bob = told(&state, "bob");
    assert!(!bob[0].yours && bob[0].by == ["alice"], "{bob:?}");
    assert!(bob[1].yours, "{bob:?}");
}

#[test]
fn an_ended_editor_is_named_but_not_told() {
    let mut state = ready();
    run(
        &mut state,
        "end",
        Command::SessionEnd {
            session_id: "alice".into(),
            trail: None,
        },
    );
    record(&mut state, &["bob"], failed(), vec![error_at("src/run.rs")]);
    assert!(!state.check_notices().contains_key("alice"));
    assert_eq!(told(&state, "bob")[0].by, ["alice"]);
}

#[test]
fn an_error_in_a_file_no_session_edited_blames_nobody() {
    let mut state = ready();
    record(&mut state, &["bob"], failed(), vec![error_at("src/lib.rs")]);
    let bob = told(&state, "bob");
    assert!(!bob[0].yours && bob[0].by.is_empty(), "{bob:?}");
    assert!(!state.check_notices().contains_key("alice"));
}

#[test]
fn build_errors_are_refused_unless_bounded_and_on_a_failure() {
    let refused = |result: CheckResult, errors: Vec<BuildError>| {
        let mut state = ready();
        match record(&mut state, &["bob"], result, errors) {
            Outcome::Error { code, .. } => code.to_string(),
            other => panic!("{other:?}"),
        }
    };
    let long = BuildError {
        message: "x".repeat(langspan_core::MAX_BUILD_ERROR_MESSAGE_BYTES + 1),
        ..error_at("a.rs")
    };
    let two_lines = BuildError {
        message: "one\ntwo".into(),
        ..error_at("a.rs")
    };
    let line_zero = BuildError {
        line: 0,
        ..error_at("a.rs")
    };
    let too_many: Vec<BuildError> = (0..=langspan_core::MAX_BUILD_ERRORS)
        .map(|n| error_at(&format!("f{n}.rs")))
        .collect();
    for (result, errors) in [
        (CheckResult::Passed {}, vec![error_at("a.rs")]),
        (CheckResult::Inconclusive {}, vec![error_at("a.rs")]),
        (failed(), too_many),
        (failed(), vec![error_at("a.rs"), error_at("a.rs")]),
        (failed(), vec![long]),
        (failed(), vec![two_lines]),
        (failed(), vec![line_zero]),
    ] {
        assert_eq!(
            refused(result, errors.clone()),
            "invalid_check_report",
            "{errors:?}"
        );
    }
    // Refused as a path, before anything is recorded.
    for path in ["../outside.rs", "/etc/passwd", ""] {
        refused(failed(), vec![error_at(path)]);
    }
}

/// Stored events from before build errors parse, and a notice without
/// errors writes none: older logs replay unchanged.
#[test]
fn a_notice_without_build_errors_keeps_its_older_shape() {
    let mut state = ready();
    record(&mut state, &["bob"], failed(), Vec::new());
    let notice: &CheckNotice = &state.check_notices()["bob"][0];
    let json = serde_json::to_value(notice).unwrap();
    assert!(json.get("errors").is_none(), "{json}");
    let parsed: CheckNotice = serde_json::from_value(json).unwrap();
    assert!(parsed.errors.is_empty());
    let report: CheckReport = serde_json::from_str(r#"{"session_ids":["bob"],"tail":""}"#).unwrap();
    assert!(report.errors.is_empty());
}
