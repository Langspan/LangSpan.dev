use crate::swarm::{Swarm, SwarmExitReason, SwarmMemberState, invalid};
use crate::{CoreError, Event, State, WaitResult};

impl Swarm {
    pub(super) fn exit_member(
        &mut self,
        state: &State,
        member: &str,
        reason: Option<SwarmExitReason>,
    ) -> Result<(), CoreError> {
        if reason == Some(SwarmExitReason::PaneClosed) {
            return self.close_pane(member);
        }
        if reason == Some(SwarmExitReason::ServerGone) && self.terminal.is_none() {
            return Err(invalid("Server loss requires a recorded terminal."));
        }
        let member = self.member(member)?;
        if reason == Some(SwarmExitReason::SessionEnded)
            && (member.state == SwarmMemberState::Exited
                || !state
                    .activity
                    .get(&member.reservation.session_id)
                    .is_some_and(|a| a.ended))
        {
            return Err(invalid(
                "A session-ended exit requires the bound session to have ended.",
            ));
        }
        if member.exit_reason == Some(SwarmExitReason::PaneClosed) {
            return Ok(());
        }
        member.state = SwarmMemberState::Exited;
        member.exit_reason = reason;
        member.waiting = None;
        Ok(())
    }

    pub(super) fn unopened(&mut self, member: &str, reason: &str) -> Result<(), CoreError> {
        let m = self.member(member)?;
        let first = m.state != SwarmMemberState::Unstarted;
        crate::swarm::add::unstarted(m, reason)?;
        if first {
            let explanation = if reason == "not_opened" {
                "the control pane did not open it within 30 seconds"
            } else {
                "the control pane could not start it"
            };
            self.notice(format!(
                "The agent you asked for did not open: {explanation}."
            ));
        }
        Ok(())
    }

    pub(super) fn close_pane(&mut self, name: &str) -> Result<(), crate::CoreError> {
        let member = self.member(name)?;
        if member.pane.is_none() {
            return Err(crate::swarm::invalid(
                "A pane must have started before it can close.",
            ));
        }
        if member.exit_reason == Some(crate::SwarmExitReason::PaneClosed) {
            return Ok(());
        }
        member.state = SwarmMemberState::Exited;
        member.exit_reason = Some(crate::SwarmExitReason::PaneClosed);
        member.waiting = None;
        let owner = member.reservation.session_id.clone();
        let mut released = 0;
        for task in &mut self.ledger {
            if task.owner.as_deref() == Some(&owner) && task.release("owner left the swarm") {
                released += 1;
            }
        }
        let tasks = match released {
            0 => String::new(),
            1 => " Its claimed task is open again.".into(),
            n => format!(" Its {n} claimed tasks are open again."),
        };
        self.notice(format!("{name} left the swarm: its pane closed.{tasks}"));
        Ok(())
    }

    pub(super) fn notice(&mut self, text: String) {
        self.notice_sequence = self.notice_sequence.saturating_add(1);
        let key = crate::briefing::item_key(&[
            "swarm-notice",
            &self.swarm_id,
            &self.notice_sequence.to_string(),
        ]);
        self.pending_notices.push((key, text));
    }
}

pub(crate) fn wait_notice(state: &mut State, event: &Event) {
    let Event::WriteWaited {
        session_id,
        workspace_id,
        result: WaitResult::RefusedConflict,
        paths,
        waited_ms,
        ..
    } = event
    else {
        return;
    };
    let Some(swarm) = state
        .swarms
        .values_mut()
        .find(|s| s.running() && s.workspace_id == *workspace_id)
    else {
        return;
    };
    let Some(member) = swarm
        .members
        .iter()
        .find(|m| m.state == SwarmMemberState::Joined && m.reservation.session_id == *session_id)
    else {
        return;
    };
    let Some(path) = paths.first() else { return };
    let path = if path.len() <= 160
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
    {
        path.as_str()
    } else {
        "the held file"
    };
    let duration = if waited_ms.is_multiple_of(1000) {
        format!("{} s", waited_ms / 1000)
    } else {
        format!("{waited_ms} ms")
    };
    swarm.notice(format!(
        "{}'s wait for {path} ended after {duration} without the edit.",
        member.reservation.name
    ));
}

pub(crate) fn confirm_notices(state: &mut State, session: &str, keys: &[u64]) {
    if let Some(swarm) = state.swarms.values_mut().find(|s| {
        s.running()
            && s.members
                .iter()
                .any(|m| m.reservation.lead && m.reservation.session_id == session)
    }) {
        swarm.pending_notices.retain(|(key, _)| !keys.contains(key));
    }
}
