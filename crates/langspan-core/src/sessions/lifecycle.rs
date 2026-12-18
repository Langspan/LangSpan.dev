use std::collections::BTreeSet;

use crate::{
    Command, CoreError, Decision, Event, LivenessStatus, Session, State, error, known_session,
    validate_id,
};

pub(crate) fn decide(state: &State, command: &Command, now_ms: u64) -> Result<Decision, CoreError> {
    match command {
        Command::SessionRegister {
            session_id,
            workspace_id,
            parent,
            headless,
        } => super::decide_session_register(
            state,
            session_id,
            workspace_id,
            parent,
            headless,
            now_ms,
        ),
        Command::SessionEnd { session_id, trail } => {
            super::decide_session_end(state, session_id, trail, now_ms)
        }
        Command::EndDeadSession {
            session_id,
            ended_by,
        } => end_dead_session(state, session_id, ended_by, now_ms),
        _ => Err(error(
            "invalid_event",
            "Expected a session lifecycle command",
        )),
    }
}

const IDLE_SESSION_MS: u64 = 24 * 60 * 60 * 1000;

impl Session {
    pub(crate) fn contact_wall(&self, anchor: crate::ClockAnchor, at_ms: u64) -> u64 {
        match self.contact_origin_ms {
            Some(origin) if self.generation == anchor.generation => self
                .last_contact_wall_ms
                .saturating_add(at_ms.saturating_sub(origin)),
            _ => anchor.wall(at_ms.max(anchor.clock_ms)),
        }
    }
}

fn idle_session(state: &State, session: &Session, now_ms: u64, idle_ms: u64) -> bool {
    let id = session.session_id.as_str();
    if state
        .session_liveness
        .get(id)
        .is_some_and(|record| record.status != LivenessStatus::Exited)
    {
        return false;
    }
    let activity = state
        .activity
        .get(id)
        .filter(|activity| activity.generation == state.generation);
    let age = match state.clock_anchor {
        Some(anchor) => {
            let last = activity.map_or(session.last_contact_wall_ms, |activity| {
                session
                    .last_contact_wall_ms
                    .max(session.contact_wall(anchor, activity.last_seen_ms()))
            });
            session.contact_wall(anchor, now_ms).saturating_sub(last)
        }
        None => activity.map_or(0, |activity| now_ms.saturating_sub(activity.last_seen_ms())),
    };
    age >= idle_ms
        && !state
            .leases
            .values()
            .any(|lease| lease.session_id == id && crate::live_lease(state, lease, now_ms))
}

pub(crate) fn idle_session_ends(state: &State, now_ms: u64) -> Vec<Event> {
    let ended: BTreeSet<_> = state
        .sessions
        .values()
        .filter(move |session| {
            !state
                .activity
                .get(&session.session_id)
                .is_some_and(|a| a.ended)
                && idle_session(state, session, now_ms, IDLE_SESSION_MS)
        })
        .map(|s| (s.workspace_id.as_str(), s.session_id.as_str()))
        .collect();
    if ended.is_empty() {
        return Vec::new();
    }
    let mut events: Vec<_> = ended
        .iter()
        .map(|(_, id)| Event::SessionEnded {
            session_id: (*id).to_owned(),
            ended_by: Some("coordinator".into()),
        })
        .collect();
    events.extend(crate::swarm::session_exits(
        state,
        now_ms,
        |workspace, id| ended.contains(&(workspace, id)),
    ));
    events
}

fn end_dead_session(
    state: &State,
    id: &String,
    ended_by: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_id(ended_by, "ending session")?;
    let session = known_session(state, id)?;
    if !idle_session(state, session, now_ms, crate::BRIEF_HORIZON_MS) {
        return Err(error(
            "session_live",
            "The session has recent activity, a live lease, or a process whose exit has not been verified",
        ));
    }
    let mut decision = super::decide_session_end(state, id, &None, now_ms)?;
    for event in &mut decision.events {
        if let Event::SessionEnded {
            ended_by: actor, ..
        } = event
        {
            *actor = Some(ended_by.to_owned());
        }
    }
    Ok(decision)
}
