use crate::{ClockAnchor, CoreError, LeaseStatus, LivenessStatus, State, error};

pub(super) fn apply_clock_anchor(state: &mut State, anchor: &ClockAnchor) -> Result<(), CoreError> {
    if anchor.generation != state.generation {
        return Err(error(
            "invalid_event",
            "A clock anchor names the generation that is starting",
        ));
    }
    for session in state.sessions.values_mut() {
        if session.last_contact_wall_ms == 0 {
            session.last_contact_wall_ms = anchor.wall_ms;
        }
    }
    state.clock_anchor = Some(*anchor);
    Ok(())
}

pub(super) fn apply_boot(state: &mut State, generation: u64) -> Result<(), CoreError> {
    if generation <= state.generation {
        return Err(error(
            "invalid_event",
            "A boot event must advance the daemon generation",
        ));
    }
    if let Some(anchor) = state.clock_anchor {
        for session in state.sessions.values_mut() {
            if session.last_contact_wall_ms != 0
                && session.generation == anchor.generation
                && let Some(activity) = state.activity.get(&session.session_id)
                && activity.generation == anchor.generation
            {
                session.last_contact_wall_ms = session
                    .last_contact_wall_ms
                    .max(session.contact_wall(anchor, activity.last_seen_ms()));
            }
            session.contact_origin_ms = None;
        }
    }
    state.generation = generation;
    state.clock_anchor = None;
    state.unsettled.clear();
    state.permission_holds.clear();
    for lease in state.leases.values_mut() {
        if lease.status == LeaseStatus::Active {
            lease.status = LeaseStatus::Invalidated;
        }
    }
    let mut not_seen_to_end = Vec::from_iter(state.session_liveness.values_mut());
    not_seen_to_end.retain(|liveness| liveness.status != LivenessStatus::Exited);
    for liveness in not_seen_to_end {
        if liveness.status == LivenessStatus::Alive {
            state
                .witnessed_hosts
                .insert(liveness.session_id.clone(), liveness.process.clone());
        }
        liveness.status = LivenessStatus::Unknown;
    }
    for activity in state.activity.values_mut() {
        for version in &mut activity.known {
            version.at_ms = 0;
        }
    }
    state.turns.clear();
    state.turn_queues.clear();
    Ok(())
}
