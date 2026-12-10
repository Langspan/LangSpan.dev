use crate::swarm::*;

const REQUEST_MS: u64 = 30_000;
pub(super) const MAX_MEMBERS_OVER_RUN: usize = 16;

impl SwarmMember {
    pub(super) fn live(&self) -> bool {
        matches!(
            self.state,
            SwarmMemberState::Requested
                | SwarmMemberState::Reserved
                | SwarmMemberState::Started
                | SwarmMemberState::Joined
        )
    }

    pub(super) fn request_expired(&self, state: &State, now: u64) -> bool {
        if self.state != SwarmMemberState::Requested {
            return false;
        }
        let Some(start) = self.requested else {
            return false;
        };
        let age = if start.generation == state.generation {
            now.saturating_sub(start.at_ms)
        } else if let Some(anchor) = state
            .clock_anchor
            .filter(|a| a.generation == state.generation)
        {
            self.requested_wall_ms.map_or_else(
                || now.saturating_sub(anchor.clock_ms),
                |wall| anchor.wall(now).saturating_sub(wall),
            )
        } else {
            now
        };
        age >= REQUEST_MS
    }
}

pub(crate) fn expired_requests(state: &State, now: u64) -> impl Iterator<Item = Event> {
    state
        .swarms
        .values()
        .filter(|s| s.running())
        .flat_map(move |s| {
            let last_requests_expire = s
                .members
                .iter()
                .filter(|m| m.live())
                .all(|m| m.request_expired(state, now))
                && s.members.iter().any(|m| m.request_expired(state, now));
            s.members
                .iter()
                .filter(move |m| m.request_expired(state, now))
                .map(|m| Event::SwarmMemberUnstarted {
                    swarm_id: s.swarm_id.clone(),
                    member: m.reservation.name.clone(),
                    reason: "not_opened".into(),
                })
                .chain(last_requests_expire.then(|| {
                    s.ended_event(
                        SwarmExitReason::AllLeft,
                        Stamp {
                            generation: state.generation,
                            at_ms: now,
                        },
                        None,
                    )
                }))
        })
}

pub(super) fn has_room(swarm: &Swarm) -> bool {
    swarm.members.iter().filter(|m| m.live()).count() < MAX_SWARM
}

pub(super) fn can_add(swarm: &Swarm) -> bool {
    swarm.members.len() < MAX_MEMBERS_OVER_RUN && has_room(swarm)
}

pub(super) fn request(
    swarm: &mut Swarm,
    state: &State,
    by: &SessionId,
    host: &str,
    session_id: &SessionId,
    at: Stamp,
    wall_ms: Option<u64>,
) -> Result<(), CoreError> {
    if !swarm.members.iter().any(|m| {
        m.reservation.session_id == by.as_str()
            && m.reservation.lead
            && m.state == SwarmMemberState::Joined
    }) || swarm.active_session(state, by.as_str()).is_err()
    {
        return Err(error(
            ErrorCode::NotSwarmLead.as_str(),
            "Only the joined lead can add a member to this swarm.",
        ));
    }
    if swarm.members.len() >= MAX_MEMBERS_OVER_RUN {
        return Err(invalid(
            "This swarm has had 16 members; end the run and start another.",
        ));
    }
    if !has_room(swarm) {
        return Err(invalid(
            "This swarm has four live members. Wait for a member to exit before adding another.",
        ));
    }
    if host != CLAUDE_CODE_HOST {
        return Err(error(
            "host_not_offered",
            "Choose Claude Code to add a member.",
        ));
    }
    let name = (swarm.members.len() + 1..)
        .map(|i| format!("claude-{i}"))
        .find(|n| !swarm.members.iter().any(|m| m.reservation.name == *n))
        .ok_or_else(|| invalid("No member name is available."))?;
    let reservation = SwarmReservation {
        name,
        host: host.into(),
        session_id: session_id.as_str().into(),
        lead: false,
    };
    validate_reservation(state, &reservation)?;
    swarm.members.push(SwarmMember {
        reservation,
        state: SwarmMemberState::Requested,
        requested: Some(at),
        requested_wall_ms: wall_ms,
        unstarted_reason: None,
        exit_reason: None,
        pane: None,
        joined: None,
        waiting: None,
    });
    Ok(())
}

pub(super) fn unstarted(member: &mut SwarmMember, reason: &str) -> Result<(), CoreError> {
    if member.requested.is_none()
        || !matches!(
            member.state,
            SwarmMemberState::Requested | SwarmMemberState::Started | SwarmMemberState::Unstarted
        )
        || reason.trim().is_empty()
        || reason.len() > 160
        || reason.chars().any(char::is_control)
        || member
            .unstarted_reason
            .as_ref()
            .is_some_and(|first| first != reason)
    {
        return Err(invalid(
            "Only an unopened requested member can report a failure. Give a reason of 1 to 160 bytes.",
        ));
    }
    member.state = SwarmMemberState::Unstarted;
    member.unstarted_reason = Some(reason.into());
    member.pane = None;
    Ok(())
}
