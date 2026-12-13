use crate::swarm::{Swarm, SwarmExitReason, SwarmMember, SwarmMemberState, invalid};
use crate::{ANTIGRAVITY_HOST, CoreError, ErrorCode, Event, SessionId, State, WorkspaceId, error};
use std::borrow::Borrow;

fn agy_reservation<M: Borrow<SwarmMember>>(
    members: impl IntoIterator<Item = M>,
    name: &str,
    pane: &str,
) -> Result<M, CoreError> {
    let mut matches = members.into_iter().filter(|member| {
        let m = member.borrow();
        m.reservation.host == ANTIGRAVITY_HOST
            && m.reservation.name == name
            && m.state == SwarmMemberState::Started
            && m.pane.as_ref().is_some_and(|p| p.pane_id == pane)
    });
    let member = matches
        .next()
        .ok_or_else(|| invalid("No unbound agy reservation matches this member and pane."))?;
    if matches.next().is_some() {
        return Err(invalid(
            "The agy reservation is ambiguous for this member and pane.",
        ));
    }
    Ok(member)
}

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
    join_event: Option<&str>,
) -> Result<Event, CoreError> {
    let session_id = session_id.as_str();
    if session_id
        .split_once('.')
        .is_some_and(|(host, _)| host == ANTIGRAVITY_HOST)
    {
        let delivers_the_brief = matches!(join_event, Some("SessionStart" | "PreInvocation"));
        if !delivers_the_brief {
            return Err(invalid(
                "Joining agy requires its first SessionStart or PreInvocation hook.",
            ));
        }
        let swarm = state
            .swarms
            .get(swarm_id)
            .ok_or_else(|| invalid("No swarm has that ID."))?;
        let (name, pane) = name
            .zip(pane_id)
            .ok_or_else(|| invalid("Joining agy requires the member name and recorded pane."))?;
        if let Some(member) = swarm
            .members
            .iter()
            .find(|m| m.reservation.session_id == session_id)
        {
            if member.reservation.name != name
                || member.pane.as_ref().is_none_or(|p| p.pane_id != pane)
            {
                return Err(invalid(
                    "That session belongs to a different member or pane.",
                ));
            }
            let later_prompt = join_event == Some("PreInvocation");
            if later_prompt && member.state == SwarmMemberState::Joined {
                return Err(invalid(
                    "This agy session has already joined; a later prompt does not join again.",
                ));
            }
            if member.state != SwarmMemberState::Joined
                && agy_reservation(&swarm.members, name, pane)?
                    .reservation
                    .session_id
                    != session_id
            {
                return Err(invalid(
                    "That session differs from the unbound agy reservation.",
                ));
            }
            return Ok(Event::SwarmMemberJoined {
                swarm_id: swarm_id.into(),
                session_id: session_id.into(),
            });
        }
        let member = agy_reservation(&swarm.members, name, pane)?;
        return Ok(Event::SwarmMemberRebound {
            swarm_id: swarm_id.into(),
            member: name.into(),
            pane_id: pane.into(),
            from: member.reservation.session_id.clone(),
            to: session_id.into(),
        });
    }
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
    let first_agy_bind = to
        .split_once('.')
        .is_some_and(|(host, _)| host == ANTIGRAVITY_HOST);
    let member = if first_agy_bind {
        agy_reservation(&mut swarm.members, name, pane_id)?
    } else {
        swarm.member(name)?
    };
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
    let joined_as_worker = !member.reservation.lead;
    member.reservation.session_id = to.into();
    member.state = SwarmMemberState::Joined;
    member.joined = None;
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
    for history in swarm.claim_history_by_task.values_mut() {
        history.rebind(from, to);
    }
    if first_agy_bind {
        swarm
            .agy_member_by_reserved_id
            .insert(from.into(), name.into());
        if joined_as_worker && swarm.running() {
            swarm.notice(format!("{name} joined as {to}."));
        }
    }
    Ok(())
}

/// The session of the workspace a message to `to` goes to: `to` itself, or,
/// when `to` is the ID an agy member was reserved under (the ID its brief
/// names to the lead), the session bound to that slot. Only the sender's own
/// running swarm resolves a reserved ID, or the workspace's for the owner.
pub(crate) fn message_recipient(
    state: &State,
    workspace_id: &WorkspaceId,
    from: &Option<String>,
    to: &str,
) -> Result<String, CoreError> {
    let in_workspace = |id: &str| {
        state
            .sessions
            .get(id)
            .is_some_and(|session| session.workspace_id == workspace_id.as_str())
    };
    if in_workspace(to) {
        return Ok(to.into());
    }
    let senders_swarm = super::live_in(state, workspace_id.as_str()).filter(|swarm| {
        from.as_deref().is_none_or(|from| {
            swarm
                .members
                .iter()
                .any(|m| m.state == SwarmMemberState::Joined && m.reservation.session_id == from)
        })
    });
    if let Some(swarm) = senders_swarm {
        if let Some(unbound) = swarm
            .members
            .iter()
            .find(|m| m.reservation.host == ANTIGRAVITY_HOST && m.reservation.session_id == to)
        {
            return Err(error(
                ErrorCode::RecipientNotFound.as_str(),
                &format!(
                    "{} hasn't joined the swarm yet: it joins at its first prompt. Send the message again once it has.",
                    unbound.reservation.name
                ),
            ));
        }
        if let Some(bound) = swarm
            .agy_member_by_reserved_id
            .get(to)
            .and_then(|name| swarm.members.iter().find(|m| m.reservation.name == *name))
            .map(|m| &m.reservation.session_id)
            .filter(|session| in_workspace(session))
        {
            return Ok(bound.clone());
        }
    }
    Err(error(
        ErrorCode::RecipientNotFound.as_str(),
        "The recipient is not a session of this workspace; `langspan recap WORKSPACE` lists them",
    ))
}
