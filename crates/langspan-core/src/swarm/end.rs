use crate::swarm::*;

impl Swarm {
    pub(super) fn ended_event(
        &self,
        reason: SwarmExitReason,
        at: Stamp,
        summary: Option<String>,
    ) -> Event {
        Event::SwarmEnded {
            swarm_id: self.swarm_id.clone(),
            end: SwarmEnd {
                reason,
                at,
                summary,
            },
        }
    }

    pub(super) fn all_left(&self, at: Stamp) -> Option<Event> {
        (self.running() && !self.members.iter().any(SwarmMember::live))
            .then(|| self.ended_event(SwarmExitReason::AllLeft, at, None))
    }

    pub(super) fn end_request(
        &self,
        state: &State,
        by: Option<&SessionId>,
        confirmed: bool,
        summary: Option<String>,
        at: Stamp,
    ) -> Result<Event, CoreError> {
        let reason = if let Some(by) = by {
            if !self.members.iter().any(|m| {
                m.reservation.lead
                    && m.state == SwarmMemberState::Joined
                    && m.reservation.session_id == by.as_str()
            }) || self.active_session(state, by.as_str()).is_err()
            {
                return Err(error(
                    "not_swarm_lead",
                    "Only the joined lead can end this swarm from a session.",
                ));
            }
            SwarmExitReason::LeadEnded
        } else if confirmed {
            SwarmExitReason::OwnerEnded
        } else {
            return Err(invalid("Confirm it with langspan swarm end."));
        };
        Ok(self.ended_event(reason, at, summary))
    }

    pub(super) fn apply_end(&mut self, end: &SwarmEnd) -> Result<(), CoreError> {
        if end
            .summary
            .as_ref()
            .is_some_and(|s| s.len() > 400 || end.reason != SwarmExitReason::LeadEnded)
        {
            return Err(invalid("The lead's summary can contain up to 400 bytes."));
        }
        match end.reason {
            SwarmExitReason::LeadEnded => {
                let tasks: Vec<_> = self
                    .ledger
                    .iter()
                    .filter(|t| matches!(t.state, TaskState::Claimed | TaskState::Blocked))
                    .map(|t| t.task_id.as_str())
                    .collect();
                if !tasks.is_empty() {
                    return Err(invalid(&format!(
                        "Release or finish the claimed or blocked tasks first: {}.",
                        tasks.join(", ")
                    )));
                }
            }
            SwarmExitReason::ServerGone => {
                if self.terminal.is_none()
                    || self
                        .members
                        .iter()
                        .any(|m| m.state != SwarmMemberState::Exited)
                {
                    return Err(invalid(
                        "Server loss requires a recorded terminal and exited members.",
                    ));
                }
                for task in &mut self.ledger {
                    task.release("server_gone");
                }
            }
            SwarmExitReason::AllLeft if self.members.iter().any(SwarmMember::live) => {
                return Err(invalid("Members remain in this swarm."));
            }
            SwarmExitReason::PaneClosed | SwarmExitReason::SessionEnded => {
                return Err(invalid("That reason records a member exit."));
            }
            _ => {}
        }
        self.ended = Some(end.clone());
        Ok(())
    }
}
