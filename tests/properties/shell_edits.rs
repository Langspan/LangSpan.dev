//! Properties of concurrent edit attribution for shell runs (issue #1).
//!
//! A shell command's writes are found by comparing the working tree before and
//! after it ran. Any file another session's hooked edit tool touched while the
//! command ran is never credited to the shell command: if the other session's
//! finished edit marks form one uninterrupted version chain from before the
//! run to after it, the change is theirs; otherwise it is unknown (contested).

use crate::generators as g;
use langspan::shell::{EditMark, MarkedFile, classify_edits};
use langspan_core::{FileKind, FileState};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/shell_edits.txt"
        ),
        256,
    )
}

fn version(id: u8) -> FileState {
    FileState::Present {
        digest: format!("{id:064x}"),
        kind: FileKind::Regular,
    }
}

#[derive(Debug, Clone)]
enum BreakKind {
    Unfinished,
    WrongStart,
    Gap,
    WrongEnd,
    MissingBefore,
    MissingCurrent,
    UnknownMarkBefore,
    UnknownMarkAfter,
}

#[derive(Debug, Clone)]
enum PathCase {
    /// No other session's edit mark names this path.
    Untouched,
    /// One to three finished marks chaining `before -> ... -> current`.
    CleanChain {
        steps: Vec<u8>,
        start_times: Vec<u64>,
    },
    /// One to three marks whose chain is broken or unfinished.
    Contested {
        steps: Vec<u8>,
        start_times: Vec<u64>,
        kind: BreakKind,
    },
}

fn break_kind() -> impl Strategy<Value = BreakKind> {
    prop_oneof![
        Just(BreakKind::Unfinished),
        Just(BreakKind::WrongStart),
        Just(BreakKind::Gap),
        Just(BreakKind::WrongEnd),
        Just(BreakKind::MissingBefore),
        Just(BreakKind::MissingCurrent),
        Just(BreakKind::UnknownMarkBefore),
        Just(BreakKind::UnknownMarkAfter),
    ]
}

fn path_case() -> impl Strategy<Value = PathCase> {
    let steps = prop::collection::vec(1_u8..200, 1..=3);
    let times = prop::collection::vec(10_u64..10_000, 1..=3);
    prop_oneof![
        Just(PathCase::Untouched),
        (steps.clone(), times.clone())
            .prop_map(|(steps, start_times)| PathCase::CleanChain { steps, start_times }),
        (steps, times, break_kind()).prop_map(|(steps, start_times, kind)| PathCase::Contested {
            steps,
            start_times,
            kind,
        }),
    ]
}

