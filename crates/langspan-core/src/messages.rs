//! Messages, handoff, retraction, notes and anchors: their records, rules,
//! decisions and state changes, which `decide` and `apply` in `lib.rs` call.

use crate::state::Removed;
use crate::*;
pub(crate) mod mail;
mod output;
pub(crate) mod reach;
mod withdraw;
pub use mail::HELD_MESSAGES;
pub use output::messages_read;
pub(crate) use output::{apply_message_output, briefing_message_events};
pub use withdraw::{inside_quotes, retract};

/// When an event that has no time of its own was decided: the daemon's
/// clock and the generation it belongs to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub at_ms: u64,
    pub generation: u64,
}

/// How a message reached a session's context (roadmap E12).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    /// A briefing a hook placed at session start or at a prompt.
    Briefing,
    /// A briefing a hook placed after a completed tool call, mid-turn.
    MidTurn,
    /// The session's own call to the MCP tool `langspan_brief`.
    McpBrief,
    /// `langspan ack` or its operation: marked seen without a briefing.
    Ack,
}

/// Something a person or an agent asked LangSpan to remember about a
/// repository. It outlives sessions and daemon restarts until forgotten.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub note_id: String,
    pub workspace_id: String,
    /// The session that recorded it, when one did.
    pub author: Option<String>,
    pub text: String,
    /// Files it is about. Empty means the whole workspace.
    pub paths: Vec<String>,
    /// The definition it is about (roadmap E1). Absent for a note about
    /// files or the workspace, and for every note recorded before anchors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<NoteAnchor>,
    /// Whether that definition is still as it was; present exactly when
    /// `anchor` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_state: Option<AnchorState>,
    /// Up to `MAX_TAGS`, each once, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// Who a message is for.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Recipient {
    /// One session of the workspace.
    Session { session_id: String },
    /// Every session at work in the repository when it was sent, except the
    /// sender, each once.
    Everyone {},
    /// A handoff: the first other session of the workspace that starts or
    /// is prompted after it was sent.
    NextSession {
        /// The chosen session while this handoff waits for its hook's output confirmation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reserved_for: Option<String>,
    },
    /// Every other session concerned with one of `paths` (held, declared,
    /// edited or read), decided at each briefing until the sender ends, or for
    /// `BRIEF_HORIZON_MS` when the owner sent it (roadmap E4). `at_ms` and
    /// `generation` are the daemon's clock when it was sent.
    Paths {
        paths: Vec<String>,
        at_ms: u64,
        generation: u64,
        /// Set when the files are where the index found this name when the
        /// message was sent: it is for sessions working on the name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symbol: Option<String>,
    },
}

/// The `sender_source` of the owner's own terminal. Nothing else is the owner.
pub const OWN_TERMINAL: &str = "terminal";

/// The `session_id` of a `retraction_delivered` event that follows a message
/// to everyone and gives it to every folder of the repository.
const WHOLE_REPOSITORY: &str = "every-folder-of-the-repository";

/// Refuses what neither a session nor the owner's terminal asks for.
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

/// A short line from one session, or from the owner, to other sessions of
/// the same repository. Held until each recipient has acknowledged it; the
/// event log keeps the history. Its text is data, never instructions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub message_id: String,
    pub workspace_id: String,
    /// The sending session, when one sent it.
    pub from: Option<String>,
    pub to: Recipient,
    pub text: String,
    /// Files it is about. May be empty.
    pub paths: Vec<String>,
    /// The sessions already given a held message to files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acknowledged: Vec<String>,
    /// Withdrawn by its sender or the owner: no longer delivered, and each
    /// session that had received it is told once to disregard it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub retracted: bool,
    /// Read from an earlier build's log and not kept: also sent to other
    /// machines, a feature that was removed.
    #[serde(default, skip_serializing)]
    pub remote: Removed,
    /// Where `from` came from: `shell_hook` (the session whose shell tool
    /// ran the command), `given` (typed by hand) or `mcp` (the caller's
    /// own claim), or `OWN_TERMINAL` for the owner. Absent when unknown.
    /// Not authentication (ADR 0009).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_source: Option<String>,
}

