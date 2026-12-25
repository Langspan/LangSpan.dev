//! The coordinator removes the edit marks no shell run can still need
//! (ADR 0011).

use super::{
    Clocks, DAY_MS, EditMark, KEPT_MS, RUN_LIFETIME_MS, Record, finished_folders, listing,
    loose_marks, marks_in, read_json, written_ms,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const EVERY_MS: u64 = 10_000;

/// A mark outside the finished folders, or a whole folder, as it was `written_ms`.
struct Seen {
    finished_ms: Option<u64>,
    written_ms: Option<u64>,
    until_boot_ms: u64,
}

pub(crate) struct EditTidier {
    state_dir: PathBuf,
    next_at: u64,
    seen: BTreeMap<PathBuf, Seen>,
}

impl EditTidier {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        Self {
            state_dir,
            next_at: 0,
            seen: BTreeMap::new(),
        }
    }

    pub(crate) fn tidy(&mut self, now: Clocks) {
        if now.boot_ms < self.next_at {
            return;
        }
        self.next_at = now.boot_ms + EVERY_MS;
        let mut known = std::mem::take(&mut self.seen);
        let folders =
            finished_folders(&self.state_dir).map(|(path, ended_ms)| (path, Some(ended_ms)));
        self.seen = loose_marks(&self.state_dir)
            .map(|path| (path, None))
            .chain(folders)
            .map(|(path, ended_ms)| {
                let seen = look(&path, ended_ms, known.remove(&path), now);
                (path, seen)
            })
            .collect();
        let is_kept = |seen: &Seen| now.boot_ms < seen.until_boot_ms;
        if self.seen.values().all(is_kept) {
            return;
        }
        let from = still_overlapped_from(&self.state_dir, now);
        self.seen.retain(|path, seen| {
            let is_needed = seen
                .finished_ms
                .zip(from)
                .is_some_and(|(at, from)| at >= from);
            is_kept(seen) || is_needed || !remove(path, seen.written_ms)
        });
    }
}

fn look(path: &Path, ended_ms: Option<u64>, known: Option<Seen>, now: Clocks) -> Seen {
    let written_ms = written_ms(path);
    if let Some(same) = known.filter(|seen| seen.written_ms == written_ms) {
        return same;
    }
    let finished_ms = ended_ms.or_else(|| read_json::<EditMark>(path)?.finished_ms);
    let age = now.day_ms.saturating_sub(written_ms.unwrap_or(now.day_ms));
    let kept = match finished_ms {
        Some(_) => KEPT_MS,
        None => DAY_MS.saturating_sub(age).max(KEPT_MS),
    };
    Seen {
        finished_ms,
        written_ms,
        until_boot_ms: now.boot_ms + kept,
    }
}

fn remove(path: &Path, written: Option<u64>) -> bool {
    let old: Vec<_> = marks_in(path).collect();
    if written_ms(path) != written {
        return false;
    }
    for mark in old {
        let _ = fs::remove_file(mark);
    }
    fs::remove_dir(path)
        .or_else(|_| fs::remove_file(path))
        .is_ok()
}

fn still_overlapped_from(state_dir: &Path, now: Clocks) -> Option<u64> {
    listing(state_dir)
        .iter()
        .filter_map(|(path, _, _)| read_json::<Record>(path))
        .filter(|run| run.finished_ms.is_none() || run.background)
        .filter(|run| now.boot_ms.abs_diff(run.started_clock_ms) < RUN_LIFETIME_MS)
        .map(|run| run.overlaps_from(now))
        .min()
}

#[cfg(test)]
#[path = "tidy_tests.rs"]
mod tests;
