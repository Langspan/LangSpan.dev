use super::*;
use langspan::protocol::{Capabilities, PROTOCOL_VERSION, Response, encode_with};
use langspan_core::{LeaseRelation, SHELL_TOOL, ToolResult};

fn world_with_observed_edit() -> World {
    let mut world = World::new();
    world.start(&[]);
    world.sends(
        "claude-code",
        claude_edit(&world, "PostToolUse", "first", "src/lib.rs"),
    );
    world
}

#[test]
fn edit_appears_in_report_rows() {
    let w = world_with_observed_edit();
    let report = w.report_json(&[]);
    let session = format!("claude-code.{CLAUDE}");
    for counts in [
        &host(&report, "claude-code")["counts"],
        &row(&report, &session)["counts"],
    ] {
        assert_eq!(counts["edits_observed_unadmitted"], 1);
        assert_eq!(counts["edits_admitted"], 0);
    }
    let (code, text, _) = w.cli(&["report", "work"]);
    assert_eq!(code, 0);
    for name in ["claude-code", &session] {
        let line = text
            .lines()
            .find(|line| line.split_whitespace().next() == Some(name))
            .unwrap();
        assert_eq!(line.split_whitespace().last(), Some("1"), "{line}");
    }
}

#[test]
fn status_names_the_observed_edit() {
    let mut w = world_with_observed_edit();
    let (code, out, _) = w.cli(&["status"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("Edits observed without admission this generation: 1"),
        "{out}"
    );
    w.stop();
    w.start(&[]);
    let (code, out, _) = w.cli(&["status"]);
    assert_eq!(code, 0);
    assert!(
        !out.contains("Edits observed without admission this generation: 1"),
        "{out}"
    );
    let report = w.report_json(&[]);
    assert_eq!(
        host(&report, "claude-code")["counts"]["edits_observed_unadmitted"],
        1
    );
}

#[test]
fn status_activity_reaches_only_clients_that_name_the_capability() {
    let w = world_with_observed_edit();
    let all = Capabilities::ALL.names();
    let older: Vec<_> = all
        .iter()
        .filter(|n| *n != "observed_unadmitted")
        .cloned()
        .collect();
    let session = format!("claude-code.{CLAUDE}");
    for (names, expected) in [(all, Some(1)), (older, None)] {
        for command in [
            Command::Status,
            Command::StatusRecords {
                after: None,
                page_bytes: None,
            },
        ] {
            let mut request = Request::new("read", command);
            request.capabilities = Some(names.clone());
            let response = langspan::ipc::client::call(&w.state_dir(), &request).unwrap();
            let value = serde_json::to_value(response.outcome).unwrap();
            let activity = if let Some(records) = value["records"].as_array() {
                &records
                    .iter()
                    .find(|r| r["activity"]["session_id"] == session)
                    .unwrap()["activity"]
            } else {
                &value["state"]["activity"][&session]
            };
            assert_eq!(
                activity.get("edits_observed_unadmitted"),
                expected.map(|n| json!(n)).as_ref()
            );
        }
    }
}

fn check_observations(
    tool: &str,
    relation: LeaseRelation,
    result: ToolResult,
    paths: &[&str],
    expected: u32,
    shell: u32,
) {
    let session = format!("claude-code.{CLAUDE}");
    let mut w = World::new();
    w.start(&[]);
    let state = w.state_dir();
    call(
        &state,
        "workspace",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: w.file(""),
        },
    );
    call(
        &state,
        "session",
        Command::SessionRegister {
            session_id: session.clone(),
            workspace_id: "work".into(),
            parent: None,
            headless: false,
        },
    );
    let lease_id = if relation == LeaseRelation::Current {
        let outcome = call(
            &state,
            "lease",
            Command::Admit {
                session_id: session.clone(),
                paths: vec!["src/lib.rs".into()],
                ttl_ms: 60_000,
            },
        );
        assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
        Some("lease".into())
    } else {
        None
    };
    let observation = call(
        &state,
        "observe",
        Command::Observe {
            session_id: session,
            operation_id: "edit".into(),
            source: "test".into(),
            tool: tool.into(),
            paths: paths.iter().map(|s| s.to_string()).collect(),
            result,
            lease_id,
        },
    );
    let Outcome::Observed { observation } = observation else {
        panic!("{observation:?}")
    };
    assert_eq!(observation.lease_relation, relation);
    let report = w.report_json(&[]);
    let counts = &host(&report, "claude-code")["counts"];
    assert_eq!(counts["shell_writes_after"], shell);
    assert_eq!(counts["edits_observed_unadmitted"], expected);
}

#[test]
fn shell_write_counts_only_as_shell_after() {
    check_observations(
        SHELL_TOOL,
        LeaseRelation::NotAdmitted,
        ToolResult::Succeeded,
        &["src/lib.rs"],
        0,
        1,
    );
}

#[test]
fn admitted_edit_adds_no_observed_unadmitted_edit() {
    check_observations(
        "Edit",
        LeaseRelation::Current,
        ToolResult::Succeeded,
        &["src/lib.rs"],
        0,
        0,
    );
}

#[test]
fn failed_edits_are_excluded_and_multi_path_edits_count_once() {
    for (result, paths, expected) in [
        (ToolResult::Failed, vec!["src/lib.rs"], 0),
        (ToolResult::Succeeded, vec!["src/lib.rs", "src/api.rs"], 1),
    ] {
        check_observations(
            "Edit",
            LeaseRelation::NotAdmitted,
            result,
            &paths,
            expected,
            0,
        );
    }
}

#[test]
fn capability_controls_report_counts_in_both_rows() {
    let with = include_bytes!("../../fixtures/capabilities/observed_unadmitted/with.json");
    let without = include_bytes!("../../fixtures/capabilities/observed_unadmitted/without.json");
    let response: Response = serde_json::from_slice(with).unwrap();
    let all = Capabilities::ALL.names();
    let others: Vec<_> = all
        .iter()
        .filter(|n| *n != "observed_unadmitted")
        .cloned()
        .collect();
    assert_eq!(
        encode_with(Capabilities::ALL, Some(&all), &response).unwrap(),
        with
    );
    let granted = Capabilities::negotiate(PROTOCOL_VERSION, Some(&others));
    assert_eq!(
        encode_with(granted, Some(&others), &response).unwrap(),
        without
    );
}
