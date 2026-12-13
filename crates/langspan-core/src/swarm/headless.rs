use crate::swarm::*;

pub(super) fn accepts(event: &Event) -> bool {
    matches!(
        event,
        Event::SwarmMemberExited {
            reason: Some(SwarmExitReason::SessionEnded),
            ..
        } | Event::SwarmEnded { .. }
            | Event::SwarmStopped { .. }
    )
}

pub(super) fn event(
    state: &State,
    session_id: &SessionId,
    start: Option<&str>,
    at: Stamp,
) -> Result<Event, CoreError> {
    let session = current_session(state, session_id.as_str())?;
    let swarm_id = match start {
        Some(id) => id,
        None => {
            &live_in(state, &session.workspace_id)
                .ok_or_else(|| invalid("No swarm is running in this workspace."))?
                .swarm_id
        }
    };
    Ok(Event::HeadlessMemberJoined {
        swarm_id: swarm_id.into(),
        session_id: session_id.as_str().into(),
        lead: start.is_some(),
        at,
    })
}

pub(super) fn join(
    state: &State,
    swarm_id: &str,
    id: &str,
    lead: bool,
    at: Stamp,
) -> Result<Swarm, CoreError> {
    check_replaced(state, id)?;
    let session = current_session(state, id)?;
    if !session.headless || sessions::finished(state, id) {
        return Err(invalid("Joining requires a live headless session."));
    }
    if at.generation != state.generation {
        return Err(invalid("The join must belong to the current generation."));
    }
    let current = live_in(state, &session.workspace_id);
    let mut swarm = if lead {
        validate_id(swarm_id, "swarm ID")?;
        if current.is_some() {
            return Err(workspace_busy());
        }
        if state.swarms.contains_key(swarm_id) {
            return Err(invalid("That swarm ID is already in use."));
        }
        new_swarm(swarm_id, &session.workspace_id, at, Vec::new(), true)
    } else {
        current
            .filter(|s| s.headless && s.swarm_id == swarm_id)
            .ok_or_else(|| invalid("Join a running headless swarm in this workspace."))?
            .clone()
    };
    if let Some(member) = swarm
        .members
        .iter()
        .find(|m| m.reservation.session_id == id)
    {
        if member.state == SwarmMemberState::Joined {
            return Ok(swarm);
        }
        return Err(invalid("That swarm member has exited."));
    }
    if !add::can_add(&swarm) {
        return Err(invalid(
            "A swarm allows four live members and sixteen members over its run.",
        ));
    }
    swarm.members.push(SwarmMember {
        reservation: SwarmReservation {
            name: id.into(),
            host: id
                .split_once('.')
                .filter(|(host, _)| !host.is_empty())
                .map_or("agent", |(host, _)| host)
                .into(),
            session_id: id.into(),
            lead,
        },
        state: SwarmMemberState::Joined,
        joined: None,
        requested: None,
        requested_wall_ms: None,
        exit_reason: None,
        unstarted_reason: None,
        pane: None,
        waiting: None,
    });
    Ok(swarm)
}
