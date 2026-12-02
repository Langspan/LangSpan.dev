//! A hook's chosen handoff recipient survives a lost reply. Only a confirmed
//! output records delivery of the messages that reply actually carried.
use crate::*;

fn acknowledged(
    message: &Message,
    session: &str,
    via: Delivery,
    now_ms: u64,
    generation: u64,
) -> Event {
    Event::MessageAcknowledged {
        workspace_id: message.workspace_id.clone(),
        message_id: message.message_id.clone(),
        session_id: session.to_owned(),
        via: Some(via),
        at_ms: Some(now_ms),
        generation: Some(generation),
    }
}

pub(crate) fn briefing_message_events(
    messages: &[Message],
    session: &str,
    command: &Command,
    now_ms: u64,
    generation: u64,
) -> Vec<Event> {
    let (defer, via) = match command {
        Command::Brief {
            confirm_messages,
            mcp,
            mid_turn,
            ..
        }
        | Command::BriefPrepared {
            confirm_messages,
            mcp,
            mid_turn,
            ..
        } => (
            *confirm_messages,
            if *mid_turn {
                Delivery::MidTurn
            } else if *mcp {
                Delivery::McpBrief
            } else {
                Delivery::Briefing
            },
        ),
        _ => return Vec::new(),
    };
    messages
        .iter()
        .filter_map(|message| {
            if !defer {
                return Some(acknowledged(message, session, via, now_ms, generation));
            }
            matches!(message.to, Recipient::NextSession { reserved_for: None }).then(|| {
                Event::HandoffOffered {
                    workspace_id: message.workspace_id.clone(),
                    message_id: message.message_id.clone(),
                    session_id: session.to_owned(),
                }
            })
        })
        .collect()
}

fn apply_handoff_offer(
    state: &mut State,
    workspace: &str,
    id: &str,
    session: &str,
) -> Result<(), CoreError> {
    let me = known_session(state, session)?;
    let eligible = state
        .messages
        .get(workspace)
        .into_iter()
        .flatten()
        .find(|m| m.message_id == id)
        .is_some_and(|m| {
            (me.workspace_id == workspace && owed_to(m, session, takes_handoff(state, me, m)))
                || crate::wake::woken_message(state, session)
                    .is_some_and(|woken| woken.workspace_id == workspace && woken.message_id == id)
        });
    if !eligible {
        return Err(error(
            "invalid_event",
            "This session cannot take the pending handoff",
        ));
    }
    let message = state
        .messages
        .get_mut(workspace)
        .and_then(|held| held.iter_mut().find(|m| m.message_id == id));
    match message.map(|message| &mut message.to) {
        Some(Recipient::NextSession { reserved_for })
            if reserved_for.as_deref().is_none_or(|owner| owner == session) =>
        {
            *reserved_for = Some(session.to_owned());
            Ok(())
        }
        _ => Err(error(
            "invalid_event",
            "Only a pending handoff can be offered to its first recipient",
        )),
    }
}

fn apply_message_acknowledged(
    state: &mut State,
    workspace_id: &String,
    message_id: &String,
    session_id: &String,
) -> Result<(), CoreError> {
    known_session(state, session_id)?;
    // Sessions of this generation that a message for everyone is
    // still owed to; once none is left it is done.
    let current: Vec<String> = state
        .sessions
        .values()
        .filter(|session| {
            &session.workspace_id == workspace_id && session.generation == state.generation
        })
        .map(|session| session.session_id.clone())
        .collect();
    if let Some(messages) = state.messages.get_mut(workspace_id) {
        // A message the cap already dropped has nothing left to mark.
        if let Some(index) = messages
            .iter()
            .position(|message| &message.message_id == message_id)
        {
            let message = &mut messages[index];
            if matches!(&message.to, Recipient::NextSession { reserved_for: Some(owner) } if owner != session_id)
            {
                return Err(error(
                    "invalid_event",
                    "Only the reserved session can acknowledge this handoff",
                ));
            }
            // The history keeps every reader, for a withdrawal.
            if owed_to(message, session_id, true)
                && let Some(record) =
                    state
                        .message_history
                        .get_mut(workspace_id)
                        .and_then(|history| {
                            history
                                .iter_mut()
                                .find(|record| &record.message_id == message_id)
                        })
                && !record.acknowledged.contains(session_id)
            {
                record.acknowledged.push(session_id.clone());
            }
            let done = match message.to {
                Recipient::Everyone {} => {
                    if !message.acknowledged.contains(session_id) {
                        message.acknowledged.push(session_id.clone());
                    }
                    current
                        .iter()
                        .all(|session| !owed_to(message, session, false))
                }
                // A session that becomes concerned later is still owed it:
                // it stays held until the cap drops it.
                Recipient::Paths { .. } => {
                    if !message.acknowledged.contains(session_id) {
                        message.acknowledged.push(session_id.clone());
                    }
                    false
                }
                Recipient::Session { .. } | Recipient::NextSession { .. } => true,
            };
            if done {
                messages.remove(index);
            }
        }
    }
    Ok(())
}

pub(crate) fn apply_message_output(state: &mut State, event: &Event) -> Result<(), CoreError> {
    match event {
        Event::HandoffOffered {
            workspace_id,
            message_id,
            session_id,
        } => apply_handoff_offer(state, workspace_id, message_id, session_id),
        Event::MessageAcknowledged {
            workspace_id,
            message_id,
            session_id,
            ..
        } => apply_message_acknowledged(state, workspace_id, message_id, session_id),
        _ => Err(error(
            "invalid_event",
            "Expected a message offer or acknowledgement",
        )),
    }
}
