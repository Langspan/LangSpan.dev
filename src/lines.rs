//! The lines an edit changes, and which of them other sessions wrote
//! recently according to the line journal, for line ownership ([ADR 0028]).
//!
//! Pure: the caller passes the file bytes its admission base was taken from.
//! Every answer is `None` ("may change any line") unless the edit applies
//! exactly as stated. Lines match the journal by content (ADR 0026).
//!
//! [ADR 0028]: ../docs/adr/0028-line-ownership.md

use crate::journal::{Entry, written_lines};
use crate::regions::{Edit, HunkLine, MAX_LOCATED_BYTES, Replacement, file_lines, hunk_places};
use langspan_core::{
    LINE_HORIZON_MS, LineRange, MAX_REGIONS, MAX_WRITTEN, MAX_WRITTEN_RANGES, WrittenLines,
};
use std::collections::BTreeMap;

/// Edit distance traced before a comparison calls the rest one change.
const MAX_DISTANCE: usize = 256;
/// Lines compared times distance traced, at most.
const MAX_WORK: usize = 4_000_000;
/// Bytes of compared lines times distance traced, at most.
const MAX_BYTE_WORK: usize = 64 * 1024 * 1024;

/// One run of changed lines: `removed` lines from 1-based `start` became
/// `added` lines (`removed == 0` inserts before `start`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineChange {
    pub start: u32,
    pub removed: u32,
    pub added: u32,
}

/// The lines a change set removes or replaces, in the version before it,
/// joined. An insertion changes no existing line.
pub(crate) fn changed_ranges(changes: &[LineChange]) -> Vec<LineRange> {
    joined(
        changes
            .iter()
            .filter(|c| c.removed > 0)
            .map(|c| LineRange {
                start_line: c.start,
                end_line: c.start + c.removed - 1,
            })
            .collect(),
    )
}

/// Sorted, touching ranges joined, capped at `MAX_WRITTEN_RANGES` (past that,
/// one covering span).
fn joined(mut ranges: Vec<LineRange>) -> Vec<LineRange> {
    ranges.sort();
    let mut out: Vec<LineRange> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start_line <= last.end_line.saturating_add(1) => {
                last.end_line = last.end_line.max(range.end_line);
            }
            _ => out.push(range),
        }
    }
    if out.len() > MAX_WRITTEN_RANGES
        && let (Some(first), Some(last)) = (out.first(), out.last())
    {
        out = vec![LineRange {
            start_line: first.start_line,
            end_line: last.end_line,
        }];
    }
    out
}

/// Lines of `base` that `changed` (`None`: any) removes/replaces and another
/// session's journaled write added within `LINE_HORIZON_MS` of `now_ms`,
/// newest writer first. A writer with unknown lines is named empty if any
/// line changes.
pub(crate) fn overwritten(
    entries: &[Entry],
    session_id: &str,
    path: &str,
    base: &[u8],
    changed: Option<&[LineRange]>,
    now_ms: u64,
) -> Vec<WrittenLines> {
    let recent: Vec<Entry> = entries
        .iter()
        .filter(|e| {
            e.path == path
                && e.session_id != session_id
                && now_ms.saturating_sub(e.at_ms) <= LINE_HORIZON_MS
        })
        .cloned()
        .collect();
    let lines: Vec<&[u8]> = base.split_inclusive(|&b| b == b'\n').collect();
    let changes = |line: usize| {
        changed.is_none_or(|ranges| {
            ranges
                .iter()
                .any(|r| r.start_line as usize <= line && line <= r.end_line as usize)
        })
    };
    let mut found: BTreeMap<String, (Vec<LineRange>, u64)> = BTreeMap::new();
    for written in written_lines(&recent, path, base) {
        let trivial = written
            .line
            .checked_sub(1)
            .and_then(|i| lines.get(i))
            .is_none_or(|line| line.iter().filter(|b| b.is_ascii_alphanumeric()).count() < 3);
        if !changes(written.line) || trivial {
            continue;
        }
        let number = u32::try_from(written.line).unwrap_or(u32::MAX);
        let slot = found.entry(written.session_id).or_default();
        slot.0.push(LineRange {
            start_line: number,
            end_line: number,
        });
        slot.1 = slot.1.max(written.at_ms);
    }
    if (1..=lines.len()).any(changes) {
        for entry in recent.iter().filter(|e| e.lines.is_none()) {
            let slot = found.entry(entry.session_id.clone()).or_default();
            slot.1 = slot.1.max(entry.at_ms);
        }
    }
    let mut out: Vec<WrittenLines> = found
        .into_iter()
        .map(|(session_id, (ranges, at))| WrittenLines {
            path: path.to_owned(),
            session_id,
            lines: joined(ranges),
            age_ms: now_ms.saturating_sub(at),
        })
        .collect();
    out.sort_by_key(|entry| entry.age_ms);
    out.truncate(MAX_WRITTEN);
    out
}

