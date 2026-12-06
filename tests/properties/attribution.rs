//! Properties of hunk splitting between sessions in
//! `src/ownership/attribution.rs` (issue #106). Compiled into the library's
//! tests from `src/ownership/attribution.rs`, as `pieces` and `cut` are
//! private to the crate.
//!
//! - `pieces` splits a hunk if and only if a single alternating order of runs
//!   maximizes paired (remove+add) pieces; otherwise it refuses with `ORDER`.
//! - `cut` loses and duplicates no removed line, added line, or body line,
//!   and applying all pieces reproduces the full diff while applying one
//!   session's pieces applies only that session's changes in place.

use super::super::commit_diff::{
    FileDiff, Hunk, Piece, apply_exactly, body_lines, in_one_order, parse_diff,
};
use super::*;
use crate::regions::line_keys::{Lines, line_key};
use proptest::prelude::*;

// Each property module of the library loads its own copy.
#[allow(dead_code, clippy::duplicate_mod)]
#[path = "generators.rs"]
mod generators;

use generators as g;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/attribution.txt"
        ),
        256,
    )
}

fn side_strategy() -> impl Strategy<Value = Side> {
    prop_oneof![Just(Side::Mine), Just(Side::Theirs)]
}

fn flip(side: Side) -> Side {
    match side {
        Side::Mine => Side::Theirs,
        Side::Theirs => Side::Mine,
    }
}

/// A sequence of `0..=6` strictly alternating runs, each of length `1..=4`,
/// expanded to one `Side` per line.
fn side_sequence() -> impl Strategy<Value = Vec<Side>> {
    (side_strategy(), prop::collection::vec(1_usize..=4, 0..=6)).prop_map(|(first, lengths)| {
        let mut out = Vec::new();
        let mut cur = first;
        for len in lengths {
            out.extend(std::iter::repeat_n(cur, len));
            cur = flip(cur);
        }
        out
    })
}

type Layout = Vec<(Side, usize, usize)>;

/// Independent reference enumerator over every valid alternating run-pairing
/// of `r` and `a`, returning `(max_pairs, all_optimal_layouts)`.
fn optimal_layouts(r: &[(Side, usize)], a: &[(Side, usize)]) -> (usize, Vec<Layout>) {
    #[allow(clippy::too_many_arguments)]
    fn visit(
        r: &[(Side, usize)],
        a: &[(Side, usize)],
        i: usize,
        j: usize,
        last: Option<Side>,
        cur: &mut Layout,
        pairs: usize,
        best_pairs: &mut usize,
        best: &mut Vec<Layout>,
    ) {
        if i == r.len() && j == a.len() {
            if best.is_empty() || pairs > *best_pairs {
                *best_pairs = pairs;
                best.clear();
                best.push(cur.clone());
            } else if pairs == *best_pairs {
                best.push(cur.clone());
            }
            return;
        }
        for side in [Side::Mine, Side::Theirs] {
            if last == Some(side) {
                continue;
            }
            let can_r = r.get(i).is_some_and(|&(s, _)| s == side);
            let can_a = a.get(j).is_some_and(|&(s, _)| s == side);
            for (take_r, take_a) in [(true, true), (true, false), (false, true)] {
                if (take_r && !can_r) || (take_a && !can_a) {
                    continue;
                }
                let rc = if take_r { r[i].1 } else { 0 };
                let ac = if take_a { a[j].1 } else { 0 };
                cur.push((side, rc, ac));
                visit(
                    r,
                    a,
                    i + usize::from(take_r),
                    j + usize::from(take_a),
                    Some(side),
                    cur,
                    pairs + usize::from(take_r && take_a),
                    best_pairs,
                    best,
                );
                cur.pop();
            }
        }
    }
    let mut best_pairs = 0;
    let mut best = Vec::new();
    let mut cur = Vec::new();
    visit(r, a, 0, 0, None, &mut cur, 0, &mut best_pairs, &mut best);
    (best_pairs, best)
}

/// Fixture holding a parsed single-hunk `FileDiff`, its base and after file
/// bytes, each removed/added line's raw bytes, and matching journal entries.
struct HunkCase {
    base: Vec<u8>,
    after: Vec<u8>,
    prefix: Vec<u8>,
    suffix: Vec<u8>,
    removed_lines: Vec<Vec<u8>>,
    added_lines: Vec<Vec<u8>>,
    file: FileDiff,
    entries: Vec<Entry>,
}

