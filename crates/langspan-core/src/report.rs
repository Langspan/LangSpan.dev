//! Coordination report (roadmap H8/H9): per-session and per-host event counts
//! and post-refusal outcomes (`refusal_outcome`), placed on wall time as `today` does.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::dashboard::host_and_prefix;
use crate::refusal_outcome::Settler;
use crate::today::{Placement, before_anchor, event_facts};
use crate::{
    ANTIGRAVITY_HOST, CLAUDE_CODE_HOST, CODEX_HOST, CURSOR_HOST, ClockAnchor, Event, LeaseRelation,
    RecordedEvent, SHELL_TOOL, SourceOrigin, TodayWindow, ToolResult, is_false, is_zero,
};

/// Session rows one report lists, earliest first; excess rows count in `omitted_sessions`.
pub const REPORT_SESSIONS: usize = 16;
/// Host kind for sessions whose ID names none of the hooked hosts.
pub const OTHER_HOST: &str = "other";
/// Hooked hosts in listing order; unsupported hosts count as `other`.
const HOSTS: [&str; 4] = [CLAUDE_CODE_HOST, CODEX_HOST, CURSOR_HOST, ANTIGRAVITY_HOST];

/// What one session, or every session of one host kind, did in the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReportCounts {
    pub edits_admitted: u32,
    pub edits_base_unknown: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits_observed_unadmitted: Option<u32>,
    pub shell_writes_after: u32,
    pub reads_reported: u32,
    pub intents_set: u32,
    pub intents_ended: u32,
    pub intents_left_open: u32,
    pub refusals: BTreeMap<String, u32>,
    pub retried_unchanged: u32,
    pub briefings_delivered: u32,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refusal_outcomes: BTreeMap<String, u32>,
}

impl Default for ReportCounts {
    fn default() -> Self {
        Self {
            edits_admitted: 0,
            edits_base_unknown: 0,
            edits_observed_unadmitted: Some(0),
            shell_writes_after: 0,
            reads_reported: 0,
            intents_set: 0,
            intents_ended: 0,
            intents_left_open: 0,
            refusals: BTreeMap::new(),
            retried_unchanged: 0,
            briefings_delivered: 0,
            refusal_outcomes: BTreeMap::new(),
        }
    }
}

impl ReportCounts {
    /// Every refusal, whatever its kind.
    pub fn refusals_total(&self) -> u32 {
        self.refusals
            .values()
            .fold(0u32, |sum, &n| sum.saturating_add(n))
    }

