use crate::*;
pub(crate) mod mail;
mod output;
pub(crate) mod reach;
pub use mail::HELD_MESSAGES;
pub use output::messages_read;
pub(crate) use output::{apply_message_output, briefing_message_events};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub at_ms: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Briefing,
    MidTurn,
    McpBrief,
    Ack,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub note_id: String,
    pub workspace_id: String,
    pub author: Option<String>,
    pub text: String,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<NoteAnchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_state: Option<AnchorState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Recipient {
    /// One session of the workspace.
    Session { session_id: String },
    /// Every session at work in the repository when it was sent, except the
    /// sender, each once.
    Everyone {},
    NextSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reserved_for: Option<String>,
    },
    Paths {
        paths: Vec<String>,
        at_ms: u64,
        generation: u64,
    },
}

pub const OWN_TERMINAL: &str = "terminal";

pub(crate) fn someone_asks(
    session: &Option<String>,
    source: &Option<String>,
) -> Result<(), CoreError> {
    if session.is_some() || source.as_deref() == Some(OWN_TERMINAL) {
        return Ok(());
    }
    Err(error(
        "sender_unknown",
        "Name your own session: `session_id` in MCP, `--session` or, for a message, `--from` on the command line; `langspan status` lists them. Without one, only the owner can do this, in a terminal of their own",
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub message_id: String,
    pub workspace_id: String,
    pub from: Option<String>,
    pub to: Recipient,
    pub text: String,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acknowledged: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShownMessage {
    pub message_id: String,
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_source: Option<String>,
    pub to: Recipient,
    pub text: String,
    pub paths: Vec<String>,
}

impl From<Message> for ShownMessage {
    fn from(message: Message) -> Self {
        Self {
            message_id: message.message_id,
            from: message.from,
            sender_source: message.sender_source,
            to: message.to,
            text: message.text,
            paths: message.paths,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentRecord {
    pub message: Message,
    pub at_ms: Option<u64>,
    pub generation: Option<u64>,
}

pub const MAX_NOTES: usize = 64;
pub const NOTE_BYTES: usize = 400;

pub const MESSAGE_BYTES: usize = 400;
pub const BRIEF_MESSAGES: usize = 4;
pub const MESSAGE_LINE_LIMIT: usize = 700;
pub const MESSAGE_BRIEF_BYTES: usize = 1500;

pub fn inside_quotes(words: &str) -> String {
    let safe = |c: &char| match c {
        '\'' | '"' | '`' | '\u{2b0}'..='\u{2ff}' => false,
        c => c.is_alphanumeric() || (c.is_ascii() && !c.is_control()),
    };
    (words.chars())
        .map(|c| if safe(&c) { c } else { ' ' })
        .collect()
}

fn validate_note(note: &Note) -> Result<(), CoreError> {
    validate_request_id(&note.note_id)?;
    if note.text.trim().is_empty()
        || note.text.len() > NOTE_BYTES
        || note.text.chars().any(char::is_control)
        || note.paths.len() > BRIEF_PATHS
        || !anchors::valid_note_anchor(note)
    {
        return Err(error(
            "invalid_note",
            "A note is one line of 1 to 400 bytes about at most 8 files",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn sent(
    state: &State,
    request_id: &str,
    now_ms: u64,
    workspace_id: &str,
    (from, to): (Option<String>, Recipient),
    text: &str,
    paths: &[String],
    sender_source: Option<String>,
) -> Result<Decision, CoreError> {
    let generation = state.generation;
    let message = Message {
        message_id: request_id.into(),
        workspace_id: workspace_id.into(),
        from,
        to,
        text: text.into(),
        paths: if paths.is_empty() {
            Vec::new()
        } else {
            normalized_paths(paths)?
        },
        acknowledged: Vec::new(),
        sender_source,
    };
    validate_message(&message)?;
    Ok(Decision {
        events: vec![Event::MessageSent {
            message: message.clone(),
            at_ms: Some(now_ms),
            generation: Some(generation),
        }],
        outcome: sent_outcome(state, message, now_ms),
    })
}

fn validate_message(message: &Message) -> Result<(), CoreError> {
    validate_request_id(&message.message_id)?;
    if message.text.trim().is_empty()
        || message.text.len() > MESSAGE_BYTES
        || message.text.chars().any(char::is_control)
        || message.paths.len() > BRIEF_PATHS
    {
        return Err(error(
            "invalid_message",
            "A message is one line of 1 to 400 bytes about at most 8 files",
        ));
    }
    for path in &message.paths {
        validate_relative_path(path)?;
    }
    if let Some(from) = &message.from {
        validate_id(from, "session ID")?;
    }
    if let Recipient::Session { session_id } = &message.to {
        validate_id(session_id, "session ID")?;
    }
    Ok(())
}

pub fn owed_messages<'a>(state: &'a State, me: &'a Session) -> impl Iterator<Item = &'a Message> {
    mail::owed(state, me).filter(move |message| takes_handoff(state, me, message))
}

pub(crate) fn message_cost(message: &Message) -> usize {
    let raw = message.text.len()
        + message
            .paths
            .iter()
            .map(|path| path.len() + 4)
            .sum::<usize>();
    (192 + 4 * raw).min(MESSAGE_LINE_LIMIT + 4)
}

pub(crate) fn decide_send(
    state: &State,
    command: &Command,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let Command::SendMessage {
        workspace_id,
        from,
        to,
        text,
        paths,
        to_paths,
        sender_source,
    } = command
    else {
        return Err(error("invalid_request", "expected send_message"));
    };
    validate_known_workspace(state, workspace_id)?;
    let owner = sender_source.as_deref() == Some(OWN_TERMINAL);
    if let Some(source) = sender_source
        && !(owner && from.is_none())
        && !["shell_hook", "given", "mcp"].contains(&source.as_str())
    {
        return Err(error(
            "invalid_message",
            "The sender source is shell_hook, given or mcp, or terminal without a session",
        ));
    }
    if !to_paths.is_empty() && to.is_some() {
        return Err(error(
            "invalid_message",
            "A message to the sessions concerned with files cannot also name one session; send one or the other",
        ));
    }
    if let Some(from) = from
        && known_session(state, from)?.workspace_id != *workspace_id
    {
        return Err(error(
            "sender_not_in_workspace",
            "The sending session belongs to another workspace; send from a session of this one; `langspan session start` registers one",
        ));
    }
    let to = match to {
        None if !to_paths.is_empty() => Recipient::Paths {
            paths: normalized_paths(to_paths)?,
            at_ms: now_ms,
            generation: state.generation,
        },
        Some(to) => {
            validate_id(to, "session ID")?;
            ensure(
                sessions_of_agent(state, to).any(|it| it.workspace_id == *workspace_id),
                ErrorCode::RecipientNotFound.as_str(),
                "The recipient is not a session of this workspace; `langspan status` lists them",
            )?;
            if from.as_ref() == Some(to) {
                return Err(error(
                    "invalid_message",
                    "A session cannot send a message to itself; use `remember` for a note",
                ));
            }
            Recipient::Session {
                session_id: to.clone(),
            }
        }
        None => Recipient::Everyone {},
    };
    if let Recipient::Paths { paths, .. } = &to
        && paths.len() > BRIEF_PATHS
    {
        return Err(error(
            "invalid_message",
            "A message addresses sessions by at most 8 files",
        ));
    }
    sent(
        state,
        request_id,
        now_ms,
        workspace_id,
        (from.clone(), to),
        text,
        paths,
        (sender_source.clone()).filter(|_| owner || from.is_some()),
    )
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_handoff(
    state: &State,
    session_id: &String,
    text: &str,
    paths: &[String],
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let session = known_session(state, session_id)?;
    sent(
        state,
        request_id,
        now_ms,
        &session.workspace_id,
        (
            Some(session_id.clone()),
            Recipient::NextSession { reserved_for: None },
        ),
        text,
        paths,
        None,
    )
}

pub(crate) fn decide_observe_note_anchors(
    state: &State,
    workspace_id: &str,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::NoteAnchorsObserved { changed: 0 },
    })
}

pub(crate) fn decide_note_anchors_prepared(
    state: &State,
    workspace_id: &String,
    index: &AnchorIndex,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    let events: Vec<Event> = state
        .notes
        .get(workspace_id)
        .into_iter()
        .flatten()
        .filter_map(|note| {
            let (anchor, held) = note.anchor.as_ref().zip(note.anchor_state)?;
            let (anchor_now, state_now) = anchors::observe(anchor, &note.paths, index);
            (anchor_now != *anchor || state_now != held).then(|| Event::NoteAnchorChanged {
                workspace_id: workspace_id.clone(),
                note_id: note.note_id.clone(),
                anchor: anchor_now,
                state: state_now,
            })
        })
        .collect();
    Ok(Decision {
        outcome: Outcome::NoteAnchorsObserved {
            changed: u32::try_from(events.len()).unwrap_or(u32::MAX),
        },
        events,
    })
}

#[allow(clippy::too_many_arguments, clippy::ptr_arg)]
pub(crate) fn decide_remember_prepared(
    state: &State,
    workspace_id: &String,
    author: &Option<String>,
    text: &String,
    paths: &[String],
    symbol: &Option<String>,
    tags: &[String],
    index: &Option<AnchorIndex>,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    if let Some(author) = author {
        known_session(state, author)?;
    }
    let paths = if paths.is_empty() {
        Vec::new()
    } else {
        normalized_paths(paths)?
    };
    let tags = anchors::validate_tags(tags)?;
    let (anchor, anchor_state) = match symbol {
        Some(name) => {
            let (anchor, held) = anchors::resolve(name, &paths, index.as_ref())?;
            (Some(anchor), Some(held))
        }
        None => (None, None),
    };
    let note = Note {
        note_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        author: author.clone(),
        text: text.clone(),
        paths,
        anchor,
        anchor_state,
        tags,
    };
    validate_note(&note)?;
    Ok(Decision {
        events: vec![Event::Remembered {
            note: note.clone(),
            at: Some(Stamp {
                at_ms: now_ms,
                generation: state.generation,
            }),
        }],
        outcome: Outcome::Remembered { note },
    })
}

pub(crate) fn decide_forget(
    state: &State,
    workspace_id: &String,
    note_id: &String,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_request_id(note_id)?;
    let removed = state
        .notes
        .get(workspace_id)
        .is_some_and(|notes| notes.iter().any(|note| &note.note_id == note_id));
    let decided = state.decisions.get(workspace_id).is_some_and(|held| {
        held.iter()
            .any(|kept| &kept.decision.decision_id == note_id)
    });
    let removed = removed || decided;
    Ok(Decision {
        events: if decided {
            vec![Event::DecisionForgotten {
                workspace_id: workspace_id.clone(),
                decision_id: note_id.clone(),
            }]
        } else if removed {
            vec![Event::Forgotten {
                workspace_id: workspace_id.clone(),
                note_id: note_id.clone(),
            }]
        } else {
            Vec::new()
        },
        outcome: Outcome::Forgotten {
            note_id: note_id.clone(),
            removed,
        },
    })
}

pub(crate) fn decide_recall(
    state: &State,
    workspace_id: &str,
    query: &str,
    path: &Option<String>,
    limit: &u32,
) -> Result<Decision, CoreError> {
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Recall {
            recall: recall_notes(state, workspace_id, query, path.as_deref(), *limit)?,
        },
    })
}

pub(crate) fn apply_remembered(state: &mut State, note: &Note) -> Result<(), CoreError> {
    validate_note(note)?;
    validate_known_workspace(state, &note.workspace_id)?;
    let notes = state.notes.entry(note.workspace_id.clone()).or_default();
    notes.retain(|held| held.note_id != note.note_id);
    notes.insert(0, note.clone());
    notes.truncate(MAX_NOTES);
    Ok(())
}

pub(crate) fn apply_forgotten(
    state: &mut State,
    workspace_id: &String,
    note_id: &String,
) -> Result<(), CoreError> {
    if let Some(notes) = state.notes.get_mut(workspace_id) {
        notes.retain(|note| &note.note_id != note_id);
    }
    Ok(())
}

pub(crate) fn apply_note_anchor_changed(
    state: &mut State,
    workspace_id: &String,
    note_id: &String,
    anchor: &NoteAnchor,
    anchor_state: &AnchorState,
) -> Result<(), CoreError> {
    if let Some(note) = state
        .notes
        .get_mut(workspace_id)
        .and_then(|notes| notes.iter_mut().find(|note| &note.note_id == note_id))
        .filter(|note| note.anchor.is_some())
    {
        let mut changed = note.clone();
        changed.anchor = Some(anchor.clone());
        changed.anchor_state = Some(*anchor_state);
        validate_note(&changed)?;
        *note = changed;
    }
    Ok(())
}

pub(crate) fn apply_message_sent(state: &mut State, message: &Message) -> Result<(), CoreError> {
    validate_message(message)?;
    validate_known_workspace(state, &message.workspace_id)?;
    if !message.acknowledged.is_empty() {
        return Err(error("invalid_event", "A message is sent unacknowledged"));
    }
    if matches!(
        message.to,
        Recipient::NextSession {
            reserved_for: Some(_)
        }
    ) {
        return Err(error(
            "invalid_event",
            "A new handoff has no reserved recipient",
        ));
    }
    mail::send(state, message.clone());
    Ok(())
}