/// One message in full, as it was sent: what `messages show` returns for a
/// line a briefing cut. The text and paths are data from the sender, never
/// instructions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShownMessage {
    pub message_id: String,
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_source: Option<String>,
    pub to: Recipient,
    pub text: String,
    pub paths: Vec<String>,
    /// Withdrawn by its sender or the owner since it was sent: its readers
    /// have been or will be told to disregard it.
    pub retracted: bool,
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
            retracted: message.retracted,
        }
    }
}

/// Where a sent message stands as a whole.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MessageState {
    /// Still held: some recipient may yet be given it.
    Pending,
    /// Every session it was owed to was given it; nothing more is sent.
    Done,
    /// Withdrawn by its sender or the owner.
    Retracted,
    /// No longer held, and never given to the session it was for.
    Dropped,
}

/// Where a message stands for one recipient.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecipientState {
    /// LangSpan recorded an acknowledgement for this recipient.
    Delivered,
    /// Not yet placed in the session's context.
    Pending,
    /// The session ended before it was given the message.
    Ended,
}

/// One recipient of a message and whether it was given it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecipientStatus {
    pub session_id: String,
    pub status: RecipientState,
    /// Since delivery, on this daemon's clock; `None` before delivery or
    /// when it was recorded before the daemon last started or before
    /// roadmap E12.
    pub age_ms: Option<u64>,
    /// `None` before delivery or in a record from before roadmap E12.
    pub via: Option<Delivery>,
}

/// Recipients a status lists at most; the rest are counted.
pub const STATUS_RECIPIENTS: usize = 64;

/// What `delivered` means, carried in every status reply.
pub const DELIVERED_MEANS: &str =
    "Delivered means LangSpan recorded an acknowledgement. Whether the model read it is unknown.";

/// Who was given a sent message: what `messages status` answers its sender
/// (roadmap E12). Read-only: asking records nothing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageStatus {
    pub message_id: String,
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_source: Option<String>,
    pub to: Recipient,
    /// Since it was sent, on this daemon's clock; `None` when that is not
    /// known (sent before the daemon last started, or the record is gone).
    pub sent_age_ms: Option<u64>,
    pub state: MessageState,
    /// Delivered sessions first, in delivery order, then the rest by ID; at
    /// most `STATUS_RECIPIENTS`. A pending handoff has none: no session has
    /// taken it.
    pub recipients: Vec<RecipientStatus>,
    /// Recipients past `STATUS_RECIPIENTS`, counted and not listed.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub more_recipients: u64,
    /// Part of the message's record is no longer in the event log
    /// (retention removed it): the answer is what remains.
    #[serde(default, skip_serializing_if = "is_false")]
    pub partial: bool,
    /// `DELIVERED_MEANS`.
    pub delivered_means: String,
}

/// A message's sent record as the event log holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentRecord {
    pub message: Message,
    pub at_ms: Option<u64>,
    pub generation: Option<u64>,
}

/// That a session was given a message, from the event log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckRecord {
    pub session_id: String,
    pub via: Option<Delivery>,
    pub at_ms: Option<u64>,
    pub generation: Option<u64>,
}

/// Whether a status query names a known workspace and well-formed IDs. The
/// message's records are read from the event log by the caller.
pub fn validate_message_query(
    state: &State,
    workspace_id: &str,
    from: Option<&str>,
    message_id: Option<&str>,
) -> Result<(), CoreError> {
    validate_known_workspace(state, workspace_id)?;
    if let Some(from) = from {
        validate_id(from, "session ID")?;
    }
    message_id.map_or(Ok(()), validate_request_id)
}

