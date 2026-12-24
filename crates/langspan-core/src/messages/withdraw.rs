//! Withdrawing a message: it is owed to nobody any more, and each session
//! that was given it is told to disregard it, by a message of its own.
use crate::state::Removed;
use crate::*;

/// Someone else's words, to stand in quotation marks in a sentence of
/// LangSpan's own: without any character that could close them.
pub fn inside_quotes(words: &str) -> String {
    let safe = |c: &char| match c {
        '\'' | '"' | '`' | '\u{2b0}'..='\u{2ff}' => false,
        c => c.is_alphanumeric() || (c.is_ascii() && !c.is_control()),
    };
    (words.chars())
        .map(|c| if safe(&c) { c } else { ' ' })
        .collect()
}

fn beginning(text: &str) -> String {
    match text.get(..text.floor_char_boundary(RETRACTED_TEXT_BYTES)) {
        Some(start) if start.len() < text.len() => format!("{start}..."),
        _ => text.into(),
    }
}

/// Withdraw `message`, which is `None` when it was never sent or is no longer
/// in the log. `readers` are the sessions the log says were given it, and its
/// `retracted` says whether it was withdrawn before.
pub fn retract(
    state: &State,
    workspace_id: &str,
    (from, source): (&Option<String>, &Option<String>),
    (message, readers): (Option<&Message>, &[AckRecord]),
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    someone_asks(from, source)?;
    let from = from.as_deref();
    if let Some(from) = from
        && known_session(state, from)?.workspace_id != workspace_id
    {
        return Err(error(
            "sender_not_in_workspace",
            "The withdrawing session belongs to another workspace; name the session of this one that sent the message",
        ));
    }
    let Some(message) = message else {
        return Err(error(
            "unknown_message",
            "No such message in this workspace: unknown, or sent before the oldest event the log still keeps",
        ));
    };
    if from.is_some() && message.from.as_deref() != from {
        return Err(error(
            "not_sender",
            "Only the session that sent a message, or the owner (without a session), may withdraw it",
        ));
    }
    if message.retracted {
        return Err(error(
            "already_retracted",
            "That message was already withdrawn; its readers have been or will be told",
        ));
    }
    let id = &message.message_id;
    let (held, mut withdrawn_unread) = state.messages.held(workspace_id, id).unzip();
    if let Some(Recipient::Session { session_id }) = held.map(|held| &held.to) {
        withdrawn_unread = Some(vec![session_id.clone()]);
    }
    let told: BTreeSet<&str> = (readers.iter().map(|ack| ack.session_id.as_str()))
        .chain(
            held.iter()
                .flat_map(|held| held.acknowledged.iter().map(String::as_str)),
        )
        .filter(|id| state.sessions.contains_key(*id) && !reach::ended(state, id))
        .collect();
    let text = beginning(&inside_quotes(&message.text));
    let text = match from {
        Some(from) => format!("Session {from} withdrew its message '{text}': disregard it."),
        None => format!("The owner withdrew the message '{text}': disregard it."),
    };
    let mut events = vec![Event::MessageRetracted {
        workspace_id: workspace_id.into(),
        message_id: id.clone(),
        by: from.map(str::to_owned),
    }];
    let readers = told.iter().filter_map(|id| state.sessions.get(*id));
    events.extend(readers.enumerate().map(|(n, reader)| Event::MessageSent {
        message: Message {
            message_id: format!("lsh1-notice-withdrawn-{request_id:.96}-{n}"),
            workspace_id: reader.workspace_id.clone(),
            from: None,
            to: Recipient::Session {
                session_id: reader.session_id.clone(),
            },
            text: text.clone(),
            paths: Vec::new(),
            acknowledged: Vec::new(),
            retracted: false,
            remote: Removed,
            sender_source: None,
        },
        at_ms: Some(now_ms),
        generation: Some(state.generation),
    }));
    Ok(Decision {
        events,
        outcome: Outcome::MessageRetracted {
            message_id: id.clone(),
            withdrawn_unread: withdrawn_unread.unwrap_or_default(),
            told_to_disregard: told.into_iter().map(str::to_owned).collect(),
        },
    })
}
