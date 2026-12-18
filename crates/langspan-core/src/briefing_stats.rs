//! Which briefed files agents use (issue #43, step 1: measurement only),
//! read from the event log at query time: no counter is kept.
//!
//! Each delivered briefing records the paths it showed (`BriefingDelivered`
//! `paths`). When a session ends, each path a briefing named to it settles
//! once, by what the session did with the file after the first briefing that
//! named it, in event order (never by comparing clocks):
//!
//! - `written_after_read`: it read the file, then wrote it;
//! - `written_unread`: it wrote the file without a recorded read since;
//! - `read_only`: it read the file and never wrote it;
//! - `unopened`: it did neither.
//!
//! A file the session wrote that no briefing to it named is an
//! `unbriefed_write`. A session that has not ended settles nothing, and a
//! peek (`langspan brief`) records no delivery, so it settles nothing.
//! Counts say what sessions did after a briefing, not that the briefing
//! caused it; none is a time or token saving.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::briefing::{Briefing, PEER_LISTS, peer_paths};
use crate::{Event, RecordedEvent, SourceOrigin, WorkspaceId};

/// The most paths one delivery records as briefed.
pub const MAX_BRIEFED_PATHS: usize = 64;

/// The distinct paths `briefing` showed, sorted, at most `MAX_BRIEFED_PATHS`
/// (none when `shown` is false): what a peer works on, and the files this
/// session read that a peer has since edited.
pub(crate) fn briefed_paths(briefing: &Briefing, shown: bool) -> Vec<String> {
    if !shown {
        return Vec::new();
    }
    let mut paths: BTreeSet<&str> = briefing
        .stale_reads
        .iter()
        .map(|s| s.path.as_str())
        .collect();
    for peer in &briefing.peers {
        for kind in PEER_LISTS {
            paths.extend(peer_paths(peer, kind));
        }
    }
    paths
        .into_iter()
        .take(MAX_BRIEFED_PATHS)
        .map(String::from)
        .collect()
}

/// Paths one answer lists; the rest are counted in `omitted_paths`.
pub const BRIEFING_STATS_PATHS: usize = 200;

/// How the sessions a briefing named one path to settled it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PathOutcomes {
    pub path: String,
    pub written_after_read: u32,
    pub written_unread: u32,
    pub read_only: u32,
    pub unopened: u32,
}

impl PathOutcomes {
    fn briefed(&self) -> u32 {
        self.written_after_read + self.written_unread + self.read_only + self.unopened
    }
}

/// A file settled sessions wrote that no briefing to them named.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnbriefedWrite {
    pub path: String,
    pub sessions: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefingStats {
    pub workspace_id: String,
    /// Ended sessions of the workspace that were delivered a briefing.
    pub sessions: u32,
    /// Settled (session, path) pairs, and those where the session read or
    /// wrote the file: the share of briefed paths that were used is
    /// `used` out of `briefed`.
    pub briefed: u32,
    pub used: u32,
    /// Most-briefed paths first, then by path; at most
    /// `BRIEFING_STATS_PATHS`.
    pub paths: Vec<PathOutcomes>,
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub omitted_paths: u32,
    /// Most sessions first, then by path; at most `BRIEFING_STATS_PATHS`.
    pub unbriefed_writes: Vec<UnbriefedWrite>,
}

#[derive(Default)]
struct Run<'a> {
    briefed: BTreeMap<&'a str, Touch>,
    written: BTreeSet<&'a str>,
}

#[derive(Default, Clone, Copy)]
struct Touch {
    read: bool,
    wrote_after_read: bool,
    wrote: bool,
}

/// The statistics of `workspace_id` from `events`, oldest first.
pub fn briefing_stats(workspace_id: &WorkspaceId, events: &[RecordedEvent]) -> BriefingStats {
    let mut members = BTreeSet::new();
    let mut runs: BTreeMap<&str, Run<'_>> = BTreeMap::new();
    let mut settled: BTreeMap<&str, Run<'_>> = BTreeMap::new();
    for recorded in events {
        match &recorded.event {
            Event::SessionRegistered { session } if *workspace_id == session.workspace_id => {
                members.insert(session.session_id.as_str());
            }
            Event::BriefingDelivered {
                session_id, paths, ..
            } if members.contains(session_id.as_str()) => {
                let run = runs.entry(session_id).or_default();
                for path in paths {
                    run.briefed.entry(path.as_str()).or_default();
                }
            }
            Event::SourceObserved {
                session_id,
                files,
                origin,
                ..
            } if members.contains(session_id.as_str()) => {
                let run = runs.entry(session_id).or_default();
                for file in files {
                    let path = file.path.as_str();
                    if *origin == SourceOrigin::Write {
                        run.written.insert(path);
                    }
                    if let Some(touch) = run.briefed.get_mut(path) {
                        match origin {
                            SourceOrigin::Read => touch.read = true,
                            SourceOrigin::Write => {
                                touch.wrote = true;
                                touch.wrote_after_read |= touch.read;
                            }
                            SourceOrigin::Refused | SourceOrigin::Snapshot => {}
                        }
                    }
                }
            }
            Event::SessionEnded { session_id, .. } => {
                if let Some(run) = runs.remove(session_id.as_str()) {
                    settled.insert(session_id, run);
                }
            }
            _ => {}
        }
    }
    let mut by_path: BTreeMap<&str, PathOutcomes> = BTreeMap::new();
    let mut unbriefed: BTreeMap<&str, u32> = BTreeMap::new();
    let (mut sessions, mut briefed, mut used) = (0, 0, 0);
    for run in settled.values().filter(|run| !run.briefed.is_empty()) {
        sessions += 1;
        for (&path, touch) in &run.briefed {
            let row = by_path.entry(path).or_insert_with(|| PathOutcomes {
                path: path.into(),
                ..PathOutcomes::default()
            });
            briefed += 1;
            used += u32::from(touch.read || touch.wrote);
            *match (touch.wrote_after_read, touch.wrote, touch.read) {
                (true, _, _) => &mut row.written_after_read,
                (false, true, _) => &mut row.written_unread,
                (false, false, true) => &mut row.read_only,
                (false, false, false) => &mut row.unopened,
            } += 1;
        }
        for &path in run.written.iter().filter(|p| !run.briefed.contains_key(*p)) {
            *unbriefed.entry(path).or_default() += 1;
        }
    }
    let mut paths: Vec<PathOutcomes> = by_path.into_values().collect();
    paths.sort_by(|a, b| b.briefed().cmp(&a.briefed()).then(a.path.cmp(&b.path)));
    let omitted_paths =
        u32::try_from(paths.len().saturating_sub(BRIEFING_STATS_PATHS)).unwrap_or(u32::MAX);
    paths.truncate(BRIEFING_STATS_PATHS);
    let mut unbriefed_writes: Vec<UnbriefedWrite> = unbriefed
        .into_iter()
        .map(|(p, sessions)| UnbriefedWrite {
            path: p.into(),
            sessions,
        })
        .collect();
    unbriefed_writes.sort_by(|a, b| b.sessions.cmp(&a.sessions).then(a.path.cmp(&b.path)));
    unbriefed_writes.truncate(BRIEFING_STATS_PATHS);
    BriefingStats {
        workspace_id: workspace_id.to_string(),
        sessions,
        briefed,
        used,
        paths,
        omitted_paths,
        unbriefed_writes,
    }
}