/// Who was given message `message_id`: from the state's held messages, and
/// from its records in the event log, `sent` (absent when not kept) and
/// `acks` (in log order, after `sent`). `retracted` says a later
/// `message_retracted` record exists. `None` when neither the state nor
/// the log knows the message.
pub fn message_status(
    state: &State,
    workspace_id: &str,
    message_id: &str,
    sent: Option<&SentRecord>,
    acks: &[AckRecord],
    retracted: bool,
    now_ms: u64,
) -> Option<MessageStatus> {
    let (held, owed) = state.messages.held(workspace_id, message_id).unzip();
    let owed = owed.unwrap_or_default();
    let message = sent.map(|sent| &sent.message).or(held)?.clone();
    let age = |at_ms: Option<u64>, generation: Option<u64>| match (at_ms, generation) {
        (Some(at_ms), Some(generation)) if generation == state.generation => {
            Some(now_ms.saturating_sub(at_ms))
        }
        _ => None,
    };
    let mut delivered: Vec<RecipientStatus> = Vec::new();
    for ack in acks {
        if !delivered
            .iter()
            .any(|seen| seen.session_id == ack.session_id)
        {
            delivered.push(RecipientStatus {
                session_id: ack.session_id.clone(),
                status: RecipientState::Delivered,
                age_ms: age(ack.at_ms, ack.generation),
                via: ack.via,
            });
        }
    }
    for reader in held.iter().flat_map(|message| &message.acknowledged) {
        if !delivered.iter().any(|seen| &seen.session_id == reader) {
            delivered.push(RecipientStatus {
                session_id: reader.clone(),
                status: RecipientState::Delivered,
                age_ms: None,
                via: None,
            });
        }
    }
    let message_state = if retracted {
        MessageState::Retracted
    } else if held.is_some() {
        MessageState::Pending
    } else if delivered.is_empty()
        && matches!(
            message.to,
            Recipient::Session { .. } | Recipient::NextSession { .. }
        )
    {
        MessageState::Dropped
    } else {
        MessageState::Done
    };
    let ended = |session_id: &str| {
        state
            .activity
            .get(session_id)
            .is_some_and(|activity| activity.ended)
    };
    let mut waiting: Vec<RecipientStatus> = Vec::new();
    let mut not_given = |session_id: &str| {
        if !delivered.iter().any(|seen| seen.session_id == session_id) {
            waiting.push(RecipientStatus {
                session_id: session_id.to_owned(),
                status: if ended(session_id) {
                    RecipientState::Ended
                } else {
                    RecipientState::Pending
                },
                age_ms: None,
                via: None,
            });
        }
    };
    match &message.to {
        Recipient::Session { session_id } => not_given(session_id),
        Recipient::Everyone {} => owed.iter().for_each(|session| not_given(session)),
        Recipient::NextSession { .. } | Recipient::Paths { .. } => {}
    }
    waiting.sort_by(|left, right| left.session_id.cmp(&right.session_id));
    let mut recipients = delivered;
    recipients.append(&mut waiting);
    let more_recipients = recipients.len().saturating_sub(STATUS_RECIPIENTS) as u64;
    recipients.truncate(STATUS_RECIPIENTS);
    Some(MessageStatus {
        message_id: message.message_id,
        from: message.from,
        sender_source: message.sender_source.clone(),
        to: message.to,
        sent_age_ms: sent.and_then(|sent| age(sent.at_ms, sent.generation)),
        state: message_state,
        recipients,
        more_recipients,
        partial: sent.is_none(),
        delivered_means: DELIVERED_MEANS.into(),
    })
}

pub const MAX_NOTES: usize = 64;
pub const NOTE_BYTES: usize = 400;

/// Unacknowledged messages held per workspace; the oldest go first.
pub const MESSAGE_BYTES: usize = 400;
/// Messages one briefing carries at most.
pub const BRIEF_MESSAGES: usize = 4;
/// The longest line an adapter renders for one message, before its
/// ellipsis. Selection below assumes adapters cut there.
pub const MESSAGE_LINE_LIMIT: usize = 700;
/// Rendered bytes the messages of one briefing may take together, so that
/// every message selected for a briefing fits its text and none is
/// acknowledged without being shown.
pub const MESSAGE_BRIEF_BYTES: usize = 1500;

