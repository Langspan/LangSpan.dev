//! Process observations and verified resumes of hooked sessions.
use crate::{
    Command, CoreError, Decision, ErrorCode, Event, LeaseStatus, LivenessStatus, Outcome,
    SessionLiveness, State, error, validate_session_liveness,
};

impl State {
    pub(crate) fn invalidate_session_leases(&mut self, session_id: &crate::SessionId) {
        for lease in self.leases.values_mut() {
            if lease.session_id == session_id.as_str() && lease.status == LeaseStatus::Active {
                lease.status = LeaseStatus::Invalidated;
            }
        }
    }
}

/// Whether `next` says nothing `prior` did not: the same process, status
/// and generation. Only the time differs, and a durable event for that
/// alone grew one store to 9.9 million liveness events.
fn same_reading(prior: &SessionLiveness, next: &SessionLiveness) -> bool {
    prior.session_id == next.session_id
        && prior.process == next.process
        && prior.status == next.status
        && prior.generation == next.generation
}

pub(crate) fn decide(state: &State, command: &Command, now_ms: u64) -> Result<Decision, CoreError> {
    let (session_id, process, status, exited) = match command {
        Command::ObserveSessionLiveness {
            session_id,
            process,
            status,
        } => (session_id, process, *status, None),
        Command::SessionResume {
            session_id,
            process,
            exited,
        } => {
            let exited = exited.as_ref().ok_or_else(|| error(
                ErrorCode::ProcessIdentityMismatch.as_str(),
                "Resume requires the previous process to have exited and the new process to be alive",
            ))?;
            (session_id, process, LivenessStatus::Alive, Some(exited))
        }
        _ => {
            return Err(error(
                ErrorCode::InvalidEvent.as_str(),
                "Expected a session process command",
            ));
        }
    };
    let liveness = SessionLiveness {
        session_id: session_id.clone(),
        process: process.clone(),
        status,
        observed_at_ms: now_ms,
        generation: state.generation,
    };
    validate_session_liveness(state, &liveness, exited)?;
    let mut events = if let Some(exited) = exited {
        vec![Event::SessionResumed {
            exited: exited.clone(),
            liveness: liveness.clone(),
        }]
    } else if state
        .session_liveness
        .get(session_id)
        .is_some_and(|prior| same_reading(prior, &liveness))
    {
        Vec::new()
    } else {
        vec![Event::SessionLivenessObserved {
            liveness: liveness.clone(),
        }]
    };
    if status == LivenessStatus::Exited && was_alive(state, &liveness) {
        events.extend(
            state
                .leases
                .values()
                .filter(|lease| {
                    lease.session_id == *session_id
                        && lease.status == LeaseStatus::Active
                        && lease.generation == state.generation
                })
                .map(|lease| Event::LeaseCompleted {
                    lease_id: lease.lease_id.clone(),
                }),
        );
        events.extend(super::decide_session_end(state, session_id, &None, now_ms)?.events);
    }
    Ok(Decision {
        events,
        outcome: Outcome::SessionLiveness { liveness },
    })
}

fn was_alive(state: &State, observation: &SessionLiveness) -> bool {
    let id = &observation.session_id;
    state.witnessed_hosts.get(id) == Some(&observation.process)
        || state.session_liveness.get(id).is_some_and(|old| {
            old.status == LivenessStatus::Alive && old.process == observation.process
        })
}

pub(crate) fn apply(
    state: &mut State,
    event: &Event,
    liveness: &SessionLiveness,
) -> Result<(), CoreError> {
    let exited = match event {
        Event::SessionResumed { exited, .. } => Some(exited),
        _ => None,
    };
    validate_session_liveness(state, liveness, exited)?;
    if liveness.status == LivenessStatus::Unknown && was_alive(state, liveness) {
        state
            .witnessed_hosts
            .insert(liveness.session_id.clone(), liveness.process.clone());
    } else {
        state.witnessed_hosts.remove(&liveness.session_id);
    }
    if exited.is_some() {
        state.invalidate_session_leases(&liveness.session_id.as_str().into());
        if let Some(activity) = state.activity.get_mut(&liveness.session_id) {
            activity.ended = false;
        }
    }
    state
        .session_liveness
        .insert(liveness.session_id.clone(), liveness.clone());
    Ok(())
}
