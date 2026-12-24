use crate::{AgentState, State, live_lease};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StateSummary {
    pub active: u32,
    pub waiting: u32,
    pub total: u32,
    pub settled: u32,
    pub snoozed: u32,
    /// Refusals since the asked wall time.
    pub refusals_today: u32,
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
    from_ms: u64,
    paused: &BTreeSet<String>,
    now_ms: u64,
) -> StateSummary {
    let group = root.map(|dir| {
        crate::status_line::workspace_at(state, dir)
            .map(|id| crate::status_line::repository_of(state, id))
            .unwrap_or_default()
    });
    let ours = |id: &str| group.as_ref().is_none_or(|g| g.contains(id));
    let mut summary = StateSummary {
        refusals_today: crate::status_line::refusals_since(state, from_ms, ours),
        ..StateSummary::default()
    };
    let queued: BTreeSet<_> = state
        .turn_queues
        .values()
        .flatten()
        .filter_map(|w| w.session_id.as_deref())
        .collect();
    let editing: BTreeSet<_> = state
        .leases
        .values()
        .filter(|l| !l.paths.is_empty() && live_lease(state, l, now_ms))
        .map(|l| l.session_id.as_str())
        .collect();
    for session in state.sessions.values().filter(|s| ours(&s.workspace_id)) {
        let id = session.session_id.as_str();
        let bucket =
            match crate::dashboard::local_agent_state(state, session, now_ms, editing.contains(id))
            {
                AgentState::EarlierRun => continue,
                AgentState::Ended | AgentState::Exited => &mut summary.settled,
                _ if queued.contains(id) || paused.contains(id) => &mut summary.waiting,
                AgentState::Editing | AgentState::Active => &mut summary.active,
                _ => &mut summary.snoozed,
            };
        *bucket += 1;
    }
    summary.total = summary.active + summary.waiting;
    summary
}
