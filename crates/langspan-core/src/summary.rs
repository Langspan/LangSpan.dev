use crate::{AgentState, State, SwarmMemberState, TodayQuery, WaitKind, live_lease};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

mod episodes;
pub use episodes::{ConflictHistory, ConflictReceipt};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StateSummary {
    pub active: u32,
    pub waiting: u32,
    pub needs_human: u32,
    pub total: u32,
    pub settled: u32,
    pub snoozed: u32,
    pub collisions_avoided_today: u32,
    pub shipped_today: u32,
    pub broken_builds_today: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_pct: Option<u8>,
}

pub(crate) fn conflict_waiters(
    state: &State,
    now_ms: u64,
    conflicts: &[crate::DenialRecord],
) -> BTreeSet<String> {
    if conflicts.is_empty() {
        return BTreeSet::new();
    }
    let mut held = BTreeSet::new();
    for lease in state
        .leases
        .values()
        .filter(|lease| live_lease(state, lease, now_ms))
    {
        let Some(owner) = state.sessions.get(lease.session_id.as_str()) else {
            continue;
        };
        if crate::dashboard::local_agent_state(state, owner, now_ms, true) == AgentState::Editing {
            for path in &lease.paths {
                held.insert((
                    lease.workspace_id.as_str(),
                    lease.session_id.as_str(),
                    path.as_str(),
                ));
            }
        }
    }
    let mut waiting = BTreeSet::new();
    for denial in conflicts {
        let Some(session) = state.sessions.get(denial.session_id.as_str()) else {
            continue;
        };
        if denial.holders.iter().any(|owner| {
            owner != &denial.session_id
                && denial.paths.iter().any(|path| {
                    held.contains(&(session.workspace_id.as_str(), owner.as_str(), path.as_str()))
                })
        }) {
            waiting.insert(denial.session_id.clone());
        }
    }
    waiting
}

pub fn state_summary(
    state: &State,
    root: Option<&str>,
    query: &TodayQuery<'_>,
    paused: &BTreeSet<String>,
) -> StateSummary {
    state_summary_with_receipts(state, root, query, paused, &ConflictHistory::default())
}

pub fn state_summary_with_receipts(
    state: &State,
    root: Option<&str>,
    query: &TodayQuery<'_>,
    paused: &BTreeSet<String>,
    history: &ConflictHistory,
) -> StateSummary {
    let group = root.map(|dir| {
        crate::status_line::workspace_at(state, dir)
            .map(|id| crate::status_line::repository_of(state, id))
            .unwrap_or_default()
    });
    let ours = |id: Option<&str>| {
        group
            .as_ref()
            .is_none_or(|g| id.is_some_and(|id| g.contains(id)))
    };
    let today = crate::today::today_scoped(state, query, ours);
    let mut summary = StateSummary {
        collisions_avoided_today: episodes::count(state, query, ours, history),
        shipped_today: today.landings.landed,
        broken_builds_today: today.checks.failed,
        ..StateSummary::default()
    };
    let human: BTreeSet<_> = state
        .swarms
        .values()
        .filter(|s| !s.stopped && s.ended.is_none())
        .flat_map(|s| &s.members)
        .filter(|m| {
            m.state == SwarmMemberState::Joined
                && m.waiting
                    .is_some_and(|w| matches!(w.kind, WaitKind::Permission | WaitKind::Question))
        })
        .map(|m| m.reservation.session_id.as_str())
        .collect();
    let queued: BTreeSet<_> = state
        .turn_queues
        .values()
        .flatten()
        .filter_map(|w| w.session_id.as_deref())
        .collect();
    let editing: BTreeSet<_> = state
        .leases
        .values()
        .filter(|l| !l.paths.is_empty() && live_lease(state, l, query.now_ms))
        .map(|l| l.session_id.as_str())
        .collect();
    for session in state
        .sessions
        .values()
        .filter(|s| ours(Some(&s.workspace_id)))
    {
        let id = session.session_id.as_str();
        let bucket = match crate::dashboard::local_agent_state(
            state,
            session,
            query.now_ms,
            editing.contains(id),
        ) {
            AgentState::EarlierRun => continue,
            AgentState::Ended | AgentState::Exited => &mut summary.settled,
            _ if human.contains(id) => &mut summary.needs_human,
            _ if queued.contains(id) || paused.contains(id) => &mut summary.waiting,
            AgentState::Editing | AgentState::Active => &mut summary.active,
            _ => &mut summary.snoozed,
        };
        *bucket += 1;
    }
    let absent = (state.swarms.values())
        .filter(|s| !s.stopped && s.ended.is_none() && ours(Some(&s.workspace_id)))
        .flat_map(|s| s.members.iter().map(move |m| (s, m)))
        .filter(|(_, m)| m.state == SwarmMemberState::Started);
    for (swarm, member) in absent {
        match member.wait(state, query.now_ms, swarm) {
            Some(_) => summary.needs_human += 1,
            None => summary.waiting += 1,
        }
    }
    summary.total = summary.active + summary.waiting + summary.needs_human;
    summary
}
