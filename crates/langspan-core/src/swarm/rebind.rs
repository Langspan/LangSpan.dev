use crate::swarm::{Swarm, SwarmExitReason, SwarmMemberState, invalid};
use crate::{CoreError, ErrorCode, Event, SessionId, State, error};

pub(crate) fn check_replaced(state: &State, id: &str) -> Result<(), CoreError> {
    if state.replaced_sessions.contains_key(id) {
        return Err(error(
            ErrorCode::SessionReplaced.as_str(),
            "This session was replaced. Continue in the member's current session.",
        ));
    }
    Ok(())
}

pub(super) fn attach(
    state: &State,
    swarm_id: &str,
    session_id: &SessionId,
    name: Option<&str>,
    pane_id: Option<&str>,
) -> Result<Event, CoreError> {
    let session_id = session_id.as_str();
    if let Some(name) = name {
        let swarm = state
            .swarms
            .get(swarm_id)
            .ok_or_else(|| invalid("No swarm has that ID."))?;
        let member = swarm
            .members
            .iter()
            .find(|m| m.reservation.name == name)
            .ok_or_else(|| invalid("That member name is not reserved in this swarm."))?;
        if let (Some(observed), Some(recorded)) = (pane_id, &member.pane)
            && observed != recorded.pane_id
        {
            return Err(invalid(
                "The observed pane differs from the member's recorded pane.",
            ));
        }
        if member.reservation.session_id != session_id || member.state == SwarmMemberState::Exited {
            return Ok(Event::SwarmMemberRebound {
                swarm_id: swarm_id.into(),
                member: name.into(),
                pane_id: pane_id
                    .ok_or_else(|| invalid("Rejoining requires the member's recorded pane."))?
                    .into(),
                from: member.reservation.session_id.clone(),
                to: session_id.into(),
            });
        }
    }
    Ok(Event::SwarmMemberJoined {
        swarm_id: swarm_id.into(),
        session_id: session_id.into(),
    })
}

pub(super) fn transfer(
    swarm: &mut Swarm,
    state: &State,
    name: &str,
    pane_id: &str,
    from: &str,
    to: &str,
) -> Result<(), CoreError> {
    if swarm.active_session(state, to)?.parent.is_some() {
        return Err(invalid(
            "Rejoining requires the pane's own interactive session.",
        ));
    }
    if state.swarms.values().filter(|s| s.running()).any(|s| {
        s.members.iter().any(|m| {
            m.reservation.session_id == to
                && (s.swarm_id != swarm.swarm_id || m.reservation.name != name)
        })
    }) {
        return Err(invalid(
            "That session already belongs to another swarm member.",
        ));
    }
    let has_room = super::add::has_room(swarm);
    let member = swarm.member(name)?;
    if member.reservation.session_id != from
        || to
            .split_once('.')
            .is_none_or(|(host, id)| host != member.reservation.host || id.is_empty())
    {
        return Err(invalid(
            "The previous session or replacement host differs from the member's record.",
        ));
    }
    if member.pane.as_ref().is_none_or(|p| p.pane_id != pane_id) {
        return Err(invalid("Rejoining requires the member's recorded pane."));
    }
    let session_ended = member.state == SwarmMemberState::Exited
        && member.exit_reason == Some(SwarmExitReason::SessionEnded);
    let live = matches!(
        member.state,
        SwarmMemberState::Started | SwarmMemberState::Joined
    );
    if session_ended && !has_room {
        return Err(invalid("This swarm already has four live members."));
    }
    if !(session_ended || live && from != to) {
        return Err(invalid("Only a member with a surviving pane can rejoin."));
    }
    member.reservation.session_id = to.into();
    member.state = SwarmMemberState::Joined;
    member.waiting = None;
    member.exit_reason = None;
    if let Some(key) = swarm.session_exit_notices.remove(name) {
        swarm.pending_notices.retain(|(id, _)| *id != key);
    }
    for task in &mut swarm.ledger {
        if task.owner.as_deref() == Some(from) {
            task.owner = Some(to.into());
        }
    }
    Ok(())
}
