//! A process observation keeps its binding; the exit of the bound process
//! ends the session and completes its leases. A verified resume starts a new incarnation.
use crate::{
    Command, CoreError, Decision, ErrorCode, Event, LeaseStatus, LivenessStatus, Outcome,
    SessionLiveness, State, error, validate_session_liveness,
};

impl State {
    fn observed_alive(&self, observation: &SessionLiveness) -> bool {
        let id = &observation.session_id;
        self.session_liveness.get(id).is_some_and(|previous| {
            previous.process == observation.process
                && (previous.status == LivenessStatus::Alive || self.previously_alive.contains(id))
        })
    }

    pub(crate) fn invalidate_session_leases(&mut self, session_id: &crate::SessionId) {
        for lease in self.leases.values_mut() {
            if lease.session_id == session_id.as_str() && lease.status == LeaseStatus::Active {
                lease.status = LeaseStatus::Invalidated;
            }
        }
    }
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
    let events = if let Some(exited) = exited {
        vec![Event::SessionResumed {
            exited: exited.clone(),
            liveness: liveness.clone(),
        }]
    } else if state.session_liveness.get(session_id) == Some(&liveness) {
        Vec::new()
    } else {
        let mut events = vec![Event::SessionLivenessObserved {
            liveness: liveness.clone(),
        }];
        if status == LivenessStatus::Exited && state.observed_alive(&liveness) {
            events.extend(ended(state, session_id, now_ms)?);
        }
        events
    };
    Ok(Decision {
        events,
        outcome: Outcome::SessionLiveness { liveness },
    })
}

fn ended(state: &State, session_id: &String, now_ms: u64) -> Result<Vec<Event>, CoreError> {
    let mut events: Vec<Event> = (state.leases.values())
        .filter(|lease| {
            lease.session_id == *session_id
                && lease.status == LeaseStatus::Active
                && lease.generation == state.generation
        })
        .map(|lease| Event::LeaseCompleted {
            lease_id: lease.lease_id.clone(),
        })
        .collect();
    events.extend(crate::sessions::decide_session_end(state, session_id, &None, now_ms)?.events);
    Ok(events)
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
    if liveness.status == LivenessStatus::Unknown && state.observed_alive(liveness) {
        state.previously_alive.insert(liveness.session_id.clone());
    } else {
        state.previously_alive.remove(&liveness.session_id);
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