fn build_hunk_case(
    removed_sides: &[Side],
    added_sides: &[Side],
    prefix_len: usize,
    suffix_len: usize,
    no_trailing_newline: bool,
) -> HunkCase {
    let prefix_lines: Vec<Vec<u8>> = (0..prefix_len)
        .map(|i| format!("ctx-before-{i}\n").into_bytes())
        .collect();
    let suffix_lines: Vec<Vec<u8>> = (0..suffix_len)
        .map(|i| format!("ctx-after-{i}\n").into_bytes())
        .collect();
    let mut removed_lines: Vec<Vec<u8>> = (0..removed_sides.len())
        .map(|i| format!("old-line-{i}\n").into_bytes())
        .collect();
    let mut added_lines: Vec<Vec<u8>> = (0..added_sides.len())
        .map(|i| format!("new-line-{i}\n").into_bytes())
        .collect();

    let trim_old = suffix_len == 0 && no_trailing_newline && !removed_lines.is_empty();
    let trim_new = suffix_len == 0 && no_trailing_newline && !added_lines.is_empty();
    if trim_old && let Some(last) = removed_lines.last_mut() {
        last.pop();
    }
    if trim_new && let Some(last) = added_lines.last_mut() {
        last.pop();
    }

    let prefix: Vec<u8> = prefix_lines.iter().flatten().copied().collect();
    let suffix: Vec<u8> = suffix_lines.iter().flatten().copied().collect();
    let mut base = prefix.clone();
    for line in &removed_lines {
        base.extend_from_slice(line);
    }
    base.extend_from_slice(&suffix);

    let mut after = prefix.clone();
    for line in &added_lines {
        after.extend_from_slice(line);
    }
    after.extend_from_slice(&suffix);

    let old_len = removed_lines.len();
    let new_len = added_lines.len();
    let old_start = if old_len == 0 {
        prefix_len
    } else {
        prefix_len + 1
    };
    let new_start = if new_len == 0 {
        prefix_len
    } else {
        prefix_len + 1
    };

    let mut diff = format!(
        "diff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -{old_start},{old_len} +{new_start},{new_len} @@\n"
    )
    .into_bytes();
    for (idx, line) in removed_lines.iter().enumerate() {
        diff.push(b'-');
        diff.extend_from_slice(line);
        if trim_old && idx + 1 == removed_lines.len() {
            diff.extend_from_slice(b"\n\\ No newline at end of file\n");
        }
    }
    for (idx, line) in added_lines.iter().enumerate() {
        diff.push(b'+');
        diff.extend_from_slice(line);
        if trim_new && idx + 1 == added_lines.len() {
            diff.extend_from_slice(b"\n\\ No newline at end of file\n");
        }
    }
    let file = parse_diff(&diff)
        .expect("constructed unified diff parses")
        .remove(0);

    let entry_for = |session: &str, target: Side| Entry {
        session_id: session.into(),
        path: "f.txt".into(),
        at_ms: 1,
        after: FileState::Missing,
        lines: Some(Lines {
            added: added_lines
                .iter()
                .zip(added_sides)
                .filter(|&(_, &s)| s == target)
                .map(|(line, _)| line_key(line))
                .collect(),
            removed: removed_lines
                .iter()
                .zip(removed_sides)
                .filter(|&(_, &s)| s == target)
                .map(|(line, _)| line_key(line))
                .collect(),
        }),
        partial: false,
        adopted_from: None,
    };
    let entries = vec![entry_for("me", Side::Mine), entry_for("them", Side::Theirs)];

    HunkCase {
        base,
        after,
        prefix,
        suffix,
        removed_lines,
        added_lines,
        file,
        entries,
    }
}

/// Expected file bytes when only `selected` side's pieces of `layout` are applied.
fn expected_side_bytes(
    case: &HunkCase,
    layout: &[(Side, usize, usize)],
    selected: Side,
) -> Vec<u8> {
    let mut out = case.prefix.clone();
    let (mut rs, mut as_) = (0, 0);
    for &(side, rc, ac) in layout {
        if side == selected {
            for line in &case.added_lines[as_..as_ + ac] {
                out.extend_from_slice(line);
            }
        } else {
            for line in &case.removed_lines[rs..rs + rc] {
                out.extend_from_slice(line);
            }
        }
        rs += rc;
        as_ += ac;
    }
    out.extend_from_slice(&case.suffix);
    out
}

