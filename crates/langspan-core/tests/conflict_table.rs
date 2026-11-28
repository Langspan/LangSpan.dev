//! The conflict table (ADR 0043, "The conflict table"): the loader refuses a
//! table with a gap or a contradiction and names the cell, and every row of
//! the shipped table decides a stale write as the ADR gives it. Pure core
//! decisions; no daemon, store or socket is involved.
use langspan_core::{
    ChangeKind, Command, Composition, ConflictTable, Event, FileState, KeyHash, KeyReport,
    KeyedWrite, ObservedFile, Outcome, Relation, State, ToolIdentity, UnitKey, apply, decide,
};

const PATH: &str = "src/store.rs";
const F1: &str = "f111111111111111111111111111111111111111111111111111111111111111";
const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const H3: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const MISSING: &str = langspan_core::MISSING;

/// The stale write kinds, in the order of the ADR's columns.
const WRITES: [ChangeKind; 6] = [
    ChangeKind::BodyEdit,
    ChangeKind::SignatureChange,
    ChangeKind::Rename,
    ChangeKind::Add,
    ChangeKind::Remove,
    ChangeKind::Replace,
];

const HEADER: &str = "relation recorded body_edit signature_change rename add remove replace\n";

fn refused(text: &str) -> String {
    let error = ConflictTable::load(text).expect_err("the table is refused");
    assert_eq!(error.code, "invalid_conflict_table");
    error.message
}

#[test]
fn the_shipped_table_loads() {
    ConflictTable::shipped().expect("the shipped table has no gap or contradiction");
}

