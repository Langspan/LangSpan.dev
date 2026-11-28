//! Issue #703's `build_errors` capability (ADR 0037): a check notice's
//! build errors reach only a client that names it, which no frozen version
//! does, and a daemon without it is asked to record a check without them.
//! In-process: encoding and reshaping only.
use langspan::protocol::{
    Capabilities, OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION, Response, encode_for, encode_with,
    for_capabilities,
};
use langspan_core::{BuildError, CheckReport, CheckResult, Command};

fn without_build_errors() -> (Capabilities, Vec<String>) {
    let others: Vec<String> = Capabilities::ALL
        .names()
        .into_iter()
        .filter(|name| name != "build_errors")
        .collect();
    (
        Capabilities::negotiate(PROTOCOL_VERSION, Some(&others)),
        others,
    )
}

#[test]
fn build_errors_reach_only_a_client_with_the_build_errors_capability() {
    let with = include_bytes!("../fixtures/capabilities/build_errors/with.json");
    let without = include_bytes!("../fixtures/capabilities/build_errors/without.json");
    let response: Response = serde_json::from_slice(with).unwrap();
    let all = Capabilities::ALL.names();
    assert_eq!(
        String::from_utf8(encode_with(Capabilities::ALL, Some(&all), &response).unwrap()).unwrap(),
        String::from_utf8_lossy(with)
    );
    let (granted, others) = without_build_errors();
    assert_eq!(
        String::from_utf8(encode_with(granted, Some(&others), &response).unwrap()).unwrap(),
        String::from_utf8_lossy(without)
    );
    for version in OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION {
        let text = String::from_utf8(encode_for(version, &response).unwrap()).unwrap();
        assert!(!text.contains("\"errors\""), "{version}: {text}");
        // The rest of the notice is kept.
        assert!(text.contains("could not compile"), "{version}: {text}");
    }
}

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
    let mut dropped = record();
    for_capabilities(without_build_errors().0, &mut dropped);
    assert_eq!(errors(&dropped), 0);
    // Only the errors: the rest of the report is sent as it was.
    let Command::RecordCheck { report, .. } = &dropped else {
        unreachable!()
    };
    assert_eq!(report.as_ref().unwrap().session_ids, ["codex.bob"]);
}
