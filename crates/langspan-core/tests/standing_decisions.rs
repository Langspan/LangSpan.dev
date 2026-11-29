//! Standing decisions (issue #30): what a decision may hold, and which of
//! its lines a write reverses. Pure rules over constructed text.

use langspan_core::{
    DECISION_LINE_BYTES, ReversalKind, StandingDecision, reversals, validate_standing_decision,
};

const TYPES: &str = "export interface Upload {\n  upload_id: string,\n  name: string,\n}\n";

fn decision(keep: &[&str], avoid: &[&str]) -> StandingDecision {
    StandingDecision {
        decision_id: "dec-1".into(),
        workspace_id: "demo".into(),
        author: Some("alice".into()),
        text: "The field is upload_id, not uploadId.".into(),
        paths: vec!["src/types.ts".into()],
        keep: keep.iter().map(|line| (*line).into()).collect(),
        avoid: avoid.iter().map(|line| (*line).into()).collect(),
    }
}

#[test]
fn an_added_avoid_line_is_reversed_at_its_line() {
    let after = TYPES.replace(
        "  name: string,\n",
        "  uploadId: string,\n  name: string,\n",
    );
    let found = reversals(
        &decision(&[], &["  uploadId: string,"]),
        "src/types.ts",
        Some(TYPES),
        &after,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, ReversalKind::Avoid);
    assert_eq!(found[0].line, 3);
    assert_eq!(found[0].decision_id, "dec-1");
    assert_eq!(found[0].text, "  uploadId: string,");
}

#[test]
fn an_avoid_line_already_in_the_file_is_not_a_reversal() {
    let before = TYPES.replace("  name: string,\n", "  uploadId: string,\n");
    assert!(
        reversals(
            &decision(&[], &["  uploadId: string,"]),
            "src/types.ts",
            Some(&before),
            &before,
        )
        .is_empty()
    );
}

#[test]
fn a_second_copy_of_an_avoid_line_is_a_reversal_at_the_new_copy() {
    let before = "a\n  uploadId: string,\nb\n";
    let after = "a\n  uploadId: string,\nb\n  uploadId: string,\n";
    let found = reversals(
        &decision(&[], &["  uploadId: string,"]),
        "src/types.ts",
        Some(before),
        after,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 4);
}

#[test]
fn a_removed_keep_line_is_reversed_at_its_line_before_the_write() {
    let after = TYPES.replace("  upload_id: string,\n", "");
    let found = reversals(
        &decision(&["  upload_id: string,"], &[]),
        "src/types.ts",
        Some(TYPES),
        &after,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, ReversalKind::Keep);
    assert_eq!(found[0].line, 2);
}

#[test]
fn a_keep_line_that_moves_or_stays_is_not_reversed() {
    let moved = "export interface Upload {\n  name: string,\n  upload_id: string,\n}\n";
    let keep = decision(&["  upload_id: string,"], &[]);
    assert!(reversals(&keep, "src/types.ts", Some(TYPES), moved).is_empty());
    assert!(reversals(&keep, "src/types.ts", Some(TYPES), TYPES).is_empty());
}

#[test]
fn removing_one_of_two_copies_of_a_keep_line_names_the_removed_copy() {
    let before = "x\nkeep me\ny\nkeep me\n";
    let after = "x\nkeep me\ny\n";
    let found = reversals(
        &decision(&["keep me"], &[]),
        "src/types.ts",
        Some(before),
        after,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 4);
}

#[test]
fn a_file_the_decision_does_not_name_is_never_reversed() {
    let after = "  uploadId: string,\n";
    let both = decision(&["  upload_id: string,"], &["  uploadId: string,"]);
    assert!(reversals(&both, "src/other.ts", Some(TYPES), after).is_empty());
}

#[test]
fn a_new_file_adding_an_avoid_line_is_reversed() {
    let found = reversals(
        &decision(&[], &["  uploadId: string,"]),
        "src/types.ts",
        None,
        "  uploadId: string,\n",
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].line, 1);
}

#[test]
fn line_terminators_do_not_change_what_a_line_is() {
    let avoid = decision(&[], &["  uploadId: string,"]);
    // A last line without a newline, and a CRLF file.
    let found = reversals(
        &avoid,
        "src/types.ts",
        Some("a\n"),
        "a\n  uploadId: string,",
    );
    assert_eq!(found.len(), 1);
    let found = reversals(
        &avoid,
        "src/types.ts",
        Some("a\r\n"),
        "a\r\n  uploadId: string,\r\n",
    );
    assert_eq!(found.len(), 1);
    // A longer line that merely contains it is another line.
    let found = reversals(
        &avoid,
        "src/types.ts",
        Some("a\n"),
        "a\n  uploadId: string, // x\n",
    );
    assert!(found.is_empty());
}

#[test]
fn a_decision_holds_between_one_and_four_lines_of_each_kind() {
    assert!(validate_standing_decision(&decision(&["a"], &[])).is_ok());
    assert!(validate_standing_decision(&decision(&[], &["a", "b", "c", "d"])).is_ok());
    assert!(validate_standing_decision(&decision(&[], &[])).is_err());
    assert!(validate_standing_decision(&decision(&[], &["a", "b", "c", "d", "e"])).is_err());
    assert!(validate_standing_decision(&decision(&["a", "b", "c", "d", "e"], &[])).is_err());
}

#[test]
fn a_decision_refuses_what_could_not_be_compared_or_quoted() {
    let long = "x".repeat(DECISION_LINE_BYTES + 1);
    for bad in [
        decision(&[""], &[]),
        decision(&["   "], &[]),
        decision(&[&long], &[]),
        decision(&["two\nlines"], &[]),
        decision(&["a", "a"], &[]),
        decision(&["a"], &["a"]),
    ] {
        let refused = validate_standing_decision(&bad).expect_err("invalid");
        assert_eq!(refused.code, "invalid_decision");
    }
    assert!(
        validate_standing_decision(&decision(&[&"x".repeat(DECISION_LINE_BYTES)], &[])).is_ok()
    );
    // A tab is source text; the text of the decision is one line.
    assert!(validate_standing_decision(&decision(&["\tindented"], &[])).is_ok());
    let mut text = decision(&["a"], &[]);
    text.text = "two\nlines".into();
    assert!(validate_standing_decision(&text).is_err());
    text.text = "x".repeat(401);
    assert!(validate_standing_decision(&text).is_err());
}

#[test]
fn a_decision_names_one_to_eight_sorted_files() {
    let mut none = decision(&["a"], &[]);
    none.paths.clear();
    assert!(validate_standing_decision(&none).is_err());
    let mut unsorted = decision(&["a"], &[]);
    unsorted.paths = vec!["b.ts".into(), "a.ts".into()];
    assert!(validate_standing_decision(&unsorted).is_err());
    let mut nine = decision(&["a"], &[]);
    nine.paths = (0..9).map(|n| format!("f{n}.ts")).collect();
    assert!(validate_standing_decision(&nine).is_err());
    let mut eight = decision(&["a"], &[]);
    eight.paths = (0..8).map(|n| format!("f{n}.ts")).collect();
    assert!(validate_standing_decision(&eight).is_ok());
}
