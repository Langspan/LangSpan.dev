//! Issue #703's `build_errors` capability (ADR 0037): a daemon without it is
//! asked to record a check without its build errors. What a client without it
//! is sent is in `tests/protocol.rs`. In-process: reshaping only.
use langspan::protocol::{Capabilities, PROTOCOL_VERSION, for_capabilities};
use langspan_core::{BuildError, CheckReport, CheckResult, Command};

#[test]
fn a_daemon_without_build_errors_is_asked_to_record_the_check_without_them() {
    let record = || Command::RecordCheck {
        workspace_id: "work".into(),
        name: "check".into(),
        command: "cargo check".into(),
        tree_oid: "a".repeat(40),
        head_oid: None,
        inputs: Vec::new(),
        result: CheckResult::Failed { exit_code: 101 },
        duration_ms: 900,
        symbol_findings: None,
        report: Some(Box::new(CheckReport {
            session_ids: vec!["codex.bob".into()],
            tail: String::new(),
            timed_out_s: None,
            interface: None,
            index_incomplete: false,
            dependent_paths: Vec::new(),
            errors: vec![BuildError {
                path: "src/run.rs".into(),
                line: 12,
                message: "error: expected item".into(),
            }],
        })),
        tests: None,
        rerun: None,
        writes_before: None,
        command_id: None,
    };
    let errors = |command: &Command| match command {
        Command::RecordCheck {
            report: Some(report),
            ..
        } => report.errors.len(),
        other => panic!("{other:?}"),
    };
    let mut kept = record();
    for_capabilities(Capabilities::ALL, &mut kept);
    assert_eq!(errors(&kept), 1);
    let mut others = Capabilities::ALL.names();
    others.retain(|name| name != "build_errors");
    let without = Capabilities::negotiate(PROTOCOL_VERSION, Some(&others));
    let mut dropped = record();
    for_capabilities(without, &mut dropped);
    assert_eq!(errors(&dropped), 0);
    let Command::RecordCheck { report, .. } = &dropped else {
        unreachable!()
    };
    assert_eq!(report.as_ref().unwrap().session_ids, ["codex.bob"]);
}
