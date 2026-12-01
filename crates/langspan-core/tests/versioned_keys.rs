//! Versioned keys with typed changes (ADR 0043, "The unit"): a write that
//! names its keys is decided per key, not per file. Pure core decisions; no
//! daemon, store or socket is involved.
use langspan_core::{
    ChangeKind, Command, Event, FileState, KeyReport, KeyedWrite, ObservedFile, Outcome,
    PathRegions, Region, StaleKey, State, ToolIdentity, UnitKey, apply, decide,
};

const PATH: &str = "src/store.rs";
const F1: &str = "f111111111111111111111111111111111111111111111111111111111111111";
const F2: &str = "f222222222222222222222222222222222222222222222222222222222222222";
const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const H3: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const S1: &str = "5111111111111111111111111111111111111111111111111111111111111111";
const S2: &str = "5222222222222222222222222222222222222222222222222222222222222222";

fn run(state: &mut State, id: &str, command: Command) -> Outcome {
    let before = state.clone();
    let decision = decide(state, &command, id, 10);
    assert_eq!(*state, before, "decisions stay pure");
    for event in decision.events {
        apply(state, &event).unwrap();
    }
    decision.outcome
}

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
    for session in ["alice", "bob"] {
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
    state
}

fn symbol(names: &[&str]) -> UnitKey {
    UnitKey::Symbol {
        path: PATH.into(),
        symbol: names.iter().map(|name| (*name).into()).collect(),
    }
}

fn file_key() -> UnitKey {
    UnitKey::File { path: PATH.into() }
}

fn write(key: UnitKey, base_version: u64, base_hash: &str, observed_hash: &str) -> KeyedWrite {
    KeyedWrite {
        key,
        kind: ChangeKind::BodyEdit,
        base_version,
        base_hash: base_hash.into(),
        observed_hash: observed_hash.into(),
        renamed_to: None,
    }
}

fn located(names: &[&str]) -> PathRegions {
    PathRegions {
        path: PATH.into(),
        digest: F1.into(),
        regions: vec![Region::Symbol {
            key: names.iter().map(|name| (*name).into()).collect(),
            digest: H1.into(),
            start_line: 1,
            end_line: 9,
        }],
    }
}

fn admit_with(
    session: &str,
    id: &str,
    disk: &str,
    regions: Vec<PathRegions>,
    keys: Vec<KeyedWrite>,
) -> Command {
    Command::AdmitTool {
        session_id: session.into(),
        paths: vec![PATH.into()],
        ttl_ms: 1_000,
        operation: ToolIdentity {
            operation_id: format!("op-{id}"),
            source: "test".into(),
            tool: "Edit".into(),
            input_digest: "a".repeat(64),
        },
        base: vec![ObservedFile {
            path: PATH.into(),
            state: FileState::Present {
                digest: disk.into(),
                kind: Default::default(),
            },
        }],
        regions,
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        keys,
        called: Vec::new(),
    }
}

fn admit(state: &mut State, session: &str, id: &str, disk: &str, keys: Vec<KeyedWrite>) -> Outcome {
    run(state, id, admit_with(session, id, disk, Vec::new(), keys))
}

fn report(key: UnitKey, hash: &str, enclosing: Vec<(UnitKey, &str)>) -> KeyReport {
    KeyReport {
        key,
        kind: ChangeKind::BodyEdit,
        hash: hash.into(),
        renamed_to: None,
        enclosing: enclosing
            .into_iter()
            .map(|(key, hash)| langspan_core::KeyHash {
                key,
                hash: hash.into(),
            })
            .collect(),
    }
}

/// `session` reports its completed write; returns each reported key's version.
fn reports(state: &mut State, session: &str, id: &str, keys: Vec<KeyReport>) -> Vec<u64> {
    match run(
        state,
        id,
        Command::ReportKeys {
            session_id: session.into(),
            keys,
        },
    ) {
        Outcome::KeysReported { keys, .. } => keys.iter().map(|key| key.version).collect(),
        other => panic!("expected a report, got {other:?}"),
    }
}

