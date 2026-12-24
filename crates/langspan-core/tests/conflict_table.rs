//! The conflict table (ADR 0043, "The conflict table"): the loader refuses a
//! table with a gap or a contradiction and names the cell.

use langspan_core::{ChangeKind, Composition, ConflictTable, Relation};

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
    assert_eq!(
        table.cell(Relation::Same, ChangeKind::Add, ChangeKind::SignatureChange),
        Composition::Commute
    );
    assert_eq!(
        table.cell(Relation::Same, ChangeKind::Add, ChangeKind::Remove),
        Composition::Conflict
    );
}
