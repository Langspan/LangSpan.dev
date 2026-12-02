//! What happened in one workspace since a point in its event log (roadmap C10):
//! landings, checks, interface changes, ended sessions, unacknowledged messages,
//! and teammates heard from. Pure and derived on request; nothing is stored.
//!
//! "Since away" starts after the last timed work of an interactive session before
//! the newest gap of at least `after_ms`; headless sessions do not break a gap.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::today::{Placement, event_facts, event_workspace};
use crate::{
    AttemptResult, CheckResult, ClockAnchor, Event, Recipient, RecordedEvent, Session, State,
    is_false, is_zero,
};

/// The most events one answer reads, newest first.
pub const SINCE_EVENTS: usize = 10_000;
/// Default "away" gap (2 hours) and maximum configurable gap (30 days).
pub const AWAY_AFTER_MS: u64 = 2 * 60 * 60 * 1000;
pub const MAX_AWAY_AFTER_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// Items kept per list; excess items are counted in `omitted`.
pub const SINCE_ITEMS: usize = 32;
/// Symbol names kept per interface change.
const SINCE_NAMES: usize = 8;

/// Where an answer starts.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SinceFrom {
    Seq { seq: u64 },
    Away { after_ms: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SinceLanding {
    pub onto: String,
    pub commit_oid: Option<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SinceFailure {
    pub name: String,
    pub exit_code: i32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub passed_since: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SinceChecks {
    pub passed: u32,
    pub failed: u32,
    pub latest_failure: Option<SinceFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SinceInterface {
    pub path: String,
    pub names: Vec<String>,
    pub by_session: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SinceMessage {
    pub message_id: String,
    pub from: Option<String>,
    pub to: Recipient,
}

/// What happened after `from_seq`, up to `to_seq`, oldest first per list.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Since {
    pub from_seq: u64,
    pub to_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ongoing: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    pub landings: Vec<SinceLanding>,
    pub checks: SinceChecks,
    pub interface_changes: Vec<SinceInterface>,
    pub sessions_ended: Vec<String>,
    pub messages_unacknowledged: Vec<SinceMessage>,
    pub teammates_heard: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u32,
}

/// What an answer is asked to cover.
pub struct SinceQuery<'a> {
    pub workspace_id: &'a str,
    pub from: SinceFrom,
    /// The newest events, oldest first, at most `SINCE_EVENTS`.
    pub events: &'a [RecordedEvent],
    pub anchor: Option<ClockAnchor>,
    pub earlier: bool,
    pub retained_from_ms: Option<u64>,
    pub wall_now_ms: u64,
}

/// Where the answer starts, how long the gap was, and whether it is ongoing.
#[derive(Default)]
struct Mark {
    from_seq: u64,
    away_ms: Option<u64>,
    ongoing: bool,
    unread: bool,
}

fn away_mark(state: &State, query: &SinceQuery<'_>, after_ms: u64) -> Option<Mark> {
    let mut placement = Placement::new(query.anchor);
    let registered: BTreeSet<&str> = query
        .events
        .iter()
        .filter_map(|r| match &r.event {
            Event::SessionRegistered { session } => Some(session.session_id.as_str()),
            _ => None,
        })
        .collect();
    let mut current: BTreeMap<&str, &Session> = BTreeMap::new();
    // Timed interactive work `(seq, wall_ms)` using the session's mode at that point.
    let mut work: Vec<(u64, u64)> = Vec::new();
    for recorded in query.events {
        let event = &recorded.event;
        placement.place(event);
        if let Event::SessionRegistered { session } = event {
            current.insert(&session.session_id, session);
        }
        let (session_id, time) = event_facts(event);
        let interactive = session_id
            .and_then(|id| {
                current.get(id).copied().or_else(|| {
                    (!registered.contains(id))
                        .then(|| state.sessions.get(id))
                        .flatten()
                })
            })
            .is_some_and(|s| s.workspace_id == query.workspace_id && !s.headless);
        if interactive
            && let Some(wall) =
                time.and_then(|(at_ms, generation)| placement.wall_of(at_ms, generation))
        {
            work.push((recorded.seq, wall));
        }
    }
    let now = query.wall_now_ms;
    if let Some((index, seq, gap)) = work.iter().enumerate().rev().find_map(|(i, &(seq, from))| {
        let to = work.get(i + 1).map_or(now, |next| next.1);
        let gap = to.saturating_sub(from);
        (gap >= after_ms).then_some((i, seq, gap))
    }) {
        return Some(Mark {
            from_seq: seq,
            away_ms: Some(gap),
            ongoing: index + 1 == work.len(),
            unread: false,
        });
    }
    if !work.is_empty() {
        return None;
    }
    // No interactive work in the read events: check whether unread older events predate the gap.
    let oldest = if query.earlier {
        placement
            .covered_from(None)
            .map(|first| first.max(query.retained_from_ms.unwrap_or(0)))
    } else {
        query.retained_from_ms
    }?;
    let gap = now.saturating_sub(oldest);
    (gap >= after_ms).then(|| Mark {
        from_seq: query.events.first().map_or(0, |r| r.seq.saturating_sub(1)),
        away_ms: Some(gap),
        ongoing: true,
        unread: true,
    })
}

/// Refuse a gap outside 1 ms to `MAX_AWAY_AFTER_MS`.
pub(crate) fn validate(from: Option<&SinceFrom>) -> Result<(), crate::CoreError> {
    match from {
        Some(SinceFrom::Away { after_ms }) if !(1..=MAX_AWAY_AFTER_MS).contains(after_ms) => {
            Err(crate::error(
                "invalid_away",
                "the gap that counts as away must be from 1 ms to 30 days; set LANGSPAN_AWAY_AFTER_MS to a number of milliseconds in that range",
            ))
        }
        _ => Ok(()),
    }
}

fn push<T>(omitted: &mut u32, list: &mut Vec<T>, item: T) {
    if list.len() < SINCE_ITEMS {
        list.push(item);
    } else {
        *omitted = omitted.saturating_add(1);
    }
}

/// What happened since the asked point, or `None` when "since away" finds no gap.
pub fn since(state: &State, query: &SinceQuery<'_>) -> Option<Since> {
    let mark = match query.from {
        SinceFrom::Seq { seq } => Mark {
            from_seq: seq,
            ..Mark::default()
        },
        SinceFrom::Away { after_ms } => away_mark(state, query, after_ms)?,
    };
    let from_seq = mark.from_seq;
    let to_seq = query
        .events
        .last()
        .map_or(from_seq, |r| r.seq.max(from_seq));
    let after = || query.events.iter().filter(move |r| r.seq > from_seq);
    // Sequence numbers have no gaps except retention, so fewer events means truncation.
    let read = u64::try_from(after().count()).unwrap_or(u64::MAX);
    let mut since = Since {
        from_seq,
        to_seq,
        away_ms: mark.away_ms,
        ongoing: mark.ongoing,
        truncated: mark.unread || read < to_seq - from_seq,
        ..Since::default()
    };
    let workspace_id = query.workspace_id;
    let held: BTreeSet<&str> = state
        .messages
        .get(workspace_id)
        .into_iter()
        .flatten()
        .filter(|m| !m.retracted)
        .map(|m| m.message_id.as_str())
        .collect();
    let mut turns: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut heard: BTreeSet<&str> = BTreeSet::new();
    for recorded in after() {
        let omitted = &mut since.omitted;
        match &recorded.event {
            Event::TurnTaken { turn } if turn.workspace_id == workspace_id => {
                turns.insert(&turn.turn_id, turn.session_id.as_deref());
            }
            Event::TurnReleased {
                workspace_id: id,
                onto,
                turn_id,
                attempts,
            } if id == workspace_id => {
                if let Some(last) = attempts
                    .last()
                    .filter(|last| matches!(last.result, AttemptResult::Landed {}))
                {
                    push(
                        omitted,
                        &mut since.landings,
                        SinceLanding {
                            onto: onto.clone(),
                            commit_oid: last.commit_oid.clone(),
                            session_id: turns
                                .get(turn_id.as_str())
                                .copied()
                                .flatten()
                                .map(Into::into),
                        },
                    );
                }
            }
            Event::CheckRecorded { check, .. } if check.workspace_id == workspace_id => {
                let checks = &mut since.checks;
                match check.result {
                    CheckResult::Passed {} => {
                        checks.passed = checks.passed.saturating_add(1);
                        if let Some(f) = checks
                            .latest_failure
                            .as_mut()
                            .filter(|f| f.name == check.name)
                        {
                            f.passed_since = true;
                        }
                    }
                    CheckResult::Failed { exit_code } => {
                        checks.failed = checks.failed.saturating_add(1);
                        checks.latest_failure = Some(SinceFailure {
                            name: check.name.clone(),
                            exit_code,
                            passed_since: false,
                        });
                    }
                    CheckResult::Inconclusive {} => {}
                }
            }
            Event::InterfaceChanged { notice } if notice.workspace_id == workspace_id => {
                let names: Vec<String> = notice
                    .changes
                    .iter()
                    .filter(|c| c.change != "added" && !c.private)
                    .map(|c| c.name.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .take(SINCE_NAMES)
                    .collect();
                if !names.is_empty() {
                    push(
                        omitted,
                        &mut since.interface_changes,
                        SinceInterface {
                            path: notice.path.clone(),
                            names,
                            by_session: notice.by_session.clone(),
                        },
                    );
                }
            }
            Event::SessionEnded { session_id }
                if event_workspace(state, &recorded.event) == Some(workspace_id) =>
            {
                push(omitted, &mut since.sessions_ended, session_id.clone());
            }
            Event::MessageSent { message, .. }
                if message.workspace_id == workspace_id
                    && held.contains(message.message_id.as_str()) =>
            {
                push(
                    omitted,
                    &mut since.messages_unacknowledged,
                    SinceMessage {
                        message_id: message.message_id.clone(),
                        from: message.from.clone(),
                        to: message.to.clone(),
                    },
                );
            }
            Event::RemoteObserved { peer }
                if peer.workspace_id == workspace_id
                    && heard.insert(peer.publication.name.as_str()) =>
            {
                push(
                    omitted,
                    &mut since.teammates_heard,
                    peer.publication.name.clone(),
                );
            }
            _ => {}
        }
    }
    Some(since)
}

impl Since {
    /// Remove one listed item, from the last non-empty list, and count it in `omitted`.
    pub fn pop(&mut self) -> bool {
        let popped = self.teammates_heard.pop().is_some()
            || self.messages_unacknowledged.pop().is_some()
            || self.sessions_ended.pop().is_some()
            || self.interface_changes.pop().is_some()
            || self.landings.pop().is_some();
        if popped {
            self.omitted = self.omitted.saturating_add(1);
        }
        popped
    }
}