/// Check every line-conservation and application invariant of `cut` for `layout`.
fn check_cut_invariants(
    case: &HunkCase,
    layout: &[(Side, usize, usize)],
    has_mine: bool,
    has_theirs: bool,
) -> Result<(), TestCaseError> {
    let orig: &Hunk = &case.file.hunks[0];
    let split = cut(orig, 0, layout);
    prop_assert_eq!(split.len(), layout.len());

    let mut all_removed = Vec::new();
    let mut all_added = Vec::new();
    let mut all_minus = Vec::new();
    let mut all_plus = Vec::new();
    let mut sum_old = 0_u32;
    let mut sum_new = 0_u32;

    for (piece, &(side, rc, ac)) in split.iter().zip(layout) {
        prop_assert_eq!(piece.piece, Some(Piece { of: 0, side }));
        prop_assert_eq!(piece.old_len as usize, rc);
        prop_assert_eq!(piece.new_len as usize, ac);
        prop_assert_eq!(piece.removed.len(), rc);
        prop_assert_eq!(piece.added.len(), ac);

        let lines = body_lines(&piece.body);
        prop_assert_eq!(lines.len(), rc + ac);
        let (minus, plus) = lines.split_at(rc);
        prop_assert!(minus.iter().all(|l| l.first() == Some(&b'-')));
        prop_assert!(plus.iter().all(|l| l.first() == Some(&b'+')));

        all_removed.extend(piece.removed.iter().cloned());
        all_added.extend(piece.added.iter().cloned());
        all_minus.extend(minus.iter().copied());
        all_plus.extend(plus.iter().copied());
        sum_old += piece.old_len;
        sum_new += piece.new_len;
    }

    // No line lost, duplicated, or reordered in keys, lengths, or diff body.
    prop_assert_eq!(&all_removed, &orig.removed);
    prop_assert_eq!(&all_added, &orig.added);
    prop_assert_eq!(sum_old, orig.old_len);
    prop_assert_eq!(sum_new, orig.new_len);

    let orig_lines = body_lines(&orig.body);
    let (orig_minus, orig_plus) = orig_lines.split_at(orig.removed.len());
    prop_assert_eq!(all_minus, orig_minus);
    prop_assert_eq!(all_plus, orig_plus);

    // Applying every piece reproduces the full diff byte-for-byte.
    let mut split_file = case.file.clone();
    split_file.hunks = split.clone();
    let all_indices: Vec<usize> = (0..split_file.hunks.len()).collect();
    prop_assert_eq!(
        apply_exactly(&case.base, &split_file, &all_indices),
        Ok(case.after.clone())
    );

    if has_mine && has_theirs {
        let indices_for = |target: Side| -> Vec<usize> {
            layout
                .iter()
                .enumerate()
                .filter_map(|(idx, &(s, _, _))| (s == target).then_some(idx))
                .collect()
        };
        let mine_idx = indices_for(Side::Mine);
        let theirs_idx = indices_for(Side::Theirs);

        prop_assert_eq!(in_one_order(&split_file, &mine_idx), Ok(()));
        prop_assert_eq!(in_one_order(&split_file, &theirs_idx), Ok(()));
        prop_assert_eq!(
            apply_exactly(&case.base, &split_file, &mine_idx),
            Ok(expected_side_bytes(case, layout, Side::Mine))
        );
        prop_assert_eq!(
            apply_exactly(&case.base, &split_file, &theirs_idx),
            Ok(expected_side_bytes(case, layout, Side::Theirs))
        );

        // End-to-end `split_between_sessions` produces the exact same pieces
        // and attributes each piece cleanly to its session.
        let claims = journal::by_file(&case.entries);
        let mut end_to_end = case.file.clone();
        let why = split_between_sessions("me", &mut end_to_end, claims.get("f.txt"));
        prop_assert_eq!(why, vec![None; layout.len()]);
        prop_assert_eq!(&end_to_end.hunks, &split);
        let them = Owner::Others(BTreeSet::from(["them".to_owned()]));
        for (piece, &(side, _, _)) in end_to_end.hunks.iter().zip(layout) {
            let expected_owner = match side {
                Side::Mine => Owner::Own,
                Side::Theirs => them.clone(),
            };
            prop_assert_eq!(hunk_owner("me", piece, claims.get("f.txt")), expected_owner);
        }
    }
    Ok(())
}

/// Adjacent alternating blocks of one unambiguous shape:
/// paired replacements (each block removes and adds), pure insertions,
/// or pure deletions.
#[derive(Debug, Clone)]
struct AdjacentBlocks {
    blocks: Vec<(Side, usize, usize)>,
}

fn adjacent_blocks() -> impl Strategy<Value = AdjacentBlocks> {
    let kind = prop_oneof![Just(0_u8), Just(1_u8), Just(2_u8)];
    (
        kind,
        side_strategy(),
        prop::collection::vec((1_usize..=3, 1_usize..=3), 2..=6),
    )
        .prop_map(|(kind, first, counts)| {
            let mut cur = first;
            let blocks = counts
                .into_iter()
                .map(|(r, a)| {
                    let block = match kind {
                        0 => (cur, r, a),
                        1 => (cur, 0, a),
                        _ => (cur, r, 0),
                    };
                    cur = flip(cur);
                    block
                })
                .collect();
            AdjacentBlocks { blocks }
        })
}

