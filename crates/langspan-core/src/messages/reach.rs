use crate::*;
use std::ops::Bound;

/// Whether `session_id` is still owed `message`. A handoff is owed to any
/// other session until one takes it; `handoffs` is false mid-turn.
pub(crate) fn owed_to(message: &Message, session_id: &str, handoffs: bool) -> bool {
    message.from.as_deref() != Some(session_id)
        && !message.acknowledged.iter().any(|held| held == session_id)
        && match &message.to {
            Recipient::Session { session_id: to } => agent(to) == agent(session_id),
            Recipient::Everyone {} => true,
            Recipient::NextSession { reserved_for } => {
                handoffs
                    && reserved_for
                        .as_deref()
                        .is_none_or(|owner| owner == session_id)
            }
            Recipient::Paths { .. } => true,
        }
}

/// The agent of a session. At work in a second folder it has a second ID there,
/// `ID.w<hex>` (Antigravity gives every folder one): one reader, one sender.
pub fn agent(session: &str) -> &str {
    session
        .rsplit_once(".w")
        .filter(|(_, tail)| matches!(tail.len(), 8 | 12))
        .filter(|(_, tail)| tail.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map_or(session, |(agent, _)| agent)
}

pub(crate) fn sessions_of_agent<'a>(
    state: &'a State,
    session: &'a str,
) -> impl Iterator<Item = &'a Session> {
    let me = agent(session);
    let from = (Bound::Included(me), Bound::Unbounded);
    (state.sessions.range::<str, _>(from))
        .map(|(_, other)| other)
        .take_while(move |other| other.session_id.starts_with(me))
        .filter(move |other| agent(&other.session_id) == me)
}

pub(crate) fn ended(state: &State, session: &str) -> bool {
    let activity = state.activity.get(session);
    activity.is_some_and(|activity| activity.ended)
}

/// Whether the session can no longer return: a person can resume a main
/// session under its ID, but not a subagent that ended.
pub(crate) fn is_gone(state: &State, session: &str) -> bool {
    let agent = agent(session);
    let known = (state.sessions.get(agent)).or_else(|| state.sessions.get(session));
    let parent = known.and_then(|known| known.parent.as_deref());
    ended(state, session) && parent.is_some_and(|parent| parent != agent)
}

/// Whether `message` may be given now to a session concerned with the files
/// `concerned`: those it holds, declared, edited or read. Only a message to
/// the sessions concerned with files is ever held back, until one is.
pub(crate) fn reaches(
    state: &State,
    concerned: &Concern<'_>,
    message: &Message,
    now_ms: u64,
) -> bool {
    let Recipient::Paths { paths, .. } = &message.to else {
        return true;
    };
    !mail::expired(message, state.generation, now_ms)
        && paths.iter().any(|path| concerned.contains(path))
}

/// The reply to a send. For a message to files or a name it lists the other
/// sessions of the workspace that `reaches` now: who would be told at a
/// briefing at send time (roadmap E4).
pub(crate) fn sent_outcome(state: &State, message: Message, now_ms: u64) -> Outcome {
    let now_concerned = matches!(message.to, Recipient::Paths { .. }).then(|| {
        let mut sessions: Vec<String> = state
            .sessions
            .values()
            .filter(|session| {
                session.workspace_id == message.workspace_id
                    && session.generation == state.generation
                    && message.from.as_deref() != Some(session.session_id.as_str())
                    && reaches(state, &concern(state, session, now_ms), &message, now_ms)
            })
            .map(|session| session.session_id.clone())
            .collect();
        sessions.sort();
        sessions
    });
    Outcome::MessageSent {
        message,
        now_concerned,
    }
}

/// Whether `me` may take `message` if it is a handoff. A handoff is meant
/// for the next session a person works in, so a headless session (`claude
/// -p`) takes one only when a headless session wrote it: then the next
/// headless run is the kind of session that will carry the work on, as in a
/// scripted pipeline. A person's handoff waits for an interactive session,
/// however many scripted runs start first. A subagent never takes one: it
/// works for its parent, which takes it if it is owed.
pub(crate) fn takes_handoff(state: &State, me: &Session, message: &Message) -> bool {
    if !matches!(message.to, Recipient::NextSession { .. }) {
        return true;
    }
    if me.parent.is_some() {
        return false;
    }
    !me.headless
        || message
            .from
            .as_deref()
            .and_then(|from| state.sessions.get(from))
            .is_some_and(|sender| sender.headless)
}
