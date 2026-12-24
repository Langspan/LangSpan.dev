//! A renamed function in an interface notice (roadmap B10, D7): the old name
//! in `name` and `before_name`, the new one in `after_name`, both
//! signatures, what links them in `evidence`, and no counts, checked at the
//! core's edge. A definition that moved with its whole file keeps its name,
//! and the file's notes and history follow it to the new path.
use crate::records;

use langspan_core::{Command, Event, InterfaceChange, Note, Outcome, State, apply, decide};
use records::Change;

fn ready() -> State {
    records::ready_with("work", "/repos/work", &[])
}

fn renamed() -> InterfaceChange {
    Change {
        before: Some("def fetch_user(id)".into()),
        after: Some("def load_user(id)".into()),
        after_name: Some("load_user".into()),
        before_name: Some("fetch_user".into()),
        evidence: Some("same_body".into()),
        ..Change::default()
    }
    .of("fetch_user", "function", "renamed")
}

/// `save` moved with its file from `old` to the notice's path.
fn moved(name: &str, old: &str) -> InterfaceChange {
    let signature = format!("def {name}(x)");
    InterfaceChange {
        name: name.into(),
        before: Some(signature.clone()),
        after: Some(signature),
        after_name: Some(name.into()),
        before_name: Some(name.into()),
        evidence: Some("file_moved".into()),
        before_path: Some(old.into()),
        ..renamed()
    }
}

fn observed(state: &State, path: &str, change: InterfaceChange, id: &str) -> Decision {
    let decision = decide(
        state,
        &Command::ObserveInterface {
            workspace_id: "work".into(),
            path: path.into(),
            changes: vec![change],
            dependents: vec![],
            unwatched: false,
        },
        id,
        10,
    );
    Decision(decision.events, decision.outcome)
}

struct Decision(Vec<Event>, Outcome);

fn refused_at(path: &str, change: InterfaceChange) -> Option<String> {
    match observed(&ready(), path, change, "notice").1 {
        Outcome::Error { code, .. } => Some(code),
        _ => None,
    }
}

fn refused(change: InterfaceChange) -> Option<String> {
    refused_at("app/users.py", change)
}

#[test]
fn a_rename_names_the_new_name_and_both_signatures() {
    assert_eq!(refused(renamed()), None);
    let invalid = Some("invalid_notice".to_owned());
    for bad in [
        InterfaceChange {
            after_name: None,
            ..renamed()
        },
        InterfaceChange {
            after_name: Some(String::new()),
            ..renamed()
        },
        InterfaceChange {
            after_name: Some("load\nuser".into()),
            ..renamed()
        },
        InterfaceChange {
            after_name: Some("x".repeat(129)),
            ..renamed()
        },
        InterfaceChange {
            after_name: Some("fetch_user".into()),
            ..renamed()
        },
        InterfaceChange {
            after: None,
            ..renamed()
        },
        InterfaceChange {
            before: None,
            ..renamed()
        },
        InterfaceChange {
            before_count: Some(1),
            after_count: Some(2),
            ..renamed()
        },
        InterfaceChange {
            change: "removed".into(),
            before: None,
            after: None,
            before_name: None,
            evidence: None,
            ..renamed()
        },
        InterfaceChange {
            change: "signature_changed".into(),
            before_name: None,
            evidence: None,
            ..renamed()
        },
    ] {
        assert_eq!(refused(bad.clone()), invalid, "{bad:?}");
    }
}

#[test]
fn a_renames_evidence_old_name_and_old_path_are_checked() {
    assert_eq!(
        refused(InterfaceChange {
            evidence: Some("same_signature".into()),
            ..renamed()
        }),
        None
    );
    assert_eq!(refused(moved("save", "app/old.py")), None);
    let invalid = Some("invalid_notice".to_owned());
    for bad in [
        InterfaceChange {
            evidence: Some("similar".into()),
            ..renamed()
        },
        InterfaceChange {
            before_name: Some("load_user".into()),
            ..renamed()
        },
        InterfaceChange {
            change: "signature_changed".into(),
            after_name: None,
            before_name: None,
            ..renamed()
        },
        InterfaceChange {
            change: "signature_changed".into(),
            after_name: None,
            evidence: None,
            ..renamed()
        },
        InterfaceChange {
            before_path: Some("app/old.py".into()),
            ..renamed()
        },
        InterfaceChange {
            before_path: None,
            ..moved("save", "app/old.py")
        },
        InterfaceChange {
            after_name: Some("store".into()),
            ..moved("save", "app/old.py")
        },
        moved("save", "app/users.py"),
    ] {
        assert_eq!(refused(bad.clone()), invalid, "{bad:?}");
    }
    for outside in ["../outside.py", "/abs/old.py"] {
        assert_eq!(
            refused(moved("save", outside)),
            Some("invalid_path".to_owned()),
            "{outside}"
        );
    }
}

