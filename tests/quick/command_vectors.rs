//! One golden vector per `Command` variant, at the current protocol version
//! (issue #321). Each fixture holds one request frame and must read back and
//! encode to the same bytes. Prepared adapter inputs never cross the wire:
//! they map to no fixture, and the wire refuses their names.
use std::collections::BTreeSet;
use std::path::Path;

use langspan::protocol::{PROTOCOL_VERSION, Request, encode};
use langspan_core::{Command, Outcome, Route, State, decide};

macro_rules! vectors {
    (
        on_wire { $($variant:ident => $file:literal,)* }
        not_on_wire { $($internal:ident => $op:literal,)* }
    ) => {
        /// Each variant's fixture, or `None` for one that never crosses the
        /// wire. The match is exhaustive, so a new variant fails to compile
        /// here until it has a vector or is listed as not on the wire.
        fn fixture(command: &Command) -> Option<&'static str> {
            match command {
                $(Command::$variant { .. } => Some($file),)*
                $(Command::$internal { .. } => None,)*
            }
        }

        const FIXTURES: &[&str] = &[$($file),*];
        const NOT_ON_WIRE: &[&str] = &[$($op),*];
    };
}

vectors! {
    on_wire {
        WorkspaceRegister => "workspace-register-command-v12.json",
        WorkspaceList => "workspace-list-command-v12.json",
        WorkspaceMove => "workspace-move-command-v12.json",
        WorkspaceRemove => "workspace-remove-command-v12.json",
        SessionRegister => "session-register-command-v12.json",
        ObserveSessionLiveness => "observe-session-liveness-command-v12.json",
        SessionResume => "session-resume-command-v12.json",
        SessionSeen => "session-seen-command-v12.json",
        RecordContext => "record-context-command-v12.json",
        ConfirmTold => "confirm-told-command-v12.json",
        IntentSet => "intent-set-command-v12.json",
        IntentEnd => "intent-end-command-v12.json",
        Admit => "admit-command-v12.json",
        AdmitExpected => "admit-expected-command-v12.json",
        AdmitTool => "admit-tool-command-v12.json",
        ObserveSource => "observe-source-command-v12.json",
        ObserveInterface => "observe-interface-command-v12.json",
        Remember => "remember-command-v12.json",
        ObserveNoteAnchors => "observe-note-anchors-command-v12.json",
        Forget => "forget-command-v12.json",
        Decide => "decide-command-v12.json",
        Decisions => "decisions-command-v12.json",
        SendMessage => "send-message-command-v12.json",
        ConfirmMessageOutput => "confirm-message-output-command-v12.json",
        ShowMessage => "show-message-command-v12.json",
        Handoff => "handoff-command-v12.json",
        ObserveScan => "observe-scan-command-v12.json",
        ObserveCheckout => "observe-checkout-command-v12.json",
        ObserveCheckoutRun => "observe-checkout-run-command-v12.json",
        ObserveUncoordinated => "observe-uncoordinated-command-v12.json",
        ObserveHosts => "observe-hosts-command-v12.json",
        Recall => "recall-command-v12.json",
        StateSummary => "state-summary-command-v12.json",
        WorkspaceAt => "workspace-at-command-v12.json",
        RecordRefusal => "record-refusal-command-v12.json",
        Policy => "policy-command-v12.json",
        SetPolicy => "set-policy-command-v12.json",
        Holders => "holders-command-v12.json",
        RecordWait => "record-wait-command-v12.json",
        GraphReferences => "graph-references-command-v12.json",
        GraphContext => "graph-context-command-v12.json",
        CheckCalls => "check-calls-command-v12.json",
        AcknowledgeInterface => "acknowledge-interface-command-v12.json",
        Complete => "complete-command-v12.json",
        Observe => "observe-command-v12.json",
        ObserveTool => "observe-tool-command-v12.json",
        ObserveDisk => "observe-disk-command-v12.json",
        ObserveBranch => "observe-branch-command-v12.json",
        ObserveWorkspaceGit => "observe-workspace-git-command-v12.json",
        SessionPrompt => "session-prompt-command-v12.json",
        SetPromptTargets => "set-prompt-targets-command-v12.json",
        SessionEnd => "session-end-command-v12.json",
        EndDeadSession => "end-dead-session-command-v12.json",
        SessionStop => "session-stop-command-v12.json",
        ObserveToolBatch => "observe-tool-batch-command-v12.json",
        Brief => "brief-command-v12.json",
        Adopt => "adopt-command-v12.json",
        Status => "status-command-v12.json",
        StatusRecords => "status-records-command-v12.json",
        Version => "version-command-v12.json",
        Events => "events-command-v12.json",
    }
    not_on_wire {
        WorkspaceRegisterVerified => "workspace_register_verified",
        WorkspaceMoveVerified => "workspace_move_verified",
        BriefPrepared => "brief_prepared",
        RememberPrepared => "remember_prepared",
        NoteAnchorsPrepared => "note_anchors_prepared",
    }
}