/// Group context/removed/added steps starting at 0-based `base` into
/// `LineChange` runs.
fn push_runs(steps: impl IntoIterator<Item = HunkLine>, base: usize, out: &mut Vec<LineChange>) {
    let mut position = base;
    let mut open: Option<(usize, u32, u32)> = None;
    let flush = |run: (usize, u32, u32)| LineChange {
        start: u32::try_from(run.0 + 1).unwrap_or(u32::MAX),
        removed: run.1,
        added: run.2,
    };
    for kind in steps {
        match kind {
            HunkLine::Context => {
                out.extend(open.take().map(flush));
                position += 1;
            }
            HunkLine::Removed => {
                open.get_or_insert((position, 0, 0)).1 += 1;
                position += 1;
            }
            HunkLine::Added => open.get_or_insert((position, 0, 0)).2 += 1,
        }
    }
    out.extend(open.map(flush));
}

/// The line changes `edit` makes to `before` (`None`: file absent), in file
/// order, or `None` when they cannot be stated exactly.
pub(crate) fn changes(before: Option<&[u8]>, edit: &Edit) -> Option<Vec<LineChange>> {
    let content = match before {
        Some(bytes) if bytes.len() <= MAX_LOCATED_BYTES => std::str::from_utf8(bytes).ok()?,
        None if matches!(edit, Edit::Write(_)) => "",
        _ => return None,
    };
    let changes = match edit {
        Edit::Replace(replacements) => compared(content, &replaced(content, replacements)?)?,
        Edit::Write(after) if after.len() <= MAX_LOCATED_BYTES => compared(content, after)?,
        Edit::Write(_) => return None,
        Edit::Hunks(hunks) => {
            let mut changes = Vec::new();
            for (hunk, (at, placed)) in hunks.iter().zip(hunk_places(content, hunks)?) {
                let stated = hunk
                    .lines
                    .iter()
                    .filter(|(k, _)| *k != HunkLine::Added)
                    .count();
                if stated != placed {
                    return None;
                }
                push_runs(hunk.lines.iter().map(|(k, _)| *k), at, &mut changes);
            }
            let total = u32::try_from(file_lines(content).len()).ok()?;
            if changes
                .windows(2)
                .any(|w| matches!(w, [a, b] if b.start <= a.start || b.start < a.start + a.removed))
                || changes
                    .iter()
                    .any(|c| c.start + c.removed > total + 1 || c.start == 0)
            {
                return None;
            }
            changes
        }
    };
    (changes.len() <= MAX_REGIONS).then_some(changes)
}

/// Apply `replacements` in order as the host does: each `old` once, or every
/// occurrence with `replace_all`, bounded before allocation.
fn replaced(content: &str, replacements: &[Replacement]) -> Option<String> {
    if replacements.is_empty() || replacements.len() > MAX_REGIONS {
        return None;
    }
    let mut current = content.to_owned();
    for replacement in replacements {
        let old = replacement.old.as_str();
        if old.is_empty() {
            return None;
        }
        let count = current.matches(old).count();
        if count == 0 || (count > 1 && !replacement.replace_all) {
            return None;
        }
        replaced_size(current.len(), count, old.len(), replacement.new.len())?;
        current = current.replace(old, &replacement.new);
    }
    Some(current)
}

fn replaced_size(len: usize, count: usize, old: usize, new: usize) -> Option<usize> {
    len.checked_sub(count.checked_mul(old)?)?
        .checked_add(count.checked_mul(new)?)
        .filter(|size| *size <= MAX_LOCATED_BYTES)
}