#[test]
fn a_stored_change_without_a_new_name_reads_and_a_rename_round_trips() {
    let old: InterfaceChange = serde_json::from_str(
        r#"{"name":"text","kind":"method","change":"removed","before":null,"after":null}"#,
    )
    .unwrap();
    assert_eq!(old.after_name, None);
    assert!(!serde_json::to_string(&old).unwrap().contains("after_name"));
    let text = serde_json::to_string(&renamed()).unwrap();
    assert!(text.contains(r#""after_name":"load_user""#), "{text}");
    assert!(text.contains(r#""before_name":"fetch_user""#), "{text}");
    assert!(text.contains(r#""evidence":"same_body""#), "{text}");
    assert!(!text.contains("before_path"), "{text}");
    assert_eq!(
        serde_json::from_str::<InterfaceChange>(&text).unwrap(),
        renamed()
    );
}

/// Roadmap D7: a rename recorded before `before_name` and `evidence` were
/// kept still reads, is accepted, and is held for briefings.
#[test]
fn an_older_rename_without_its_old_name_or_evidence_still_reads() {
    let old: InterfaceChange = serde_json::from_str(
        r#"{"name":"fetch_user","kind":"function","change":"renamed","before":"def fetch_user(id)","after":"def load_user(id)","after_name":"load_user"}"#,
    )
    .unwrap();
    assert_eq!(
        (old.before_name.as_deref(), old.evidence.as_deref()),
        (None, None)
    );
    assert_eq!(refused(old.clone()), None);
    let mut state = ready();
    for event in observed(&state, "app/users.py", old, "n1").0 {
        apply(&mut state, &event).unwrap();
    }
    assert_eq!(state.interface_notices()["work"].len(), 1);
}

fn remember(state: &mut State, id: &str, paths: &[&str]) {
    let decision = decide(
        state,
        &Command::Remember {
            workspace_id: "work".into(),
            author: None,
            text: "keep the retry off".into(),
            paths: paths.iter().map(|path| (*path).into()).collect(),
            symbol: None,
            tags: Vec::new(),
        },
        id,
        5,
    );
    for event in decision.events {
        apply(state, &event).unwrap();
    }
}

fn notes(state: &State) -> Vec<Note> {
    state.notes().get("work").cloned().unwrap_or_default()
}

#[test]
fn a_moved_files_notes_follow_it_to_the_new_path() {
    let mut state = ready();
    remember(&mut state, "note-a", &["src/a.rs", "README.md"]);
    remember(&mut state, "note-other", &["src/other.rs"]);
    for event in observed(&state, "src/b.rs", moved("save", "src/a.rs"), "move").0 {
        apply(&mut state, &event).unwrap();
    }
    let paths: Vec<(String, Vec<String>)> = notes(&state)
        .into_iter()
        .map(|note| (note.note_id, note.paths))
        .collect();
    assert!(
        paths.contains(&("note-a".into(), vec!["README.md".into(), "src/b.rs".into()])),
        "{paths:?}"
    );
    assert!(
        paths.contains(&("note-other".into(), vec!["src/other.rs".into()])),
        "{paths:?}"
    );
}

/// A file with no exports, moved whole, is told by its private definitions
/// (`private`): its notes follow it, and the notice is history only, never
/// held for briefings. `private` comes only with `file_moved`.
#[test]
fn a_moved_file_without_exports_takes_its_notes_and_is_not_held() {
    let mut state = ready();
    remember(&mut state, "note-a", &["src/a.rs"]);
    let private = InterfaceChange {
        private: true,
        ..moved("helper", "src/a.rs")
    };
    for event in observed(&state, "src/b.rs", private.clone(), "move").0 {
        apply(&mut state, &event).unwrap();
    }
    assert_eq!(notes(&state)[0].paths, ["src/b.rs"]);
    assert!(state.interface_notices().is_empty(), "{state:?}");
    let invalid = Some("invalid_notice".to_owned());
    assert_eq!(refused_at("src/b.rs", private), None);
    assert_eq!(
        refused(InterfaceChange {
            private: true,
            ..renamed()
        }),
        invalid
    );
}

#[test]
fn an_interface_change_observed_during_an_active_lease_names_its_holder() {
    let mut state = ready();
    for (id, command) in [
        (
            "s-alice",
            Command::SessionRegister {
                session_id: "alice".into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        ),
        (
            "admit-alice",
            Command::Admit {
                session_id: "alice".into(),
                paths: vec!["src/users.py".into()],
                ttl_ms: 1000,
            },
        ),
    ] {
        for event in decide(&state, &command, id, 10).events {
            apply(&mut state, &event).unwrap();
        }
    }
    let observed = decide(
        &state,
        &Command::ObserveInterface {
            workspace_id: "work".into(),
            path: "src/users.py".into(),
            changes: vec![renamed()],
            dependents: vec!["src/api.py".into()],
            unwatched: false,
        },
        "iface-while-active",
        20,
    );
    let Outcome::InterfaceObserved { notice } = observed.outcome else {
        panic!("expected InterfaceObserved, got {:?}", observed.outcome);
    };
    assert_eq!(notice.by_session.as_deref(), Some("alice"));
    let after_expiry = decide(
        &state,
        &Command::ObserveInterface {
            workspace_id: "work".into(),
            path: "src/users.py".into(),
            changes: vec![renamed()],
            dependents: vec!["src/api.py".into()],
            unwatched: false,
        },
        "iface-after-expiry",
        2000,
    );
    let Outcome::InterfaceObserved { notice } = after_expiry.outcome else {
        panic!("expected InterfaceObserved, got {:?}", after_expiry.outcome);
    };
    assert_eq!(notice.by_session, None);
}
