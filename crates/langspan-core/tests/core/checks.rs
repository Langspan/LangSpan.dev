//! A check result is evidence about one exact tree and nothing else.
use crate::records;

use langspan_core::{Applicability, CheckResult, Command, FileState, Outcome, State, decide};
use records::{RecordCheck, run};

fn oid(c: char) -> String {
    c.to_string().repeat(40)
}

fn ready() -> State {
    records::ready_with("work", "/repos/work", &[])
}

fn record(state: &mut State, id: &str, tree: char, result: CheckResult) -> Outcome {
    run(
        state,
        id,
        RecordCheck {
            head_oid: Some(oid('9')),
            duration_ms: 1200,
            ..RecordCheck::default()
        }
        .of("work", "test", "cargo test", oid(tree), result),
        10,
    )
}

fn views(state: &mut State, tree: Option<char>) -> Vec<(String, Applicability)> {
    match run(
        state,
        "read",
        Command::CheckStatus {
            workspace_id: "work".into(),
            tree_oid: tree.map(oid),
        },
        20,
    ) {
        Outcome::Checks { checks } => checks
            .into_iter()
            .map(|view| (view.record.check_id, view.applicability))
            .collect(),
        other => panic!("{other:?}"),
    }
}

fn disk_change(state: &mut State, id: &str, before: Option<char>) {
    let version = |c: char| FileState::Present {
        digest: c.to_string().repeat(64),
        kind: Default::default(),
    };
    let outcome = run(
        state,
        id,
        Command::ObserveDisk {
            workspace_id: "work".into(),
            path: "src/a.rs".into(),
            before: before.map(version),
            after: version('2'),
            related_operation_ids: vec![],
        },
        15,
    );
    assert!(
        matches!(outcome, Outcome::DiskObserved { .. }),
        "{outcome:?}"
    );
}

#[test]
fn a_pass_applies_only_to_the_tree_it_ran_on() {
    let mut state = ready();
    record(&mut state, "c1", 'a', CheckResult::Passed {});
    assert_eq!(
        views(&mut state, Some('a')),
        [("c1".into(), Applicability::Current)]
    );
    assert_eq!(
        views(&mut state, Some('b')),
        [("c1".into(), Applicability::Stale)]
    );
    assert_eq!(
        views(&mut state, None),
        [("c1".into(), Applicability::Unknown)],
        "with nothing to compare, it is not called current"
    );
}

#[test]
fn an_observed_file_change_makes_a_working_tree_check_stale_and_keeps_its_history() {
    let mut state = ready();
    record(&mut state, "c1", 'a', CheckResult::Passed {});
    disk_change(&mut state, "d0", None);
    assert_eq!(
        views(&mut state, None),
        [("c1".into(), Applicability::Unknown)]
    );
    disk_change(&mut state, "d1", Some('1'));
    assert_eq!(
        views(&mut state, None),
        [("c1".into(), Applicability::Stale)]
    );
    assert_eq!(
        views(&mut state, Some('a')),
        [("c1".into(), Applicability::Current)]
    );
    record(&mut state, "c2", 'a', CheckResult::Inconclusive {});
    let kept = &state.checks()["work"];
    assert_eq!(kept.len(), 1, "one record per name and tree");
    assert_eq!(kept[0].check_id, "c2");
}

#[test]
fn invalid_check_records_are_rejected_without_events() {
    let state = ready();
    let base = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut value = serde_json::json!({
            "op": "record_check", "workspace_id": "work", "name": "test", "command": "cargo test",
            "tree_oid": oid('a'), "head_oid": null, "result": {"type": "passed"},
            "duration_ms": 1,
        });
        edit(&mut value);
        value
    };
    for value in [
        base(&|v| v["workspace_id"] = "nowhere".into()),
        base(&|v| v["tree_oid"] = "short".into()),
        base(&|v| v["command"] = "two\nlines".into()),
        base(&|v| v["command"] = "".into()),
        base(&|v| v["name"] = "has space".into()),
    ] {
        let command: Command = serde_json::from_value(value.clone()).unwrap();
        let decision = decide(&state, &command, "bad", 1);
        assert!(matches!(decision.outcome, Outcome::Error { .. }), "{value}");
        assert!(decision.events.is_empty());
    }
    assert!(
        serde_json::from_value::<Command>(base(
            &|v| v["result"] = serde_json::json!({"type": "passed", "note": 1})
        ))
        .is_err(),
        "unknown fields in a result are rejected at the wire"
    );
}