/// Runs of differing lines between two versions (with terminators). Common
/// head and tail are stripped first; past `MAX_DISTANCE` or the work bound,
/// the middle is one change.
pub(crate) fn compared(before: &str, after: &str) -> Option<Vec<LineChange>> {
    let a: Vec<&str> = before.split_inclusive('\n').collect();
    let b: Vec<&str> = after.split_inclusive('\n').collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a_rest, b_rest) = (a.get(head..).unwrap_or(&[]), b.get(head..).unwrap_or(&[]));
    let tail = a_rest
        .iter()
        .rev()
        .zip(b_rest.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a = a_rest.get(..a_rest.len() - tail).unwrap_or(&[]);
    let b = b_rest.get(..b_rest.len() - tail).unwrap_or(&[]);
    let whole = || -> Option<Vec<LineChange>> {
        Some(vec![LineChange {
            start: u32::try_from(head + 1).ok()?,
            removed: u32::try_from(a.len()).ok()?,
            added: u32::try_from(b.len()).ok()?,
        }])
    };
    if a.is_empty() && b.is_empty() {
        return Some(Vec::new());
    }
    if a.is_empty() || b.is_empty() {
        return whole();
    }
    let bytes: usize = a.iter().chain(b).map(|line| line.len()).sum();
    let distance = MAX_DISTANCE
        .min(MAX_WORK / (a.len() + b.len()))
        .min(MAX_BYTE_WORK / bytes.max(1));
    let Some(script) = shortest_edit(a, b, distance) else {
        return whole();
    };
    let mut changes = Vec::new();
    push_runs(script, head, &mut changes);
    Some(changes)
}