#[test]
fn every_command_variant_has_a_golden_vector_that_round_trips_byte_for_byte() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut named = BTreeSet::new();
    for &file in FIXTURES {
        assert!(named.insert(file.to_string()), "{file} is named twice");
        let wire = std::fs::read(dir.join(file))
            .unwrap_or_else(|error| panic!("{file}: {error}; add the vector"));
        let request: Request = serde_json::from_slice(&wire)
            .unwrap_or_else(|error| panic!("{file} does not read as a request: {error}"));
        assert_eq!(request.version, PROTOCOL_VERSION, "{file}");
        assert_eq!(
            fixture(&request.command),
            Some(file),
            "{file} holds another variant"
        );
        assert_eq!(
            encode(&request).unwrap(),
            wire,
            "{file} does not encode to its own bytes"
        );
    }
    let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with("-command-v12.json"))
        .collect();
    assert_eq!(on_disk, named, "a vector on disk that no variant names");
}

/// The route of each command, first read from the three routing sites before
/// `Command::route` existed (issue #371): the core's refusal of commands
/// answered by the daemon's stores, the store's reads that it never records,
/// and the daemon's answers from itself and its source index.
fn recorded_route(op: &str) -> Route {
    match op {
        "version" => Route::Internal,
        "check_calls" => Route::Index,
        op if op.starts_with("graph_") => Route::Index,
        "events" | "status_records" | "show_message" | "confirm_message_output" => Route::Store,
        "status" | "state_summary" | "workspace_at" | "workspace_list" | "policy" | "holders"
        | "recall" | "decisions" => Route::Read,
        "workspace_remove" => Route::Read,
        _ => Route::Decide,
    }
}

#[test]
fn every_command_routes_as_recorded() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut cases: Vec<(String, Command, Route)> = FIXTURES
        .iter()
        .map(|file| {
            let wire = std::fs::read(dir.join(file)).unwrap();
            let request: Request = serde_json::from_slice(&wire).unwrap();
            let value: serde_json::Value = serde_json::from_slice(&wire).unwrap();
            let op = value["command"]["op"].as_str().unwrap().to_string();
            let route = recorded_route(&op);
            (op, request.command, route)
        })
        .collect();
    let remove = r#"{"op":"workspace_remove","workspace_id":"app","apply":true}"#;
    cases.push((
        remove.into(),
        serde_json::from_str(remove).unwrap(),
        Route::Decide,
    ));
    for (name, command) in [
        (
            "workspace_register_verified",
            Command::WorkspaceRegisterVerified {
                workspace_id: "app".into(),
                root: "/app".into(),
                verified_overlaps: Vec::new(),
            },
        ),
        (
            "workspace_move_verified",
            Command::WorkspaceMoveVerified {
                workspace_id: "app".into(),
                root: "/app".into(),
                verified_overlaps: Vec::new(),
            },
        ),
        (
            "remember_prepared",
            Command::RememberPrepared {
                workspace_id: "app".into(),
                author: None,
                text: "t".into(),
                paths: Vec::new(),
                symbol: None,
                tags: Vec::new(),
                index: None,
            },
        ),
    ] {
        cases.push((name.into(), command, Route::Decide));
    }
    let state = State::default();
    for (name, command, route) in &cases {
        assert_eq!(command.route(), *route, "{name}");
        let refused = matches!(
            decide(&state, command, "r-1", 0).outcome,
            Outcome::Error { ref code, .. } if code == "storage_operation"
        );
        assert_eq!(
            refused,
            matches!(route, Route::Store | Route::Index | Route::Internal),
            "{name}"
        );
    }
}

#[test]
fn prepared_adapter_inputs_are_refused_on_the_wire() {
    for op in NOT_ON_WIRE {
        let wire = format!(
            r#"{{"version":{PROTOCOL_VERSION},"request_id":"r-1","command":{{"op":"{op}"}}}}"#
        );
        let error = serde_json::from_str::<Request>(&wire).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("unknown variant `{op}`")),
            "{op}: {error}"
        );
    }
}

/// `same_task` (issue #729) beside `adopt-command-v12.json`, which stays
/// the shape older clients send.
#[test]
fn an_adoption_of_the_same_task_only_round_trips_byte_for_byte() {
    let wire = include_bytes!("../../fixtures/adopt-same-task-request-v12.json");
    let request: Request = serde_json::from_slice(wire).unwrap();
    assert!(matches!(
        request.command,
        Command::Adopt {
            same_task: true,
            ..
        }
    ));
    assert_eq!(encode(&request).unwrap(), wire);
}

#[test]
fn the_state_summary_request_reads() {
    let wire = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/state-summary-request-v12.json"
    ))
    .unwrap();
    let request: Request = serde_json::from_slice(&wire).unwrap();
    assert!(matches!(request.command, Command::StateSummary { .. }));
}