    fn add(&mut self, other: &Self) {
        let sum = |a: &mut u32, b: u32| *a = a.saturating_add(b);
        sum(&mut self.edits_admitted, other.edits_admitted);
        sum(&mut self.edits_base_unknown, other.edits_base_unknown);
        self.edits_observed_unadmitted = self
            .edits_observed_unadmitted
            .zip(other.edits_observed_unadmitted)
            .map(|(a, b)| a.saturating_add(b));
        sum(&mut self.shell_writes_after, other.shell_writes_after);
        sum(&mut self.reads_reported, other.reads_reported);
        sum(&mut self.intents_set, other.intents_set);
        sum(&mut self.intents_ended, other.intents_ended);
        sum(&mut self.intents_left_open, other.intents_left_open);
        sum(&mut self.retried_unchanged, other.retried_unchanged);
        sum(&mut self.briefings_delivered, other.briefings_delivered);
        for (dst, src) in [
            (&mut self.refusals, &other.refusals),
            (&mut self.refusal_outcomes, &other.refusal_outcomes),
        ] {
            for (k, &v) in src {
                sum(dst.entry(k.clone()).or_default(), v);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReportSession {
    pub session_id: String,
    pub host: String,
    pub counts: ReportCounts,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReportHost {
    pub host: String,
    pub sessions: u32,
    pub counts: ReportCounts,
    /// Fields this host's hooks cannot supply (for Codex, `reads_reported`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_reported: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub workspace_id: String,
    pub window: TodayWindow,
    pub hosts: Vec<ReportHost>,
    pub sessions: Vec<ReportSession>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_sessions: u32,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub covered_from_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub undated: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
}

/// What a report is asked to cover.
pub struct ReportQuery<'a> {
    pub workspace_id: &'a str,
    pub window: TodayWindow,
    /// The newest events, oldest first.
    pub events: &'a [RecordedEvent],
    pub anchor: Option<ClockAnchor>,
    pub earlier: bool,
    pub retained_from_ms: Option<u64>,
    /// Sessions holding an intent just before `events` (`open_intents`).
    pub open_intents: &'a BTreeMap<String, String>,
    /// Each session's workspace just before `events` (`session_workspaces`).
    pub session_workspaces: &'a BTreeMap<String, String>,
    /// Present when the store folded only `REPORT_HISTORY_EVENTS` older events.
    pub known: Option<&'a ReportKnown>,
    pub refusal_window_ms: u64,
}

/// Cap on older intent/registration events folded before `events`.
pub const REPORT_HISTORY_EVENTS: usize = 10_000;

/// Sessions whose prior intent or workspace state was seen in partial history.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportKnown {
    pub intents: BTreeSet<String>,
    pub workspaces: BTreeSet<String>,
}

/// Fold one event into what is known, beside `open_intents` and `session_workspaces`.
pub fn known_sessions(known: &mut ReportKnown, event: &Event) {
    match event {
        Event::IntentSet { intent } => {
            known.intents.insert(intent.session_id.clone());
        }
        Event::IntentEnded { session_id } | Event::SessionEnded { session_id } => {
            known.intents.insert(session_id.clone());
        }
        Event::SessionRegistered { session } => {
            known.workspaces.insert(session.session_id.clone());
        }
        _ => {}
    }
}

/// Fold one event into each session's workspace, matching `State::sessions`.
pub fn session_workspaces(members: &mut BTreeMap<String, String>, event: &Event) {
    match event {
        Event::SessionRegistered { session } => {
            members.insert(session.session_id.clone(), session.workspace_id.clone());
        }
        Event::WorkspaceRemoved { workspace_id } => {
            members.retain(|_, workspace| workspace != workspace_id);
        }
        _ => {}
    }
}

fn named_workspace(event: &Event) -> Option<&str> {
    match event {
        Event::SessionRegistered { session } => Some(&session.workspace_id),
        Event::WriteRefused { workspace_id, .. } | Event::TurnReleased { workspace_id, .. } => {
            Some(workspace_id)
        }
        Event::CheckRecorded { check, .. } => Some(&check.workspace_id),
        Event::OperationObserved { observation } => Some(&observation.workspace_id),
        Event::LeaseGranted { lease } => Some(&lease.workspace_id),
        Event::IntentSet { intent } => Some(&intent.workspace_id),
        _ => None,
    }
}

/// Fold one event into open intents (`session -> workspace`), matching `State::intents`.
pub fn open_intents(open: &mut BTreeMap<String, String>, event: &Event) {
    match event {
        Event::IntentSet { intent } => {
            open.insert(intent.session_id.clone(), intent.workspace_id.clone());
        }
        Event::IntentEnded { session_id } | Event::SessionEnded { session_id } => {
            open.remove(session_id);
        }
        Event::WorkspaceRemoved { workspace_id } => {
            open.retain(|_, workspace| workspace != workspace_id);
        }
        _ => {}
    }
}

/// A session's host kind: the hooked host its ID names, or `OTHER_HOST`.
pub fn host_kind(session_id: &str) -> &'static str {
    let host = host_and_prefix(session_id).0;
    HOSTS
        .into_iter()
        .find(|&known| known == host)
        .unwrap_or(OTHER_HOST)
}

fn count_event(
    counts: &mut ReportCounts,
    event: &Event,
    session: &str,
    wall: u64,
    left_open: bool,
    refused: &mut BTreeSet<(String, String)>,
    settler: &mut Settler,
) {
    let one = |n: &mut u32| *n = n.saturating_add(1);
    match event {
        Event::LeaseGranted { lease } => {
            // A manual `admit` is not a host's tool call.
            if let Some(op) = &lease.operation {
                one(&mut counts.edits_admitted);
                if !lease.base_unknown.is_empty() {
                    one(&mut counts.edits_base_unknown);
                }
                if refused.remove(&(lease.session_id.clone(), op.input_digest.clone())) {
                    one(&mut counts.retried_unchanged);
                }
            }
        }
        Event::OperationObserved { observation } if observation.is_unadmitted_edit() => {
            if let Some(count) = &mut counts.edits_observed_unadmitted {
                one(count);
            }
        }
        Event::OperationObserved { observation }
            if observation.tool == SHELL_TOOL
                && observation.result == ToolResult::Succeeded
                && !observation.paths.is_empty()
                && matches!(
                    observation.lease_relation,
                    LeaseRelation::NotAdmitted
                        | LeaseRelation::ScopeMismatch
                        | LeaseRelation::InputMismatch
                ) =>
        {
            one(&mut counts.shell_writes_after);
        }
        Event::SourceObserved {
            origin: SourceOrigin::Read,
            ..
        } => one(&mut counts.reads_reported),
        Event::IntentSet { .. } => one(&mut counts.intents_set),
        Event::IntentEnded { .. } => one(&mut counts.intents_ended),
        Event::SessionEnded { .. } if left_open => one(&mut counts.intents_left_open),
        Event::WriteRefused {
            kind, input_digest, ..
        } => {
            one(counts.refusals.entry(kind.name().into()).or_default());
            if let Some(digest) = input_digest {
                refused.insert((session.into(), digest.clone()));
            }
            settler.open(event, host_kind(session) != CODEX_HOST, wall);
        }
        Event::BriefingDelivered { .. } => one(&mut counts.briefings_delivered),
        _ => {}
    }
}

/// Build the report. Pure: every time and every event is supplied.
pub fn report(query: &ReportQuery<'_>) -> Report {
    let window = query.window;
    let mut placement = Placement::new(query.anchor);
    let mut sessions: BTreeMap<String, (u64, ReportCounts)> = BTreeMap::new();
    let mut open = query.open_intents.clone();
    let mut members = query.session_workspaces.clone();
    let mut refused = BTreeSet::new();
    let mut known = query.known.cloned();
    let mut partial = false;
    let mut undated = 0u32;
    let mut settler = Settler::new(query.refusal_window_ms);
    for recorded in query.events {
        let event = &recorded.event;
        let wall = placement.place(event);
        settler.observe(event, wall);
        let session = match event {
            Event::BriefingDelivered { session_id, .. } => Some(session_id.as_str()),
            _ => event_facts(event).0,
        };
        let in_window = wall.is_some_and(|w| w >= window.from_ms && w <= window.to_ms);
        let event_ws = named_workspace(event)
            .or_else(|| session.and_then(|s| members.get(s)).map(String::as_str));
        let ours = event_ws == Some(query.workspace_id);
        let unknown = |set: fn(&ReportKnown) -> &BTreeSet<String>| {
            known
                .as_ref()
                .zip(session)
                .is_some_and(|(k, s)| !set(k).contains(s))
        };
        let workspace_unknown = named_workspace(event).is_none() && unknown(|k| &k.workspaces);
        let intent_unknown = matches!(event, Event::SessionEnded { .. }) && unknown(|k| &k.intents);
        session_workspaces(&mut members, event);
        let was_open = session.is_some_and(|s| open.contains_key(s));
        open_intents(&mut open, event);
        if let Some(k) = known.as_mut() {
            known_sessions(k, event);
        }
        if wall.is_none() && !before_anchor(event) {
            undated = undated.saturating_add(1);
        }
        if wall.is_some() && session.is_some() && in_window && workspace_unknown {
            partial = true;
            continue;
        }
        let (Some(wall), Some(session), true, true) = (wall, session, in_window, ours) else {
            continue;
        };
        partial |= intent_unknown;
        let (first_ms, counts) = sessions
            .entry(session.into())
            .or_insert_with(|| (wall, ReportCounts::default()));
        *first_ms = (*first_ms).min(wall);
        count_event(
            counts,
            event,
            session,
            wall,
            was_open && !intent_unknown,
            &mut refused,
            &mut settler,
        );
    }
    for (session, outcomes) in settler.finish(window.to_ms) {
        if let Some((_, counts)) = sessions.get_mut(&session) {
            for (outcome, count) in outcomes {
                counts.refusal_outcomes.insert(outcome.into(), count);
            }
        }
    }
    let mut hosts: BTreeMap<&'static str, ReportHost> = BTreeMap::new();
    let mut listed: Vec<(u64, ReportSession)> = sessions
        .into_iter()
        .map(|(session_id, (first_ms, counts))| {
            let host = host_kind(&session_id);
            let total = hosts.entry(host).or_insert_with(|| ReportHost {
                host: host.into(),
                sessions: 0,
                counts: ReportCounts::default(),
                not_reported: (host == CODEX_HOST)
                    .then(|| "reads_reported".into())
                    .into_iter()
                    .collect(),
            });
            total.sessions = total.sessions.saturating_add(1);
            total.counts.add(&counts);
            (
                first_ms,
                ReportSession {
                    session_id,
                    host: host.into(),
                    counts,
                },
            )
        })
        .collect();
    listed.sort_by(|(a_ms, a), (b_ms, b)| (a_ms, &a.session_id).cmp(&(b_ms, &b.session_id)));
    let omitted_sessions =
        u32::try_from(listed.len().saturating_sub(REPORT_SESSIONS)).unwrap_or(u32::MAX);
    listed.truncate(REPORT_SESSIONS);
    let mut hosts: Vec<ReportHost> = hosts.into_values().collect();
    hosts.sort_by_key(|h| {
        HOSTS
            .iter()
            .position(|&known| known == h.host)
            .unwrap_or(HOSTS.len())
    });
    let truncated = placement.truncated(query.earlier, query.retained_from_ms, window.from_ms);
    Report {
        workspace_id: query.workspace_id.into(),
        window,
        hosts,
        sessions: listed.into_iter().map(|(_, s)| s).collect(),
        omitted_sessions,
        truncated,
        covered_from_ms: truncated
            .then(|| placement.covered_from(query.retained_from_ms))
            .flatten(),
        undated,
        partial,
    }
}

impl Report {
    /// Drop session rows, last-listed first, until `fits` succeeds (host totals stay intact).
    pub fn shrink_until(&mut self, mut fits: impl FnMut(&Report) -> bool) {
        while !fits(self) && self.sessions.pop().is_some() {
            self.omitted_sessions = self.omitted_sessions.saturating_add(1);
        }
    }
}