#[test]
fn a_missing_cell_is_refused_by_name() {
    // The shipped table without its last row.
    let text = langspan_core::CONFLICT_TABLE
        .lines()
        .filter(|line| !line.starts_with("disjoint  replace"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        refused(&text),
        "The conflict table is refused: the cell disjoint, recorded replace, stale write body_edit is missing; add it"
    );
}

#[test]
fn a_cell_given_twice_is_refused_with_both_lines() {
    let text = format!(
        "{}same body_edit conflict conflict conflict conflict conflict conflict\n",
        langspan_core::CONFLICT_TABLE
    );
    let line = text.lines().count();
    let first = 1 + text
        .lines()
        .position(|row| row.starts_with("same      body_edit"))
        .unwrap();
    assert_eq!(
        refused(&text),
        format!(
            "The conflict table is refused: line {line}: the cell same, recorded body_edit, stale write body_edit is given twice, first on line {first}"
        )
    );
}

#[test]
fn rekey_where_the_recorded_change_is_not_a_rename_is_refused() {
    let text = format!("{HEADER}same add conflict conflict conflict rekey conflict conflict\n");
    assert_eq!(
        refused(&text),
        "The conflict table is refused: line 2: the cell same, recorded add, stale write add is rekey, but only a recorded rename can rekey"
    );
}

#[test]
fn malformed_rows_and_headers_are_refused_with_their_line() {
    let cases = [
        (
            "",
            "The conflict table is refused: it has no rows; ship the table of ADR 0043",
        ),
        (
            "# only a comment\n",
            "The conflict table is refused: it has no rows; ship the table of ADR 0043",
        ),
        (
            "kind recorded body_edit\n",
            "The conflict table is refused: line 1: the first row names the columns: relation, recorded, then each stale write kind",
        ),
        (
            "relation recorded body_edit edit\n",
            "The conflict table is refused: line 1: column \"edit\" is not a change kind",
        ),
        (
            "relation recorded body_edit body_edit\n",
            "The conflict table is refused: line 1: column body_edit is given twice",
        ),
        (
            &format!("{HEADER}same\n"),
            "The conflict table is refused: line 2: a row starts with a relation and a recorded change kind",
        ),
        (
            &format!("{HEADER}inside body_edit conflict\n"),
            "The conflict table is refused: line 2: \"inside\" is not same, encloses, enclosed or disjoint",
        ),
        (
            &format!("{HEADER}same edit conflict\n"),
            "The conflict table is refused: line 2: \"edit\" is not a change kind",
        ),
        (
            &format!("{HEADER}same body_edit conflict\n"),
            "The conflict table is refused: line 2: 1 results for 6 columns",
        ),
        (
            &format!("{HEADER}same body_edit merge conflict conflict conflict conflict conflict\n"),
            "The conflict table is refused: line 2: \"merge\" is not commute, rekey or conflict",
        ),
    ];
    for (text, message) in cases {
        assert_eq!(refused(text), message, "{text:?}");
    }
}

#[test]
fn columns_may_come_in_any_order_and_comments_are_ignored() {
    let mut text = String::from(
        "# reordered\nrelation recorded replace remove add rename signature_change body_edit\n",
    );
    for relation in ["same", "encloses", "enclosed", "disjoint"] {
        for kind in [
            "body_edit",
            "signature_change",
            "rename",
            "add",
            "remove",
            "replace",
        ] {
            text += &format!(
                "{relation} {kind} conflict conflict conflict conflict commute conflict # x\n"
            );
        }
    }
    let table = ConflictTable::load(&text).expect("a complete table");
    // The fifth column is signature_change here.
    assert_eq!(
        table.cell(Relation::Same, ChangeKind::Add, ChangeKind::SignatureChange),
        Composition::Commute
    );
    assert_eq!(
        table.cell(Relation::Same, ChangeKind::Add, ChangeKind::Remove),
        Composition::Conflict
    );
}

// ---------------------------------------------------------------------------
// The decisions: one test per row of the ADR's table
// ---------------------------------------------------------------------------

fn run(state: &mut State, id: &str, command: Command) -> Outcome {
    let decision = decide(state, &command, id, 10);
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
    run(
        &mut state,
        "intent",
        Command::IntentSet {
            session_id: "alice".into(),
            paths: vec![PATH.into()],
            summary: "Split the store".into(),
        },
    );
    state
}

fn symbol(names: &[&str]) -> UnitKey {
    UnitKey::Symbol {
        path: PATH.into(),
        symbol: names.iter().map(|name| (*name).into()).collect(),
    }
}

/// A rename's new name: the last name with `suffix`.
fn renamed(key: &UnitKey, suffix: &str) -> Vec<String> {
    let UnitKey::Symbol { symbol, .. } = key else {
        panic!("only a symbol is renamed");
    };
    let mut names = symbol.clone();
    if let Some(last) = names.last_mut() {
        last.push_str(suffix);
    }
    names
}

fn report(key: &UnitKey, kind: ChangeKind, hash: &str, enclosing: Vec<KeyHash>) -> KeyReport {
    KeyReport {
        key: key.clone(),
        kind,
        hash: hash.into(),
        renamed_to: (kind == ChangeKind::Rename).then(|| renamed(key, "_a")),
        enclosing,
    }
}

fn reports(state: &mut State, id: &str, keys: Vec<KeyReport>) -> u64 {
    match run(
        state,
        id,
        Command::ReportKeys {
            session_id: "alice".into(),
            keys,
        },
    ) {
        Outcome::KeysReported { keys, .. } => keys.iter().map(|key| key.version).max().unwrap(),
        other => panic!("expected a report, got {other:?}"),
    }
}

fn admit(state: &mut State, write: KeyedWrite) -> Outcome {
    run(
        state,
        "bob-write",
        Command::AdmitTool {
            session_id: "bob".into(),
            paths: vec![PATH.into()],
            ttl_ms: 1_000,
            operation: ToolIdentity {
                operation_id: "op-bob".into(),
                source: "test".into(),
                tool: "Edit".into(),
                input_digest: "a".repeat(64),
            },
            base: vec![ObservedFile {
                path: PATH.into(),
                state: FileState::Present {
                    digest: F1.into(),
                    kind: Default::default(),
                },
            }],
            regions: Vec::new(),
            overwrites: Vec::new(),
            keys: vec![write],
        },
    )
}

/// The written key and the changed one, standing as `relation`.
fn keys_for(relation: Relation) -> (UnitKey, UnitKey) {
    let (store, open, close) = (
        symbol(&["Store"]),
        symbol(&["Store", "open"]),
        symbol(&["Store", "close"]),
    );
    match relation {
        Relation::Same => (open.clone(), open),
        Relation::Encloses => (open, store),
        Relation::Enclosed => (store, open),
        Relation::Disjoint => (open, close),
    }
}

/// Alice and Bob start from the same version of both keys. Alice then
/// records a `recorded` change of the changed key, and Bob, from that base,
/// asks to make a `write` change of the written key.
///
/// A disjoint change alone never makes a key stale (step 3 of "Staleness
/// per key"), so the table only meets it beside a related change: there
/// Alice also removes the written key, which a stale remove commutes with.
fn decide_cell(relation: Relation, recorded: ChangeKind, write: ChangeKind) -> Outcome {
    let mut state = ready();
    let (written, changed) = keys_for(relation);
    let base = reports(
        &mut state,
        "a-first",
        vec![
            report(&written, ChangeKind::BodyEdit, H1, Vec::new()),
            report(&changed, ChangeKind::BodyEdit, H1, Vec::new()),
        ]
        .into_iter()
        .take(if written == changed { 1 } else { 2 })
        .collect(),
    );
    let hash = match recorded {
        ChangeKind::Remove | ChangeKind::Rename => MISSING,
        _ => H2,
    };
    // A change inside the written key refreshes its hash.
    let enclosing = match relation {
        Relation::Enclosed => vec![KeyHash {
            key: written.clone(),
            hash: H3.into(),
        }],
        _ => Vec::new(),
    };
    let mut change = vec![report(&changed, recorded, hash, enclosing)];
    if relation == Relation::Disjoint {
        change.insert(0, report(&written, ChangeKind::Remove, MISSING, Vec::new()));
    }
    reports(&mut state, "a-change", change);
    let observed = match relation {
        Relation::Same => hash,
        Relation::Encloses => H1,
        Relation::Enclosed => H3,
        Relation::Disjoint => MISSING,
    };
    admit(
        &mut state,
        KeyedWrite {
            key: written.clone(),
            kind: write,
            base_version: base,
            base_hash: H1.into(),
            observed_hash: observed.into(),
            renamed_to: (write == ChangeKind::Rename).then(|| renamed(&written, "_b")),
        },
    )
}

/// Each cell of the row in the shipped table, and the decision it makes.
fn check_row(relation: Relation, recorded: ChangeKind, expected: [Composition; 6]) {
    let table = ConflictTable::shipped().unwrap();
    let (written, changed) = keys_for(relation);
    for (write, cell) in WRITES.into_iter().zip(expected) {
        let case = format!("{relation:?}, recorded {recorded:?}, stale write {write:?}");
        assert_eq!(table.cell(relation, recorded, write), cell, "{case}");
        // Beside the disjoint change Alice removed the written key, so only
        // the remove column is the disjoint cell's own decision.
        if relation == Relation::Disjoint && write != ChangeKind::Remove {
            continue;
        }
        match (cell, decide_cell(relation, recorded, write)) {
            (Composition::Commute, Outcome::Admitted { lease }) => {
                let over = lease
                    .rebased
                    .iter()
                    .find(|over| over.key == changed)
                    .unwrap_or_else(|| panic!("{case}: not rebased over {changed}: {lease:?}"));
                assert_eq!(over.kind, recorded, "{case}");
                assert_eq!(over.session_id.as_deref(), Some("alice"), "{case}");
                assert!(over.to_version > over.from_version, "{case}: {over:?}");
            }
            // A rekey refuses until a write follows a rename.
            (Composition::Conflict | Composition::Rekey, Outcome::StaleBase { keys, .. }) => {
                let key = keys
                    .iter()
                    .find(|key| key.key == written)
                    .unwrap_or_else(|| panic!("{case}: {written} not refused: {keys:?}"));
                assert_eq!(key.change, Some(recorded), "{case}");
                assert_eq!(key.changed_by.as_deref(), Some("alice"), "{case}");
                assert_eq!(key.intent.as_deref(), Some("Split the store"), "{case}");
                assert!(!key.outside_report, "{case}");
            }
            (cell, outcome) => panic!("{case}: the cell is {cell:?}, but got {outcome:?}"),
        }
    }
}

macro_rules! rows {
    ($($name:ident: $relation:ident $recorded:ident => [$($cell:ident),+];)+) => {
        $(
            #[test]
            fn $name() {
                check_row(
                    Relation::$relation,
                    ChangeKind::$recorded,
                    [$(Composition::$cell),+],
                );
            }
        )+
    };
}

// Columns: body_edit, signature_change, rename, add, remove, replace.
rows! {
    same_body_edit: Same BodyEdit => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    same_signature_change: Same SignatureChange => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    same_rename: Same Rename => [Rekey, Conflict, Conflict, Conflict, Conflict, Conflict];
    same_add: Same Add => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    same_remove: Same Remove => [Conflict, Conflict, Conflict, Conflict, Commute, Conflict];
    same_replace: Same Replace => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    encloses_body_edit: Encloses BodyEdit => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    encloses_signature_change: Encloses SignatureChange => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    encloses_rename: Encloses Rename => [Rekey, Rekey, Rekey, Rekey, Rekey, Rekey];
    encloses_add: Encloses Add => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    encloses_remove: Encloses Remove => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    encloses_replace: Encloses Replace => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    enclosed_body_edit: Enclosed BodyEdit => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    enclosed_signature_change: Enclosed SignatureChange => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    enclosed_rename: Enclosed Rename => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    enclosed_add: Enclosed Add => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    enclosed_remove: Enclosed Remove => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    enclosed_replace: Enclosed Replace => [Conflict, Conflict, Conflict, Conflict, Conflict, Conflict];
    disjoint_body_edit: Disjoint BodyEdit => [Commute, Commute, Commute, Commute, Commute, Commute];
    disjoint_signature_change: Disjoint SignatureChange => [Commute, Commute, Commute, Commute, Commute, Commute];
    disjoint_rename: Disjoint Rename => [Commute, Commute, Commute, Commute, Commute, Commute];
    disjoint_add: Disjoint Add => [Commute, Commute, Commute, Commute, Commute, Commute];
    disjoint_remove: Disjoint Remove => [Commute, Commute, Commute, Commute, Commute, Commute];
    disjoint_replace: Disjoint Replace => [Commute, Commute, Commute, Commute, Commute, Commute];
}

#[test]
fn a_stale_base_no_recorded_change_explains_is_refused() {
    // Bob names a base hash the coordinator never recorded for the key.
    let mut state = ready();
    let open = symbol(&["Store", "open"]);
    let base = reports(
        &mut state,
        "a-first",
        vec![report(&open, ChangeKind::BodyEdit, H1, Vec::new())],
    );
    let outcome = admit(
        &mut state,
        KeyedWrite {
            key: open.clone(),
            kind: ChangeKind::Remove,
            base_version: base,
            base_hash: H2.into(),
            observed_hash: H1.into(),
            renamed_to: None,
        },
    );
    let Outcome::StaleBase { keys, .. } = outcome else {
        panic!("expected a refusal, got {outcome:?}");
    };
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].change, None);
}
