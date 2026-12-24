//! The answer `swarm view`, `swarm wait` and the overview read: the runs, this
//! machine's sessions, and what the store adds (recorded
//! denials and open collisions). Bounded, read-only and built from projected
//! state; its name on the wire is `dashboard`, after the page it once filled.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Collision, LivenessStatus, State};

/// Agent rows in one view, at most.
pub const DASHBOARD_AGENTS: usize = 50;
/// Rows in every other list, at most.
pub const DASHBOARD_ITEMS: usize = 20;
/// Files listed per row, at most, for each kind of file list.
const DASHBOARD_PATHS: usize = 8;
/// Characters of any one string shown, at most, before an ellipsis.
const DASHBOARD_TEXT: usize = 240;
/// Recorded events and receipts searched for denials, counting back from
/// the newest. Older denials are not shown.
pub const DENIAL_WINDOW: u32 = 5000;

/// Encoded bytes each section may take. Together, with the store's
/// additions, they stay well inside one 64 KiB transport frame.
const AGENT_BYTES: usize = 20 * 1024;
const SECTION_BYTES: usize = 3 * 1024;
const DENIAL_BYTES: usize = 3 * 1024;

/// What an agent is doing, in the order the answer lists them.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// Holds a current admission.
    Editing,
    /// Local, with recorded activity within the briefing horizon.
    Active,
    /// Local and registered in this daemon run, with no recent activity.
    Idle,
    /// The host reported the session over.
    Ended,
    /// The session's process was observed to have exited.
    Exited,
    /// Registered in an earlier daemon run and not seen since.
    EarlierRun,
}

/// One agent session of this machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentRow {
    /// `claude-code`, `codex`, or what the session ID names.
    pub host: String,
    /// The first characters of the host's session ID.
    pub session: String,
    /// The full logical session ID.
    pub session_id: Option<String>,
    pub workspace_id: String,
    pub task: Option<String>,
    pub intent: Option<String>,
    pub editing: Vec<String>,
    pub state: AgentState,
    /// Time since the session's last recorded activity in this run.
    pub active_age_ms: Option<u64>,
}

/// One recorded refusal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DenialRow {
    pub session_id: String,
    pub paths: Vec<String>,
    pub more_paths: u32,
    /// A conflict: the sessions holding the files.
    pub holders: Vec<String>,
    /// Absent when the record carries no time (conflicts) or one from an
    /// earlier daemon run.
    pub age_ms: Option<u64>,
}

/// A denial as the store recovered it, before bounding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenialRecord {
    pub session_id: String,
    pub paths: Vec<String>,
    pub holders: Vec<String>,
    pub at_ms: Option<u64>,
    pub generation: Option<u64>,
}

/// Recent refusals, newest first, from the last `window` recorded events
/// (stale-source refusals) and receipts (conflicts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Denials {
    pub conflicts: Vec<DenialRow>,
    pub more_conflicts: bool,
    pub stale_refusals: Vec<DenialRow>,
    pub more_stale_refusals: bool,
    pub window: u32,
}

/// The whole answer. Every list is bounded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Dashboard {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub swarms: Vec<crate::SwarmView>,
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub more_swarms: u32,
    pub agents: Vec<AgentRow>,
    /// Filled by the store; absent if it was not read.
    pub denials: Option<Denials>,
    /// Open collisions of every workspace, at most `COLLISIONS_OPEN`
    /// (roadmap B19). Filled by the store, from the log.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collisions: Vec<Collision>,
}

/// Bytes a string takes encoded as JSON, an upper bound.
fn encoded(text: &str) -> usize {
    2 + text
        .bytes()
        .map(|byte| match byte {
            b'"' | b'\\' => 2,
            0..=0x1f => 6,
            _ => 1,
        })
        .sum::<usize>()
}

fn encoded_all<'a>(texts: impl IntoIterator<Item = &'a String>) -> usize {
    texts.into_iter().map(|text| encoded(text) + 1).sum()
}

fn encoded_opt(text: &Option<String>) -> usize {
    text.as_deref().map_or(4, encoded)
}

fn encoded_strs(texts: &[&str]) -> usize {
    texts.iter().map(|text| encoded(text)).sum()
}

fn encoded_opts(texts: &[&Option<String>]) -> usize {
    texts.iter().map(|text| encoded_opt(text)).sum()
}

/// At most `DASHBOARD_TEXT` characters, cut with an ellipsis.
fn clip(text: &str) -> String {
    if text.chars().count() <= DASHBOARD_TEXT {
        return text.into();
    }
    let mut cut: String = text.chars().take(DASHBOARD_TEXT - 1).collect();
    cut.push('…');
    cut
}

