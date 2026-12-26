use super::attribution::{Reading, Side};
use super::commit_diff::Hunk;
use super::journal::{self, Entry, FileLines};
use crate::fs::file_state::version_of;
use crate::ids::is_own;
use crate::regions::line_diff::compared;
use crate::regions::line_keys::{diff_lines, line_key};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const MAX_WRITES: usize = 64;

#[derive(Debug, Clone)]
struct Line {
    key: String,
    writers: BTreeSet<String>,
    head: Option<usize>,
    replaces: BTreeSet<usize>,
}

#[derive(Debug)]
pub(super) struct Placed {
    lines: Vec<Line>,
    head: Vec<(String, BTreeSet<String>)>,
}

fn keys(content: &[u8]) -> impl Iterator<Item = String> + '_ {
    content.split_inclusive(|byte| *byte == b'\n').map(line_key)
}

pub(super) fn placed(
    state_dir: &Path,
    root: &Path,
    path: &str,
    entries: &[Entry],
    reading: Reading,
) -> Option<Placed> {
    let mut writes: Vec<&Entry> = entries.iter().filter(|e| e.path == path).collect();
    writes.sort_by_key(|entry| entry.at_ms);
    let base = journal::head_content(root, path, reading.head, reading.deadline)?;
    let base_state = version_of(Some(&base));
    let start = writes
        .iter()
        .rposition(|entry| entry.after == base_state)
        .map_or(0, |at| at + 1);
    let writes = writes.get(start..)?;
    if writes.is_empty() || writes.len() > MAX_WRITES {
        return None;
    }
    let mut placed = Placed {
        lines: keys(&base)
            .enumerate()
            .map(|(at, key)| Line {
                key,
                writers: BTreeSet::new(),
                head: Some(at),
                replaces: BTreeSet::new(),
            })
            .collect(),
        head: keys(&base).map(|key| (key, BTreeSet::new())).collect(),
    };
    let mut before = base;
    for write in writes {
        let after = journal::kept_version(state_dir, &write.after)?;
        if write.partial || write.lines.is_none() || diff_lines(&before, &after) != write.lines {
            return None;
        }
        placed.apply(&before, &after, &write.session_id)?;
        before = after;
    }
    let now = journal::read_file(root, path)??;
    (now == before).then_some(placed)
}

impl Placed {
    fn apply(&mut self, before: &[u8], after: &[u8], writer: &str) -> Option<()> {
        let changes = compared(
            std::str::from_utf8(before).ok()?,
            std::str::from_utf8(after).ok()?,
        )?;
        let added: Vec<&[u8]> = after.split_inclusive(|byte| *byte == b'\n').collect();
        let old = std::mem::take(&mut self.lines);
        let mut lines = Vec::with_capacity(added.len());
        let (mut at, mut shift) = (0_usize, 0_isize);
        for change in changes {
            let start = (change.start as usize).checked_sub(1)?;
            let (removed, count) = (change.removed as usize, change.added as usize);
            lines.extend(old.get(at..start)?.iter().cloned());
            let mut writers = BTreeSet::from([writer.to_owned()]);
            let mut replaces = BTreeSet::new();
            for line in old.get(start..start + removed)? {
                replaces.extend(line.head.iter().chain(&line.replaces).copied());
                writers.extend(line.writers.iter().cloned());
            }
            for head in &replaces {
                self.head.get_mut(*head)?.1.extend(writers.iter().cloned());
            }
            let first = start.checked_add_signed(shift)?;
            for text in added.get(first..first + count)? {
                lines.push(Line {
                    key: line_key(text),
                    writers: writers.clone(),
                    head: None,
                    replaces: replaces.clone(),
                });
            }
            shift += count as isize - removed as isize;
            at = start + removed;
        }
        lines.extend(old.get(at..)?.iter().cloned());
        (lines.len() == added.len()).then(|| self.lines = lines)
    }

    pub(super) fn sides(
        &self,
        me: &str,
        hunk: &Hunk,
        path: &FileLines<'_>,
    ) -> Option<(Vec<Side>, Vec<Side>, Vec<bool>)> {
        let side = |own: bool| if own { Side::Mine } else { Side::Theirs };
        let first = |start: u32| (start as usize).checked_sub(1);
        let mut removed = Vec::with_capacity(hunk.removed.len());
        if !hunk.removed.is_empty() {
            let from = first(hunk.old_start)?;
            for (at, key) in hunk.removed.iter().enumerate() {
                let (_, by) = self.head.get(from + at).filter(|(head, _)| head == key)?;
                let own = by.iter().any(|s| is_own(me, s));
                if own == by.iter().any(|s| !is_own(me, s)) {
                    return None;
                }
                removed.push(side(own));
            }
        }
        let (mut added, mut both) = (Vec::new(), Vec::new());
        if !hunk.added.is_empty() {
            let from = first(hunk.new_start)?;
            for (at, key) in hunk.added.iter().enumerate() {
                let line = self.lines.get(from + at).filter(|line| line.key == *key)?;
                let by: BTreeSet<&String> = (line.replaces.iter())
                    .filter_map(|head| self.head.get(*head))
                    .flat_map(|(_, by)| by)
                    .chain(&line.writers)
                    .collect();
                let own = by.iter().any(|s| is_own(me, s));
                let theirs = by.iter().any(|s| !is_own(me, s));
                if !own && !theirs {
                    return None;
                }
                added.push(side(own && !theirs));
                both.push(own && theirs);
            }
        }
        let vouched = |claims: &BTreeMap<&str, BTreeSet<&str>>, keys: &[String], side: Side| {
            keys.iter().any(|key| {
                claims.get(key.as_str()).is_some_and(|by| {
                    !by.is_empty() && by.iter().all(|s| is_own(me, s) == (side == Side::Mine))
                })
            })
        };
        let runs_vouched = |sides: &[Side],
                            shared: &[bool],
                            keys: &[String],
                            claims: &BTreeMap<&str, BTreeSet<&str>>| {
            let mut at = 0;
            let marks: Vec<(Side, bool)> = sides
                .iter()
                .enumerate()
                .map(|(n, &s)| (s, shared.get(n).copied().unwrap_or(false)))
                .collect();
            marks.chunk_by(|a, b| a == b).all(|run| {
                let span = at..at + run.len();
                at += run.len();
                match run.first() {
                    Some(&(_, true)) => true,
                    Some(&(side, false)) => vouched(claims, keys.get(span).unwrap_or(&[]), side),
                    None => true,
                }
            })
        };
        (runs_vouched(&removed, &[], &hunk.removed, &path.removed)
            && runs_vouched(&added, &both, &hunk.added, &path.added))
        .then_some((removed, added, both))
    }
}