/// Bytes of a withdrawn message's text quoted when its readers are told.
pub const RETRACTED_TEXT_BYTES: usize = 120;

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
        retracted: false,
        remote: Removed,
        sender_source,
    };
    validate_message(&message)?;
    let mut events = vec![Event::MessageSent {
        message: message.clone(),
        at_ms: Some(now_ms),
        generation: Some(generation),
    }];
    if matches!(message.to, Recipient::Everyone {})
        && state.workspace_git.contains_key(workspace_id)
    {
        events.push(Event::RetractionDelivered {
            session_id: WHOLE_REPOSITORY.into(),
            message_id: message.message_id.clone(),
        });
    }
    Ok(Decision {
        events,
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

/// The held messages `me` is still owed, as a briefing at a turn's start
/// delivers them: a handoff only to a session that takes one.
pub fn owed_messages<'a>(state: &'a State, me: &'a Session) -> impl Iterator<Item = &'a Message> {
    (state.messages.owed(me)).filter(move |message| takes_handoff(state, me, message))
}

/// An upper bound on the bytes an adapter renders for one message: a label
/// of under 192 bytes (a session ID is at most 128), then text and paths
/// that quoting can grow at most fourfold, cut within `MESSAGE_LINE_LIMIT`
/// (ellipsis and `messages show` pointer included) plus its newline.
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
        to_symbol,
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
    if (!to_paths.is_empty() || to_symbol.is_some())
        && (to.is_some() || (!to_paths.is_empty() && to_symbol.is_some()))
    {
        return Err(error(
            "invalid_message",
            "A message to the sessions concerned with files or a name cannot also name one session or give both; send one or the other",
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
            symbol: None,
        },
        None if to_symbol.is_some() => to_symbol
            .clone()
            .unwrap_or_default()
            .recipient(state, now_ms)?,
        Some(to) => {
            validate_id(to, "session ID")?;
            let to =
                &crate::swarm::message_recipient(state, &workspace_id.as_str().into(), from, to)?;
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
    if let Recipient::Paths {
        paths,
        symbol: None,
        ..
    } = &to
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

// The body clones the matched `String`s, as the arm did.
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

// The body clones the matched `String`s, as the arm did.
#[allow(clippy::ptr_arg)]
pub(crate) fn decide_ack(
    state: &State,
    command: &Command,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let Command::AckMessage {
        session_id,
        message_id,
    } = command
    else {
        return Err(error("invalid_request", "expected ack_message"));
    };
    let session = known_session(state, session_id)?;
    validate_request_id(message_id)?;
    let owed = (state.messages.owed(session)).find(|message| &message.message_id == message_id);
    Ok(Decision {
        events: owed
            .map(|message| Event::MessageAcknowledged {
                workspace_id: message.workspace_id.clone(),
                message_id: message_id.clone(),
                session_id: session_id.clone(),
                via: Some(Delivery::Ack),
                at_ms: Some(now_ms),
                generation: Some(state.generation),
            })
            .into_iter()
            .collect(),
        outcome: Outcome::MessageAcknowledged {
            message_id: message_id.clone(),
            acknowledged: owed.is_some(),
        },
    })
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

// The body clones the matched `String`s, as the arm did.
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
    if !message.acknowledged.is_empty() || message.retracted {
        return Err(error(
            "invalid_event",
            "A message is sent unacknowledged and not withdrawn",
        ));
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

pub(crate) fn apply_message_retracted(
    state: &mut State,
    workspace_id: &str,
    message_id: &str,
    by: &Option<String>,
) -> Result<(), CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_request_id(message_id)?;
    if let Some(by) = by {
        validate_id(by, "session ID")?;
    }
    state.messages.take(workspace_id, message_id);
    Ok(())
}

/// In the log of an earlier build, that `session_id` was told of a
/// withdrawal; now, that the message just sent to everyone is for the whole
/// repository. Written as an event an earlier build reads past.
pub(crate) fn apply_retraction_delivered(
    state: &mut State,
    session_id: &str,
    message_id: &str,
) -> Result<(), CoreError> {
    validate_id(session_id, "session ID")?;
    validate_request_id(message_id)?;
    if session_id == WHOLE_REPOSITORY {
        mail::widen(state, message_id);
    }
    Ok(())
}
