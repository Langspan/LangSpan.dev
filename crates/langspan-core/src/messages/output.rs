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
    let eligible = (state.messages.owed(me))
        .any(|m| m.workspace_id == workspace && m.message_id == id && takes_handoff(state, me, m));
    if !eligible {
        return Err(error(
            "invalid_event",
            "This session cannot take the pending handoff",
        ));
    }
    if !state.messages.offer(workspace, id, session) {
        return Err(error(
            "invalid_event",
            "Only a pending handoff can be offered to its first recipient",
        ));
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
        } => {
            known_session(state, session_id)?;
            state.messages.give(workspace_id, message_id, session_id)
        }
        _ => Err(error(
            "invalid_event",
            "Expected a message offer or acknowledgement",
        )),
    }
}