fn make_mark(
    session: &str,
    path: &str,
    started_ms: u64,
    finished_ms: Option<u64>,
    before: Option<FileState>,
    after: Option<FileState>,
) -> EditMark {
    let mut files = BTreeMap::new();
    files.insert(path.to_owned(), MarkedFile { before, after });
    EditMark {
        session_id: session.to_owned(),
        workspace: PathBuf::from("/repos/work"),
        started_ms,
        finished_ms,
        files,
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_shell_run_is_credited_only_with_paths_no_other_edit_mark_touched(
        cases in prop::collection::vec((g::session(), path_case()), 1..=6),
        reverse_marks in any::<bool>(),
    ) {
        let mut changed = Vec::new();
        let mut before_map: BTreeMap<String, Option<FileState>> = BTreeMap::new();
        let mut current_map: BTreeMap<String, Option<FileState>> = BTreeMap::new();
        let mut marks = Vec::new();
        let mut expected_theirs = BTreeSet::new();
        let mut expected_unknown = BTreeSet::new();
        let mut expected_credited = BTreeSet::new();

        for (index, (session, case)) in cases.into_iter().enumerate() {
            let path = format!("src/f{index}.rs");
            changed.push(path.clone());
            match case {
                PathCase::Untouched => {
                    before_map.insert(path.clone(), Some(version(0)));
                    current_map.insert(path.clone(), Some(version(250)));
                    expected_credited.insert(path);
                }
                PathCase::CleanChain { steps, start_times } => {
                    let count = steps.len();
                    let mut times: Vec<u64> = start_times.into_iter().take(count).collect();
                    while times.len() < count {
                        times.push(times.last().copied().unwrap_or(10) + 10);
                    }
                    times.sort_unstable();
                    // Strictly increasing timestamps so sorting by `started_ms`
                    // recovers the exact chain order regardless of input order.
                    for i in 1..times.len() {
                        if times[i] <= times[i - 1] {
                            times[i] = times[i - 1] + 1;
                        }
                    }
                    let mut prev = version(0);
                    before_map.insert(path.clone(), Some(prev.clone()));
                    for (step, &started_ms) in steps.iter().zip(&times) {
                        let next = version(*step);
                        marks.push(make_mark(
                            session,
                            &path,
                            started_ms,
                            Some(started_ms + 5),
                            Some(prev),
                            Some(next.clone()),
                        ));
                        prev = next;
                    }
                    current_map.insert(path.clone(), Some(prev));
                    expected_theirs.insert(path);
                }
                PathCase::Contested {
                    steps,
                    start_times,
                    kind,
                } => {
                    let count = match kind {
                        BreakKind::Gap => steps.len().max(2),
                        _ => steps.len(),
                    };
                    let mut chain_steps: Vec<u8> = steps.into_iter().take(count).collect();
                    while chain_steps.len() < count {
                        chain_steps.push(50);
                    }
                    let mut times: Vec<u64> = start_times.into_iter().take(count).collect();
                    while times.len() < count {
                        times.push(times.last().copied().unwrap_or(10) + 10);
                    }
                    times.sort_unstable();
                    for i in 1..times.len() {
                        if times[i] <= times[i - 1] {
                            times[i] = times[i - 1] + 1;
                        }
                    }
                    let mut prev = version(0);
                    let before_state = match kind {
                        BreakKind::MissingBefore => None,
                        BreakKind::WrongStart => Some(version(251)),
                        _ => Some(prev.clone()),
                    };
                    before_map.insert(path.clone(), before_state);
                    for (i, (&step, &started_ms)) in chain_steps.iter().zip(&times).enumerate() {
                        let next = version(step);
                        let mark_before = match (&kind, i) {
                            (BreakKind::UnknownMarkBefore, 0) => None,
                            (BreakKind::Gap, 1) => Some(version(252)),
                            _ => Some(prev.clone()),
                        };
                        let mark_after = match (&kind, i) {
                            (BreakKind::UnknownMarkAfter, idx) if idx + 1 == count => None,
                            _ => Some(next.clone()),
                        };
                        let finished_ms = match (&kind, i) {
                            (BreakKind::Unfinished, idx) if idx + 1 == count => None,
                            _ => Some(started_ms + 5),
                        };
                        marks.push(make_mark(
                            session,
                            &path,
                            started_ms,
                            finished_ms,
                            mark_before,
                            mark_after,
                        ));
                        prev = next;
                    }
                    let current_state = match kind {
                        BreakKind::MissingCurrent => None,
                        BreakKind::WrongEnd => Some(version(253)),
                        _ => Some(prev),
                    };
                    current_map.insert(path.clone(), current_state);
                    expected_unknown.insert(path);
                }
            }
        }

        if reverse_marks {
            marks.reverse();
        }

        let (theirs, unknown) = classify_edits(
            &marks,
            &changed,
            |path| before_map.get(path).cloned().flatten(),
            |path| current_map.get(path).cloned().flatten(),
        );

        let theirs_set: BTreeSet<String> = theirs.into_iter().collect();
        let unknown_set: BTreeSet<String> = unknown.into_iter().collect();
        let credited: BTreeSet<String> = changed
            .iter()
            .filter(|path| !theirs_set.contains(*path) && !unknown_set.contains(*path))
            .cloned()
            .collect();

        prop_assert!(theirs_set.is_disjoint(&unknown_set));
        prop_assert_eq!(theirs_set, expected_theirs);
        prop_assert_eq!(unknown_set, expected_unknown);
        prop_assert_eq!(credited, expected_credited);
    }
}