proptest! {
    #![proptest_config(config())]

    /// Issue #106: `pieces` matches the unique maximum-pair alternating order
    /// (and refuses with `ORDER` whenever two or more optimal orders exist);
    /// `cut` loses and duplicates no line and applies cleanly as a whole or
    /// per session.
    #[test]
    fn pieces_and_cut_preserve_every_line_and_reject_ambiguous_orders(
        removed in side_sequence(),
        added in side_sequence(),
        prefix_len in 0_usize..=4,
        suffix_len in 0_usize..=4,
        no_trailing_newline in any::<bool>(),
    ) {
        let r_runs = runs(&removed);
        let a_runs = runs(&added);
        let (_, expected) = optimal_layouts(&r_runs, &a_runs);
        let actual = pieces(&removed, &added);

        match expected.as_slice() {
            [] => prop_assert_eq!(actual, Err(REPLACED)),
            [only] => {
                let layout = actual.map_err(|err| {
                    TestCaseError::fail(format!("expected unique layout {only:?}, got Err({err})"))
                })?;
                prop_assert_eq!(&layout, only);

                // Every piece is non-empty, sides alternate, and expanding
                // counts reconstructs `removed` and `added` verbatim.
                prop_assert!(layout.iter().all(|&(_, rc, ac)| rc > 0 || ac > 0));
                prop_assert!(layout.windows(2).all(|pair| pair[0].0 != pair[1].0));
                let rebuilt_r: Vec<Side> = layout
                    .iter()
                    .flat_map(|&(s, rc, _)| std::iter::repeat_n(s, rc))
                    .collect();
                let rebuilt_a: Vec<Side> = layout
                    .iter()
                    .flat_map(|&(s, _, ac)| std::iter::repeat_n(s, ac))
                    .collect();
                prop_assert_eq!(rebuilt_r, removed.clone());
                prop_assert_eq!(rebuilt_a, added.clone());

                if !removed.is_empty() || !added.is_empty() {
                    let has_mine = removed.iter().chain(&added).any(|&s| s == Side::Mine);
                    let has_theirs = removed.iter().chain(&added).any(|&s| s == Side::Theirs);
                    let case = build_hunk_case(
                        &removed,
                        &added,
                        prefix_len,
                        suffix_len,
                        no_trailing_newline,
                    );
                    check_cut_invariants(&case, &layout, has_mine, has_theirs)?;
                }
            }
            many => {
                prop_assert_eq!(
                    actual,
                    Err(ORDER),
                    "multiple optimal orders {:?} must not be split",
                    many
                );
                let has_mine = removed.iter().chain(&added).any(|&s| s == Side::Mine);
                let has_theirs = removed.iter().chain(&added).any(|&s| s == Side::Theirs);
                if has_mine && has_theirs {
                    let case = build_hunk_case(
                        &removed,
                        &added,
                        prefix_len,
                        suffix_len,
                        no_trailing_newline,
                    );
                    let claims = journal::by_file(&case.entries);
                    let mut unsplit = case.file.clone();
                    let why = split_between_sessions("me", &mut unsplit, claims.get("f.txt"));
                    prop_assert_eq!(why, vec![Some(ORDER)]);
                    prop_assert_eq!(&unsplit.hunks, &case.file.hunks);
                }
            }
        }
    }

    /// Issue #106: adjacent alternating edits (paired modifications, pure
    /// insertions, or pure deletions) always split into their exact pieces
    /// without losing or duplicating any line.
    #[test]
    fn adjacent_session_edits_split_into_their_exact_pieces(
        adj in adjacent_blocks(),
        prefix_len in 0_usize..=4,
        suffix_len in 0_usize..=4,
        no_trailing_newline in any::<bool>(),
    ) {
        let removed: Vec<Side> = adj
            .blocks
            .iter()
            .flat_map(|&(s, rc, _)| std::iter::repeat_n(s, rc))
            .collect();
        let added: Vec<Side> = adj
            .blocks
            .iter()
            .flat_map(|&(s, _, ac)| std::iter::repeat_n(s, ac))
            .collect();
        let layout = pieces(&removed, &added).map_err(|err| {
            TestCaseError::fail(format!(
                "adjacent blocks {:?} failed to split: {err}",
                adj.blocks
            ))
        })?;
        prop_assert_eq!(&layout, &adj.blocks);

        let case = build_hunk_case(
            &removed,
            &added,
            prefix_len,
            suffix_len,
            no_trailing_newline,
        );
        check_cut_invariants(&case, &layout, true, true)?;
    }
}
