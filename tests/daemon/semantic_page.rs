use super::*;

#[test]
fn symbol_and_path_refusals_have_independent_episodes() {
    let f = indexed_fixture(OPTIONS);
    let count = || match f
        .call(
            "summary",
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .outcome
    {
        Outcome::StateSummary { summary, .. } => summary.collisions_avoided_today,
        other => panic!("expected summary, got {other:?}"),
    };
    assert!(matches!(
        f.call("other-symbol", holder("Local", ChangeKind::BodyEdit))
            .outcome,
        Outcome::Admitted { .. }
    ));
    for (lease, after_symbol, after_path) in [("first", 1, 2), ("second", 3, 3)] {
        assert!(matches!(
            f.call(lease, held_in("api.rs", lease)).outcome,
            Outcome::Admitted { .. }
        ));
        for attempt in 0..3 {
            let request = format!("symbol-{lease}-{attempt}");
            assert!(matches!(
                admit(&f, &request, "bob", "caller.rs"),
                Outcome::SemanticConflict { .. }
            ));
            assert_eq!(count(), after_symbol);
        }
        for attempt in 0..2 {
            let request = format!("path-{lease}-{attempt}");
            assert!(matches!(
                admit(&f, &request, "bob", "api.rs"),
                Outcome::Conflict { .. }
            ));
            assert_eq!(count(), after_path);
        }
        release(&f, "alice", lease);
        assert_eq!(count(), after_path);
    }
}

#[test]
fn same_file_and_semantic_refusals_partition_each_session_once() {
    let f = indexed_fixture(OPTIONS);
    let summary = |working, waiting| {
        let Outcome::StateSummary { summary, .. } = f
            .call(
                "read",
                Command::StateSummary {
                    root: None,
                    from_ms: 0,
                },
            )
            .outcome
        else {
            panic!("expected summary")
        };
        assert_eq!(summary.total, 2);
        assert_eq!(
            summary.active + summary.waiting + summary.needs_human,
            summary.total
        );
        assert_eq!((summary.active, summary.waiting), (working, waiting));
    };
    assert!(matches!(
        f.call("held", held_in("api.rs", "edit")).outcome,
        Outcome::Admitted { .. }
    ));
    summary(2, 0);
    assert!(matches!(
        admit(&f, "same-file", "bob", "api.rs"),
        Outcome::Conflict { .. }
    ));
    summary(1, 1);
    assert!(matches!(
        admit(&f, "uses", "bob", "caller.rs"),
        Outcome::SemanticConflict { .. }
    ));
    summary(1, 1);
    release(&f, "alice", "held");
    summary(2, 0);
}

fn held_in(module: &str, operation: &str) -> Command {
    let mut grant = holder("Clock", ChangeKind::SignatureChange);
    if let Command::AdmitTool {
        paths,
        operation: identity,
        base,
        keys,
        ..
    } = &mut grant
    {
        *paths = vec![module.into()];
        identity.operation_id = operation.into();
        base[0].path = module.into();
        keys[0].key = UnitKey::Symbol {
            path: module.into(),
            symbol: vec!["Clock".into()],
        };
    }
    grant
}

fn admit(f: &Fixture, id: &str, session: &str, path: &str) -> Outcome {
    f.call(
        id,
        Command::Admit {
            session_id: session.into(),
            paths: vec![path.into()],
            ttl_ms: 60_000,
        },
    )
    .outcome
}

fn semantic_rows(f: &Fixture, id: &str) -> Vec<serde_json::Value> {
    denials_of(f, id)["semantic_conflicts"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_refusal_stays_cleared_when_its_holder_reacquires_the_same_symbol() {
    let f = indexed_fixture(OPTIONS);
    assert!(matches!(
        f.call("holder", held_in("api.rs", "first")).outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        admit(&f, "caller", "bob", "caller.rs"),
        Outcome::SemanticConflict { .. }
    ));
    assert_eq!(semantic_rows(&f, "held").len(), 1);
    release(&f, "alice", "holder");
    assert!(semantic_rows(&f, "released").is_empty());
    assert!(matches!(
        f.call("again", held_in("api.rs", "second")).outcome,
        Outcome::Admitted { .. }
    ));
    let rows = semantic_rows(&f, "reacquired");
    assert!(rows.is_empty(), "{rows:#?}");
    assert!(matches!(
        admit(&f, "caller-again", "bob", "caller.rs"),
        Outcome::SemanticConflict { .. }
    ));
    let rows = semantic_rows(&f, "refused-again");
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0]["session_id"], "bob");
}

#[test]
fn the_daemon_summary_counts_a_paused_requester_as_waiting_until_release() {
    let f = indexed_fixture(OPTIONS);
    let summary = |id: &str| match f
        .call(
            id,
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .outcome
    {
        Outcome::StateSummary { summary, .. } => summary,
        other => panic!("expected the summary, got {other:?}"),
    };
    assert!(matches!(
        f.call("holder", held_in("api.rs", "first")).outcome,
        Outcome::Admitted { .. }
    ));
    assert_eq!(summary("free").waiting, 0);
    assert!(matches!(
        admit(&f, "caller", "bob", "caller.rs"),
        Outcome::SemanticConflict { .. }
    ));
    let held = summary("held");
    assert_eq!((held.active, held.waiting), (1, 1), "{held:?}");
    release(&f, "alice", "holder");
    let released = summary("released");
    assert_eq!(released.waiting, 0, "{released:?}");
}

#[test]
fn the_daemon_counts_every_paused_requester_past_the_map_page() {
    let f = indexed_fixture(OPTIONS);
    let blocked = langspan_core::DASHBOARD_ITEMS / 2 + 1;
    assert!(matches!(
        f.call("holder", held_in("api.rs", "first")).outcome,
        Outcome::Admitted { .. }
    ));
    for n in 0..blocked {
        let id = format!("waiter-{n}");
        assert!(matches!(
            f.call(
                &format!("new-{id}"),
                Command::SessionRegister {
                    session_id: id.clone(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false,
                }
            )
            .outcome,
            Outcome::Session { .. }
        ));
        assert!(matches!(
            admit(&f, &format!("refused-{id}"), &id, "caller.rs"),
            Outcome::SemanticConflict { .. }
        ));
    }
    match f
        .call(
            "summary",
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .outcome
    {
        Outcome::StateSummary { summary, .. } => {
            assert_eq!(
                summary.waiting,
                u32::try_from(blocked).unwrap(),
                "{summary:?}"
            );
        }
        other => panic!("expected the summary, got {other:?}"),
    }
    let rows = semantic_rows(&f, "page");
    assert!(
        rows.len() <= langspan_core::DASHBOARD_ITEMS / 2,
        "{rows:#?}"
    );
}

#[test]
fn an_older_live_refusal_survives_a_page_of_newer_obsolete_ones() {
    let f = indexed_fixture(OPTIONS);
    let root = f.root.join("workspace");
    fs::write(root.join("time.rs"), SOURCE).unwrap();
    fs::write(
        root.join("lib.rs"),
        "mod api; mod caller; mod time; mod clock;",
    )
    .unwrap();
    fs::write(
        root.join("clock.rs"),
        "use crate::time::Clock;\nfn tick(_: Clock) {}",
    )
    .unwrap();
    support::git(&root, &["add", "time.rs", "lib.rs", "clock.rs"]);
    support::git(&root, &["commit", "-qm", "second module"]);
    for id in ["carol", "dave"] {
        assert!(matches!(
            f.call(
                &format!("new-{id}"),
                Command::SessionRegister {
                    session_id: id.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false,
                }
            )
            .outcome,
            Outcome::Session { .. }
        ));
    }
    assert!(matches!(
        f.call("holder", held_in("api.rs", "api")).outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        admit(&f, "bob-caller", "bob", "caller.rs"),
        Outcome::SemanticConflict { .. }
    ));
    let mut dave = held_in("time.rs", "time");
    if let Command::AdmitTool { session_id, .. } = &mut dave {
        *session_id = "dave".into();
    }
    let tries = std::cell::Cell::new(0);
    let grant = std::cell::RefCell::new(String::new());
    support::wait_until("time.rs indexed", Duration::from_secs(20), || {
        tries.set(tries.get() + 1);
        let id = format!("dave-{}", tries.get());
        assert!(matches!(
            f.call(&id, dave.clone()).outcome,
            Outcome::Admitted { .. }
        ));
        let probe = format!("probe-{}", tries.get());
        let outcome = admit(&f, &probe, "carol", "clock.rs");
        let refused = matches!(outcome, Outcome::SemanticConflict { .. });
        if !refused {
            release(&f, "dave", &id);
            if matches!(outcome, Outcome::Admitted { .. }) {
                release(&f, "carol", &probe);
            }
        }
        *grant.borrow_mut() = id;
        refused
    });
    for n in 0..=langspan_core::DASHBOARD_ITEMS / 2 {
        assert!(matches!(
            admit(&f, &format!("carol-{n}"), "carol", "clock.rs"),
            Outcome::SemanticConflict { .. }
        ));
    }
    release(&f, "dave", &grant.borrow());
    let rows = semantic_rows(&f, "after-release");
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0]["session_id"], "bob");
    assert_eq!(rows[0]["holders"], serde_json::json!(["alice"]));
}