fn saw_file(state: &mut State, session: &str, digest: &str) {
    run(
        state,
        &format!("read-{session}-{digest}"),
        Command::ObserveSource {
            session_id: session.into(),
            files: vec![ObservedFile {
                path: PATH.into(),
                state: FileState::Present {
                    digest: digest.into(),
                    kind: Default::default(),
                },
            }],
            origin: langspan_core::SourceOrigin::Read,
        },
    );
}

fn stale_keys(outcome: &Outcome) -> &[StaleKey] {
    match outcome {
        Outcome::StaleBase { keys, .. } if !keys.is_empty() => keys,
        other => panic!("expected stale keys, got {other:?}"),
    }
}

fn admitted(outcome: &Outcome) {
    assert!(matches!(outcome, Outcome::Admitted { .. }), "{outcome:?}");
}

#[test]
fn a_peers_write_to_another_function_of_the_file_leaves_this_key_current() {
    let mut state = ready();
    saw_file(&mut state, "bob", F1);
    admitted(&admit(
        &mut state,
        "bob",
        "b0",
        F1,
        vec![write(symbol(&["Store", "open"]), 0, H1, H1)],
    ));
    // Alice changes Store::close; the file's bytes change with it.
    reports(
        &mut state,
        "alice",
        "a1",
        vec![report(symbol(&["Store", "close"]), H2, vec![])],
    );
    // Bob's next edit of Store::open, from the version he had, is current.
    let outcome = admit(
        &mut state,
        "bob",
        "b1",
        F2,
        vec![write(symbol(&["Store", "open"]), 1, H1, H1)],
    );
    admitted(&outcome);
    // Without keys the same edit is decided per file and refused as before.
    let per_file = admit(&mut state, "bob", "b2", F2, Vec::new());
    assert!(
        matches!(&per_file, Outcome::StaleBase { stale, keys } if stale.len() == 1 && keys.is_empty()),
        "{per_file:?}"
    );
}

