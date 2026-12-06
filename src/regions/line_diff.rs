use super::HunkLine;
use langspan_core::{LineRange, MAX_WRITTEN_RANGES};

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

/// Sorted, touching ranges joined, capped at `MAX_WRITTEN_RANGES` (past that,
/// one covering span).
pub(crate) fn joined(mut ranges: Vec<LineRange>) -> Vec<LineRange> {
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

/// Group context/removed/added steps starting at 0-based `base` into
/// `LineChange` runs.
pub(crate) fn push_runs(
    steps: impl IntoIterator<Item = HunkLine>,
    base: usize,
    out: &mut Vec<LineChange>,
) {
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