fn clip_opt(text: Option<&String>) -> Option<String> {
    text.map(|text| clip(text))
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn current_age(state: &State, now_ms: u64, at_ms: u64, generation: u64) -> Option<u64> {
    (generation == state.generation).then(|| now_ms.saturating_sub(at_ms))
}

/// The first `limit` rows that fit in `bytes`, and how many were left out.
/// A row that does not fit ends the list, so the order is kept.
fn bounded<T>(
    rows: impl IntoIterator<Item = T>,
    limit: usize,
    bytes: usize,
    cost: impl Fn(&T) -> usize,
) -> (Vec<T>, u32) {
    let (mut kept, mut used, mut omitted) = (Vec::new(), 0usize, 0usize);
    let mut full = false;
    for row in rows {
        if !full && kept.len() < limit {
            used += cost(&row);
            if used <= bytes {
                kept.push(row);
                continue;
            }
            full = true;
        }
        omitted += 1;
    }
    (kept, count(omitted))
}

/// `host` and the first characters of the host's session ID.
fn host_and_prefix(session_id: &str) -> (String, String) {
    let (host, id) = session_id.split_once('.').unwrap_or(("agent", session_id));
    (
        host.chars().take(32).collect(),
        id.chars().take(8).collect(),
    )
}

fn clip_paths<S: AsRef<str>>(
    items: impl IntoIterator<Item = S>,
    limit: usize,
) -> (Vec<String>, u32) {
    let (mut kept, mut omitted) = (Vec::new(), 0usize);
    for item in items {
        if kept.len() < limit {
            kept.push(clip(item.as_ref()));
        } else {
            omitted += 1;
        }
    }
    (kept, count(omitted))
}

pub(crate) fn section<T>(
    rows: impl IntoIterator<Item = T>,
    cost: impl Fn(&T) -> usize,
) -> (Vec<T>, u32) {
    bounded(rows, DASHBOARD_ITEMS, SECTION_BYTES, cost)
}

fn agent_cost(row: &AgentRow) -> usize {
    250 + encoded_strs(&[&row.host, &row.session, &row.workspace_id])
        + encoded_opts(&[&row.session_id, &row.task, &row.intent])
        + encoded_all(&row.editing)
}

pub(crate) fn local_agent_state(
    state: &State,
    session: &crate::Session,
    now_ms: u64,
    editing: bool,
) -> AgentState {
    let id = &session.session_id;
    let liveness = state.session_liveness.get(id).map(|l| l.status);
    let active_age_ms = state
        .activity
        .get(id)
        .filter(|a| a.generation == state.generation)
        .map(|a| now_ms.saturating_sub(a.last_seen_ms()));
    if session.generation != state.generation {
        AgentState::EarlierRun
    } else if liveness == Some(LivenessStatus::Exited) {
        AgentState::Exited
    } else if state.activity.get(id).is_some_and(|a| a.ended) {
        AgentState::Ended
    } else if editing {
        AgentState::Editing
    } else if active_age_ms.is_some_and(|age| crate::replying::working(state, id, age)) {
        AgentState::Active
    } else {
        AgentState::Idle
    }
}

/// Every local session, current activity first.
fn agents(state: &State, now_ms: u64) -> Vec<AgentRow> {
    let mut held = crate::shared::held_paths(state, now_ms);
    let row = |session: &crate::Session| {
        let id = &session.session_id;
        let activity = state.activity.get(id);
        let editing = held.remove(id.as_str()).unwrap_or_default();
        let state_now = local_agent_state(state, session, now_ms, !editing.is_empty());
        let (host, prefix) = host_and_prefix(id);
        AgentRow {
            host,
            session: prefix,
            session_id: Some(clip(id)),
            workspace_id: clip(&session.workspace_id),
            task: clip_opt(activity.and_then(|a| a.summary.as_ref())),
            intent: clip_opt(
                state
                    .intents
                    .get(id)
                    .filter(|i| i.generation == state.generation && i.unexpired(now_ms))
                    .map(|i| &i.summary),
            ),
            editing: clip_paths(editing, DASHBOARD_PATHS).0,
            state: state_now,
            active_age_ms: activity
                .filter(|a| a.generation == state.generation)
                .map(|a| now_ms.saturating_sub(a.last_seen_ms())),
        }
    };
    let mut rows: Vec<AgentRow> = state.sessions.values().map(row).collect();
    rows.sort_by_key(|row| (row.state, row.active_age_ms.unwrap_or(u64::MAX)));
    rows
}

pub(crate) fn dashboard(state: &State, now_ms: u64) -> Dashboard {
    let (swarms, more_swarms) = crate::swarm::views(state, now_ms);
    Dashboard {
        swarms,
        more_swarms,
        agents: bounded(
            agents(state, now_ms),
            DASHBOARD_AGENTS,
            AGENT_BYTES,
            agent_cost,
        )
        .0,
        denials: None,
        collisions: Vec::new(),
    }
}

/// Bound the denials a store recovered, newest first, with every requester a
/// live conflict pauses, unbounded; `more_*` flags.
pub fn dashboard_denials(
    state: &State,
    now_ms: u64,
    conflicts: Vec<DenialRecord>,
    stale_refusals: Vec<DenialRecord>,
) -> (Denials, BTreeSet<String>) {
    let rows = |records: Vec<DenialRecord>| -> (Vec<DenialRow>, bool) {
        let (rows, omitted) = bounded(
            records.into_iter().map(|record| {
                let (paths, more_paths) = clip_paths(record.paths, 4);
                DenialRow {
                    session_id: clip(&record.session_id),
                    paths,
                    more_paths,
                    holders: clip_paths(&record.holders, 4).0,
                    age_ms: record
                        .at_ms
                        .zip(record.generation)
                        .and_then(|(at, g)| current_age(state, now_ms, at, g)),
                }
            }),
            DASHBOARD_ITEMS / 2,
            DENIAL_BYTES,
            |row| {
                100 + encoded(&row.session_id) + encoded_all(&row.paths) + encoded_all(&row.holders)
            },
        );
        (rows, omitted > 0)
    };
    let paused = crate::summary::conflict_waiters(state, now_ms, &conflicts);
    let (conflicts, more_conflicts) = rows(conflicts);
    let (stale_refusals, more_stale_refusals) = rows(stale_refusals);
    let denials = Denials {
        conflicts,
        more_conflicts,
        stale_refusals,
        more_stale_refusals,
        window: DENIAL_WINDOW,
    };
    (denials, paused)
}