#[test]
fn a_key_changed_outside_any_report_is_refused_once() {
    let mut state = ready();
    let versions = reports(
        &mut state,
        "alice",
        "a1",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    // A checkout changed Store::open to H2 without any report.
    let outcome = admit(
        &mut state,
        "bob",
        "b1",
        F2,
        vec![write(symbol(&["Store", "open"]), versions[0], H1, H2)],
    );
    let stale = stale_keys(&outcome);
    assert!(stale[0].outside_report, "{stale:?}");
    assert_eq!(stale[0].changed_by, None, "nobody reported the change");
    assert_eq!(
        stale[0].hash, H2,
        "the hash on disk is now the recorded one"
    );
    // The same edit again, as a host that reports no reads would send it.
    admitted(&admit(
        &mut state,
        "bob",
        "b2",
        F2,
        vec![write(symbol(&["Store", "open"]), versions[0], H1, H2)],
    ));
}

#[test]
fn a_peers_reported_change_to_the_same_key_is_stale_and_names_the_peer() {
    let mut state = ready();
    let first = reports(
        &mut state,
        "bob",
        "b0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    reports(
        &mut state,
        "alice",
        "a1",
        vec![report(symbol(&["Store", "open"]), H2, vec![])],
    );
    let outcome = admit(
        &mut state,
        "bob",
        "b1",
        F2,
        vec![write(symbol(&["Store", "open"]), first[0], H1, H2)],
    );
    let stale = stale_keys(&outcome);
    assert!(!stale[0].outside_report);
    assert_eq!(stale[0].changed_by.as_deref(), Some("alice"));
    // Refused once: what Bob was told about is his base for the retry.
    admitted(&admit(
        &mut state,
        "bob",
        "b2",
        F2,
        vec![write(symbol(&["Store", "open"]), first[0], H1, H2)],
    ));
}

#[test]
fn a_nested_write_refreshes_the_hash_of_every_enclosing_key_the_coordinator_knows() {
    let mut state = ready();
    // Bob wrote Store and the file, so the coordinator knows both.
    let bob = reports(
        &mut state,
        "bob",
        "b0",
        vec![
            report(symbol(&["Store"]), S1, vec![]),
            KeyReport {
                kind: ChangeKind::Replace,
                ..report(file_key(), F1, vec![])
            },
        ],
    );
    // Alice changes Store::close; her client sends the new hashes of every
    // key that encloses it, known to the coordinator or not.
    let alice = reports(
        &mut state,
        "alice",
        "a1",
        vec![report(
            symbol(&["Store", "close"]),
            H3,
            vec![(symbol(&["Store"]), S2), (file_key(), F2)],
        )],
    );
    assert_eq!(alice.len(), 3, "the change and both refreshed keys");
    // Bob writes Store from his old version. On disk Store is S2, which the
    // refreshed hash says a reported write made: stale, and Alice is named,
    // not "changed outside any reported edit".
    let outcome = admit(
        &mut state,
        "bob",
        "b1",
        F2,
        vec![write(symbol(&["Store"]), bob[0], S1, S2)],
    );
    let stale = stale_keys(&outcome);
    assert!(!stale[0].outside_report, "{stale:?}");
    assert_eq!(stale[0].changed_by.as_deref(), Some("alice"));
    // The file key was refreshed too.
    let file = admit(
        &mut state,
        "bob",
        "b2",
        F2,
        vec![KeyedWrite {
            kind: ChangeKind::Replace,
            ..write(file_key(), bob[1], F1, F2)
        }],
    );
    let stale = stale_keys(&file);
    assert!(!stale[0].outside_report, "{file:?}");
    assert_eq!(stale[0].changed_by.as_deref(), Some("alice"));
    // Alice, who wrote S2, writes Store from her own version: current.
    admitted(&admit(
        &mut state,
        "alice",
        "a2",
        F2,
        vec![write(symbol(&["Store"]), alice[0], S2, S2)],
    ));
}

#[test]
fn a_nested_write_records_no_enclosing_key_the_coordinator_did_not_know() {
    let mut state = ready();
    let recorded = reports(
        &mut state,
        "alice",
        "a1",
        vec![report(
            symbol(&["Store", "close"]),
            H3,
            vec![(symbol(&["Store"]), S2)],
        )],
    );
    assert_eq!(recorded.len(), 1, "only the reported key");
    // Store was never recorded, so a hash other than S2 on disk is an
    // unknown base, not a change outside any report.
    let outcome = admit(
        &mut state,
        "bob",
        "b1",
        F2,
        vec![write(symbol(&["Store"]), 0, S1, S1)],
    );
    match outcome {
        Outcome::Admitted { lease } => assert_eq!(lease.base_unknown, [PATH]),
        other => panic!("expected admission, got {other:?}"),
    }
}

fn rename(from: &[&str], to: &[&str]) -> KeyedWrite {
    KeyedWrite {
        kind: ChangeKind::Rename,
        renamed_to: Some(to.iter().map(|name| (*name).into()).collect()),
        ..write(symbol(from), 0, H1, H1)
    }
}

#[test]
fn a_rename_is_held_against_its_source_and_its_destination() {
    let mut state = ready();
    admitted(&run(
        &mut state,
        "a1",
        admit_with(
            "alice",
            "a1",
            F1,
            vec![located(&["Store", "open"])],
            vec![rename(&["Store", "open"], &["Store", "start"])],
        ),
    ));
    // Bob's edit of the destination meets Alice's rename.
    let destination = run(
        &mut state,
        "b1",
        admit_with(
            "bob",
            "b1",
            F1,
            vec![located(&["Store", "start"])],
            Vec::new(),
        ),
    );
    assert!(
        matches!(&destination, Outcome::Conflict { holders } if holders[0].session_id == "alice"),
        "{destination:?}"
    );
    // So is his edit of the source.
    let source = run(
        &mut state,
        "b2",
        admit_with(
            "bob",
            "b2",
            F1,
            vec![located(&["Store", "open"])],
            Vec::new(),
        ),
    );
    assert!(matches!(source, Outcome::Conflict { .. }), "{source:?}");
    // Another method of Store is still separate.
    admitted(&run(
        &mut state,
        "b3",
        admit_with(
            "bob",
            "b3",
            F1,
            vec![located(&["Store", "close"])],
            Vec::new(),
        ),
    ));
}

#[test]
fn a_rename_onto_a_definition_the_coordinator_knows_is_stale() {
    let mut state = ready();
    reports(
        &mut state,
        "bob",
        "b0",
        vec![report(symbol(&["Store", "start"]), H2, vec![])],
    );
    reports(
        &mut state,
        "alice",
        "a0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    let outcome = admit(
        &mut state,
        "alice",
        "a1",
        F1,
        vec![KeyedWrite {
            base_version: 2,
            ..rename(&["Store", "open"], &["Store", "start"])
        }],
    );
    let stale = stale_keys(&outcome);
    assert_eq!(stale[0].key, symbol(&["Store", "start"]));
    assert_eq!(stale[0].changed_by.as_deref(), Some("bob"));
}

#[test]
fn a_reported_rename_moves_the_hash_to_its_destination() {
    let mut state = ready();
    reports(
        &mut state,
        "alice",
        "a0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    reports(
        &mut state,
        "alice",
        "a1",
        vec![KeyReport {
            kind: ChangeKind::Rename,
            renamed_to: Some(vec!["Store".into(), "start".into()]),
            ..report(symbol(&["Store", "open"]), H1, vec![])
        }],
    );
    // A peer's later signature change of the old name finds it gone: stale.
    // (A body edit follows the rename instead: tests/conflict_table.rs.)
    let gone = admit(
        &mut state,
        "bob",
        "b1",
        F1,
        vec![KeyedWrite {
            kind: ChangeKind::SignatureChange,
            ..write(symbol(&["Store", "open"]), 1, H1, "missing")
        }],
    );
    assert_eq!(stale_keys(&gone)[0].hash, "missing");
}

#[test]
fn malformed_keys_are_refused_with_what_to_fix() {
    let mut state = ready();
    let bad = |keys| match admit(&mut ready(), "bob", "b1", F1, keys) {
        Outcome::Error { code, message } => (code, message),
        other => panic!("expected an error, got {other:?}"),
    };
    let (code, _) = bad(vec![write(symbol(&["Store"]), 0, "nothex", H1)]);
    assert_eq!(code, "invalid_keys");
    let (_, message) = bad(vec![KeyedWrite {
        kind: ChangeKind::Rename,
        ..write(file_key(), 0, F1, F1)
    }]);
    assert!(message.contains("rename"), "{message}");
    let (_, message) = bad(vec![write(
        UnitKey::File {
            path: "src/other.rs".into(),
        },
        0,
        F1,
        F1,
    )]);
    assert!(message.contains("does not request"), "{message}");
    let (_, message) = bad(vec![write(symbol(&[]), 0, H1, H1)]);
    assert!(message.contains("1 to 8 names"), "{message}");
    let (_, message) = bad(vec![
        write(symbol(&["Store"]), 0, H1, H1),
        write(symbol(&["Store"]), 0, H1, H1),
    ]);
    assert!(message.contains("once"), "{message}");
    // A report's enclosing key must enclose what it reports.
    let outcome = run(
        &mut state,
        "r",
        Command::ReportKeys {
            session_id: "alice".into(),
            keys: vec![report(
                symbol(&["Store", "close"]),
                H1,
                vec![(symbol(&["Other"]), H2)],
            )],
        },
    );
    assert!(
        matches!(&outcome, Outcome::Error { code, message } if code == "invalid_keys" && message.contains("enclose")),
        "{outcome:?}"
    );
}

#[test]
fn replay_refuses_a_key_record_out_of_version_order() {
    let mut state = ready();
    let event = Event::KeysRecorded {
        workspace_id: "work".into(),
        session_id: "alice".into(),
        refused: false,
        keys: vec![langspan_core::RecordedKey {
            key: symbol(&["Store"]),
            hash: H1.into(),
            version: 7,
            kind: Some(ChangeKind::BodyEdit),
        }],
    };
    let error = apply(&mut state, &event).unwrap_err();
    assert_eq!(error.code, "invalid_event");
    // An event whose first entry applies and second does not leaves the
    // state as it was.
    let before = state.clone();
    let Event::KeysRecorded { keys, .. } = &event else {
        unreachable!()
    };
    let partial = Event::KeysRecorded {
        workspace_id: "work".into(),
        session_id: "alice".into(),
        refused: false,
        keys: vec![
            langspan_core::RecordedKey {
                version: 1,
                ..keys[0].clone()
            },
            keys[0].clone(),
        ],
    };
    assert_eq!(
        apply(&mut state, &partial).unwrap_err().code,
        "invalid_event"
    );
    assert_eq!(state, before);
}

#[test]
fn a_full_workspace_drops_its_oldest_record_only_after_the_whole_report_applies() {
    let mut state = ready();
    // The file key first, so it is the oldest record.
    reports(
        &mut state,
        "alice",
        "file",
        vec![KeyReport {
            kind: ChangeKind::Replace,
            ..report(file_key(), F1, vec![])
        }],
    );
    for batch in 0..64 {
        let keys = (0..64)
            .filter(|n| batch * 64 + n < langspan_core::MAX_RECORDED_KEYS - 1)
            .map(|n| report(symbol(&[&format!("f{batch}_{n}")]), H1, vec![]))
            .collect::<Vec<_>>();
        if !keys.is_empty() {
            reports(&mut state, "alice", &format!("batch-{batch}"), keys);
        }
    }
    // A new key pushes the store past its bound, and its report refreshes
    // the oldest record: both apply, and then the oldest is dropped.
    let versions = reports(
        &mut state,
        "alice",
        "last",
        vec![report(
            symbol(&["Store", "close"]),
            H3,
            vec![(file_key(), F2)],
        )],
    );
    assert_eq!(versions.len(), 2);
    // The file key is gone, so its next write's base is unknown.
    let outcome = admit(
        &mut state,
        "bob",
        "b1",
        F2,
        vec![KeyedWrite {
            kind: ChangeKind::Replace,
            ..write(file_key(), 0, F1, F2)
        }],
    );
    match outcome {
        Outcome::Admitted { lease } => assert_eq!(lease.base_unknown, [PATH]),
        other => panic!("expected admission, got {other:?}"),
    }
}

#[test]
fn a_refusal_for_a_hash_refreshed_without_a_new_version_is_refused_once() {
    let mut state = ready();
    let bob = reports(
        &mut state,
        "bob",
        "b0",
        vec![KeyReport {
            kind: ChangeKind::Replace,
            ..report(file_key(), F1, vec![])
        }],
    );
    // Alice's method edit refreshes the file's hash to F2 at its version.
    reports(
        &mut state,
        "alice",
        "a1",
        vec![report(
            symbol(&["Store", "close"]),
            H3,
            vec![(file_key(), F2)],
        )],
    );
    let file_write = || KeyedWrite {
        kind: ChangeKind::Replace,
        ..write(file_key(), bob[0], F1, F2)
    };
    let refused = admit(&mut state, "bob", "b1", F2, vec![file_write()]);
    assert_eq!(stale_keys(&refused)[0].version, bob[0], "same version");
    // The unchanged retry, from a client that reports no reads.
    admitted(&admit(&mut state, "bob", "b2", F2, vec![file_write()]));
}

#[test]
fn a_refusal_for_an_enclosing_change_is_refused_once() {
    let mut state = ready();
    let bob = reports(
        &mut state,
        "bob",
        "b0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    // Alice changes Store's signature; Store::open's bytes stay H1.
    reports(
        &mut state,
        "alice",
        "a1",
        vec![KeyReport {
            kind: ChangeKind::SignatureChange,
            ..report(symbol(&["Store"]), S2, vec![])
        }],
    );
    let method = || write(symbol(&["Store", "open"]), bob[0], H1, H1);
    let refused = admit(&mut state, "bob", "b1", F1, vec![method()]);
    let stale = stale_keys(&refused);
    assert_eq!(stale[0].changed_by.as_deref(), Some("alice"));
    // Bob adopts what the refusal returned, which is what he already had.
    assert_eq!((stale[0].version, stale[0].hash.as_str()), (bob[0], H1));
    admitted(&admit(&mut state, "bob", "b2", F1, vec![method()]));
}

#[test]
fn a_refusal_for_a_removed_rename_destination_is_refused_once() {
    let mut state = ready();
    let alice = reports(
        &mut state,
        "alice",
        "a0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    // Bob removes Store::start after Alice's base.
    reports(
        &mut state,
        "bob",
        "b0",
        vec![KeyReport {
            kind: ChangeKind::Remove,
            ..report(symbol(&["Store", "start"]), "missing", vec![])
        }],
    );
    let renaming = || KeyedWrite {
        base_version: alice[0],
        ..rename(&["Store", "open"], &["Store", "start"])
    };
    let refused = admit(&mut state, "alice", "a1", F1, vec![renaming()]);
    assert_eq!(stale_keys(&refused)[0].key, symbol(&["Store", "start"]));
    // Still missing, and acknowledged: the retry is admitted.
    admitted(&admit(&mut state, "alice", "a2", F1, vec![renaming()]));
    // A destination that exists again is refused, acknowledgement or not.
    reports(
        &mut state,
        "bob",
        "b1",
        vec![KeyReport {
            kind: ChangeKind::Add,
            ..report(symbol(&["Store", "start"]), H2, vec![])
        }],
    );
    let exists = admit(&mut state, "alice", "a3", F1, vec![renaming()]);
    assert_eq!(stale_keys(&exists)[0].hash, H2);
}

/// Bob's write of Store::open, whose bytes in this checkout are H2.
fn bob_writes_open(state: &mut State, id: &str) -> Outcome {
    admit(
        state,
        "bob",
        id,
        F2,
        vec![write(symbol(&["Store", "open"]), 0, H2, H2)],
    )
}

fn base_unknown(outcome: &Outcome) {
    match outcome {
        Outcome::Admitted { lease } => assert_eq!(lease.base_unknown, [PATH]),
        other => panic!("expected an unknown base, got {other:?}"),
    }
}

#[test]
fn a_workspace_moved_to_another_checkout_forgets_its_keys() {
    let mut state = ready();
    reports(
        &mut state,
        "alice",
        "a0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    run(
        &mut state,
        "move",
        Command::WorkspaceMove {
            workspace_id: "work".into(),
            root: "/repos/elsewhere".into(),
            switch: false,
        },
    );
    // H2 in the new checkout is an unknown base, not an outside change.
    base_unknown(&bob_writes_open(&mut state, "b1"));
}

#[test]
fn a_workspace_registered_again_under_a_removed_id_starts_without_keys() {
    let mut state = ready();
    let first = reports(
        &mut state,
        "alice",
        "a0",
        vec![report(symbol(&["Store", "open"]), H1, vec![])],
    );
    apply(
        &mut state,
        &Event::WorkspaceRemoved {
            workspace_id: "work".into(),
        },
    )
    .unwrap();
    run(
        &mut state,
        "w2",
        Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/repos/work".into(),
        },
    );
    for session in ["alice", "bob"] {
        run(
            &mut state,
            &format!("s2-{session}"),
            Command::SessionRegister {
                session_id: session.into(),
                workspace_id: "work".into(),
                parent: None,
                headless: false,
            },
        );
    }
    base_unknown(&bob_writes_open(&mut state, "b1"));
    // The clock continues: a new change takes a later version.
    let later = reports(
        &mut state,
        "alice",
        "a1",
        vec![report(symbol(&["Store", "open"]), H3, vec![])],
    );
    assert!(later[0] > first[0], "{later:?} after {first:?}");
}
