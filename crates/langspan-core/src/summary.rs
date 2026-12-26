use crate::{
    CoreError, Decision, LivenessStatus, Outcome, RefusalKind, Session, State, error, live_lease,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StateSummary {
    pub active: u32,
    pub waiting: u32,
    pub total: u32,
    pub settled: u32,
    pub snoozed: u32,
    pub refusals_today: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Doing {
    Over,
    Idle,
    Working,
}

pub(crate) fn doing(state: &State, session: &Session, now_ms: u64, editing: bool) -> Option<Doing> {
    if session.generation != state.generation {
        return None;
    }
    let id = &session.session_id;
    let activity = state.activity.get(id);
    let liveness = state.session_liveness.get(id).map(|l| l.status);
    if liveness == Some(LivenessStatus::Exited) || activity.is_some_and(|a| a.ended) {
        return Some(Doing::Over);
    }
    let recent = activity
        .filter(|a| a.generation == state.generation)
        .is_some_and(|a| {
            crate::replying::working(state, id, now_ms.saturating_sub(a.last_seen_ms()))
        });
    Some(if editing || recent {
        Doing::Working
    } else {
        Doing::Idle
    })
}

fn paused(state: &State, now_ms: u64) -> BTreeSet<&str> {
    if state.unsettled.is_empty() {
        return BTreeSet::new();
    }
    let mut held: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for lease in state.leases.values() {
        let holder = state.sessions.get(lease.session_id.as_str());
        if live_lease(lease, now_ms)
            && holder.and_then(|s| doing(state, s, now_ms, true)) == Some(Doing::Working)
        {
            for path in &lease.paths {
                held.entry((lease.workspace_id.as_str(), path))
                    .or_default()
                    .push(lease.session_id.as_str());
            }
        }
    }
    let refused = state.unsettled.iter().filter(|(id, refusals)| {
        state.sessions.get(id.as_str()).is_some_and(|session| {
            refusals
                .iter()
                .filter(|refusal| refusal.kind == RefusalKind::Conflict)
                .flat_map(|refusal| &refusal.paths)
                .filter_map(|path| held.get(&(session.workspace_id.as_str(), path.as_str())))
                .flatten()
                .any(|holder| holder != id)
        })
    });
    refused.map(|(id, _)| id.as_str()).collect()
}

pub(crate) fn editing(state: &State, now_ms: u64) -> BTreeSet<&str> {
    let leases = state.leases.values();
    leases
        .filter(|l| !l.paths.is_empty() && live_lease(l, now_ms))
        .map(|l| l.session_id.as_str())
        .collect()
}

pub(crate) fn decide_state_summary(
    state: &State,
    root: Option<&str>,
    from_ms: u64,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    if root.is_some_and(|dir| crate::status_line::workspace_at(state, dir).is_none()) {
        return Err(error("unknown_workspace", "No workspace holds this folder"));
    }
    Ok(Decision::answer(Outcome::StateSummary {
        summary: state_summary(state, root, from_ms, now_ms),
    }))
}

pub fn state_summary(state: &State, root: Option<&str>, from_ms: u64, now_ms: u64) -> StateSummary {
    let group = root.map(|dir| {
        crate::status_line::workspace_at(state, dir)
            .map(|at| crate::status_line::repository_of(state, &at.workspace_id))
            .unwrap_or_default()
    });
    let ours = |id: &str| group.as_ref().is_none_or(|g| g.contains(id));
    let mut summary = StateSummary {
        refusals_today: crate::status_line::refusals_since(state, from_ms, ours),
        ..StateSummary::default()
    };
    let paused = paused(state, now_ms);
    let editing = editing(state, now_ms);
    let mut agents: BTreeMap<&str, (bool, Doing)> = BTreeMap::new();
    for session in state.sessions.values().filter(|s| ours(&s.workspace_id)) {
        let id = session.session_id.as_str();
        if let Some(doing) = doing(state, session, now_ms, editing.contains(id)) {
            let waits = doing != Doing::Over && paused.contains(id);
            let most = agents.entry(crate::agent(id)).or_insert((waits, doing));
            *most = (*most).max((waits, doing));
        }
    }
    for most in agents.into_values() {
        *match most {
            (true, _) => &mut summary.waiting,
            (_, Doing::Working) => &mut summary.active,
            (_, Doing::Idle) => &mut summary.snoozed,
            (_, Doing::Over) => &mut summary.settled,
        } += 1;
    }
    summary.total = summary.active + summary.waiting;
    summary
}