/// Myers' greedy shortest edit script from `a` to `b`, or `None` past `limit`.
fn shortest_edit(a: &[&str], b: &[&str], limit: usize) -> Option<Vec<HunkLine>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let offset = limit as isize + 1;
    let get = |v: &[isize], k: isize| v.get((k + offset) as usize).copied().unwrap_or(0);
    let move_down =
        |v: &[isize], d: isize, k: isize| k == -d || (k != d && get(v, k - 1) < get(v, k + 1));
    let mut furthest = vec![0isize; 2 * limit + 3];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=limit as isize {
        trace.push(furthest.clone());
        let mut k = -d;
        while k <= d {
            let mut x = if move_down(&furthest, d, k) {
                get(&furthest, k + 1)
            } else {
                get(&furthest, k - 1) + 1
            };
            let mut y = x - k;
            while x < n && y < m && a.get(x as usize) == b.get(y as usize) {
                x += 1;
                y += 1;
            }
            if let Some(slot) = furthest.get_mut((k + offset) as usize) {
                *slot = x;
            }
            if x >= n && y >= m {
                let (mut x, mut y) = (n, m);
                let mut steps = Vec::new();
                for (d, prev) in trace.iter().enumerate().rev() {
                    let d = d as isize;
                    let k = x - y;
                    let prev_k = if move_down(prev, d, k) { k + 1 } else { k - 1 };
                    let prev_x = get(prev, prev_k);
                    let prev_y = prev_x - prev_k;
                    while x > prev_x && y > prev_y {
                        steps.push(HunkLine::Context);
                        x -= 1;
                        y -= 1;
                    }
                    if d > 0 {
                        steps.push(if x == prev_x {
                            HunkLine::Added
                        } else {
                            HunkLine::Removed
                        });
                    }
                    (x, y) = (prev_x, prev_y);
                }
                steps.reverse();
                return Some(steps);
            }
            k += 2;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::Hunk;

    fn c(start: u32, removed: u32, added: u32) -> LineChange {
        LineChange {
            start,
            removed,
            added,
        }
    }
    fn replace(old: &str, new: &str) -> Edit {
        Edit::Replace(vec![Replacement {
            old: old.into(),
            new: new.into(),
            replace_all: false,
        }])
    }
    const FILE: &str = "one\ntwo\nthree\nfour\nfive\n";
    const FILE_THREE: &str = "line 1\nline 2\nline 3\n";
    const NOW: u64 = 10 * LINE_HORIZON_MS;

    fn entry(session: &str, at_ms: u64, added: Option<&[&str]>) -> Entry {
        Entry {
            session_id: session.into(),
            path: "a.txt".into(),
            at_ms,
            after: langspan_core::FileState::Missing,
            lines: added.map(|added| crate::regions::line_keys::Lines {
                added: added
                    .iter()
                    .map(|line| crate::regions::line_keys::line_key(line.as_bytes()))
                    .collect(),
                removed: Vec::new(),
            }),
            partial: false,
            adopted_from: None,
        }
    }
    fn range(start_line: u32, end_line: u32) -> LineRange {
        LineRange {
            start_line,
            end_line,
        }
    }
    fn check(entries: &[Entry], session: &str, changed: Option<&[LineRange]>) -> Vec<WrittenLines> {
        overwritten(
            entries,
            session,
            "a.txt",
            FILE_THREE.as_bytes(),
            changed,
            NOW,
        )
    }

    #[test]
    fn an_edit_inside_one_line_changes_that_line() {
        assert_eq!(
            changes(Some(FILE.as_bytes()), &replace("hre", "HRE")),
            Some(vec![c(3, 1, 1)])
        );
    }

    #[test]
    fn an_insertion_changes_no_existing_line() {
        assert_eq!(
            changes(Some(FILE.as_bytes()), &replace("two\n", "two\nnew\n")),
            Some(vec![c(3, 0, 1)])
        );
    }

    #[test]
    fn a_multi_edit_far_apart_is_two_changes_not_one_span() {
        let edit = Edit::Replace(vec![
            Replacement {
                old: "one".into(),
                new: "1".into(),
                replace_all: false,
            },
            Replacement {
                old: "five".into(),
                new: "5\n6".into(),
                replace_all: false,
            },
        ]);
        assert_eq!(
            changes(Some(FILE.as_bytes()), &edit),
            Some(vec![c(1, 1, 1), c(5, 1, 2)])
        );
    }

    #[test]
    fn an_ambiguous_or_missing_old_string_is_not_located() {
        assert_eq!(changes(Some(b"a\na\n"), &replace("a", "b")), None);
        assert_eq!(changes(Some(FILE.as_bytes()), &replace("six", "6")), None);
    }

    #[test]
    fn a_whole_file_write_changes_only_the_lines_that_differ() {
        let after = "one\nTWO\nthree\nfour\nfive\nsix\n";
        assert_eq!(
            changes(Some(FILE.as_bytes()), &Edit::Write(after.into())),
            Some(vec![c(2, 1, 1), c(6, 0, 1)])
        );
        assert_eq!(
            changes(None, &Edit::Write("a\nb\n".into())),
            Some(vec![c(1, 0, 2)])
        );
    }

    #[test]
    fn a_codex_hunk_is_read_off_where_it_matches() {
        let hunk = Hunk {
            lines: vec![
                (HunkLine::Context, "two".into()),
                (HunkLine::Removed, "three".into()),
                (HunkLine::Added, "3".into()),
                (HunkLine::Context, "four".into()),
                (HunkLine::Added, "4.5".into()),
            ],
        };
        assert_eq!(
            changes(Some(FILE.as_bytes()), &Edit::Hunks(vec![hunk])),
            Some(vec![c(3, 1, 1), c(5, 0, 1)])
        );
    }

    #[test]
    fn a_hunk_placed_only_without_its_trailing_empty_lines_is_not_located() {
        let hunk = Hunk {
            lines: vec![
                (HunkLine::Context, "x".into()),
                (HunkLine::Removed, "".into()),
                (HunkLine::Added, "q".into()),
            ],
        };
        assert_eq!(changes(Some(b"x\nz\n"), &Edit::Hunks(vec![hunk])), None);
    }

    #[test]
    fn a_replacement_that_would_grow_past_the_bound_is_refused_before_it_is_made() {
        assert_eq!(
            replaced_size(MAX_LOCATED_BYTES, MAX_LOCATED_BYTES, 1, 1024),
            None
        );
        assert_eq!(replaced_size(10, usize::MAX, 1, 2), None);
        assert_eq!(replaced_size(10, 2, 1, 3), Some(14));
        let edit = Edit::Replace(vec![Replacement {
            old: "a".into(),
            new: "b".repeat(1024),
            replace_all: true,
        }]);
        assert_eq!(changes(Some("a".repeat(4096).as_bytes()), &edit), None);
    }

    #[test]
    fn a_changed_line_another_session_added_names_it_and_its_age() {
        let entries = [entry("alice", NOW - 2_000, Some(&["line 3\n"]))];
        let found = check(&entries, "bob", Some(&[range(2, 3)]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].session_id, "alice");
        assert_eq!(found[0].lines, [range(3, 3)]);
        assert_eq!(found[0].age_ms, 2_000);
        assert!(check(&entries, "alice", None).is_empty());
        assert!(check(&entries, "bob", Some(&[range(1, 2)])).is_empty());
        let old = [entry(
            "alice",
            NOW - LINE_HORIZON_MS - 1,
            Some(&["line 3\n"]),
        )];
        assert!(check(&old, "bob", None).is_empty());
    }

    #[test]
    fn every_writer_of_a_line_is_named_and_trivial_lines_name_nobody() {
        let file = "}\nshared line\n";
        let entries = [
            entry("alice", NOW - 5_000, Some(&["shared line\n", "}\n"])),
            entry("carol", NOW - 1_000, Some(&["shared line\n"])),
        ];
        let found = overwritten(&entries, "bob", "a.txt", file.as_bytes(), None, NOW);
        let named: Vec<_> = found
            .iter()
            .map(|e| (e.session_id.as_str(), e.lines.as_slice()))
            .collect();
        assert_eq!(
            named,
            [("carol", &[range(2, 2)][..]), ("alice", &[range(2, 2)][..])],
            "newest first; line 1 is a lone brace and names nobody"
        );
    }

    #[test]
    fn a_write_with_unknown_lines_names_its_writer_for_any_changed_line() {
        let entries = [entry("alice", NOW - 1_000, None)];
        let found = check(&entries, "bob", Some(&[range(1, 1)]));
        assert_eq!(found.len(), 1);
        assert!(found[0].lines.is_empty());
        assert!(check(&entries, "bob", Some(&[])).is_empty());
    }

    #[test]
    fn writers_are_bounded_newest_first() {
        let names: Vec<String> = (0..=MAX_WRITTEN).map(|i| format!("w{i:03}")).collect();
        let entries: Vec<Entry> = names
            .iter()
            .enumerate()
            .map(|(i, name)| entry(name, NOW - 100_000 + i as u64, None))
            .collect();
        let found = check(&entries, "bob", None);
        assert_eq!(found.len(), MAX_WRITTEN);
        assert_eq!(found[0].session_id, names[MAX_WRITTEN], "newest first");
        assert!(
            !found.iter().any(|e| e.session_id == names[0]),
            "oldest dropped"
        );
    }

    #[test]
    fn the_comparison_matches_a_brute_force_line_count_on_many_pairs() {
        let words = ["a\n", "b\n", "c\n", "d"];
        let mut seed = 7u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 33) as usize
        };
        for _ in 0..500 {
            let mut make = || {
                let len = next() % 7;
                let mut text: String = (0..len).map(|_| words[next() % 3]).collect();
                if next() % 4 == 0 {
                    text.push_str(words[3]);
                }
                text
            };
            let (before, after) = (make(), make());
            let found = compared(&before, &after).unwrap();
            let old: Vec<&str> = before.split_inclusive('\n').collect();
            let new: Vec<&str> = after.split_inclusive('\n').collect();
            let (mut rebuilt, mut taken) = (Vec::<&str>::new(), 0usize);
            for change in &found {
                let start = change.start as usize - 1;
                rebuilt.extend(&old[taken..start]);
                taken = start + change.removed as usize;
                let at = rebuilt.len();
                rebuilt.extend(&new[at..at + change.added as usize]);
            }
            rebuilt.extend(&old[taken..]);
            assert_eq!(rebuilt, new, "{before:?} -> {after:?}: {found:?}");
            let mut table = vec![vec![0usize; new.len() + 1]; old.len() + 1];
            for i in 0..=old.len() {
                for j in 0..=new.len() {
                    table[i][j] = if i == 0 || j == 0 {
                        i + j
                    } else if old[i - 1] == new[j - 1] {
                        table[i - 1][j - 1]
                    } else {
                        1 + table[i - 1][j].min(table[i][j - 1])
                    };
                }
            }
            let distance: usize = found.iter().map(|c| (c.removed + c.added) as usize).sum();
            assert_eq!(
                distance,
                table[old.len()][new.len()],
                "{before:?} -> {after:?}"
            );
        }
    }
}
