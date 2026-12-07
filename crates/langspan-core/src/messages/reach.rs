use crate::*;

/// Whether `session_id` is still owed `message`. A handoff is owed to any
/// other session until one takes it; `handoffs` is false mid-turn.
pub(crate) fn owed_to(message: &Message, session_id: &str, handoffs: bool) -> bool {
    message.from.as_deref() != Some(session_id)
        && !message.acknowledged.iter().any(|held| held == session_id)
        && match &message.to {
            Recipient::Session { session_id: to } => to == session_id,
            Recipient::Everyone {} => true,
            Recipient::NextSession { reserved_for } => {
                handoffs
                    && reserved_for
                        .as_deref()
                        .is_none_or(|owner| owner == session_id)
            }
            // Whether the session is concerned is `reaches`'s question.
            Recipient::Paths { .. } => true,
        }
}

/// Whether `message` may be given to `me` now. Only a message to the
/// sessions concerned with files is ever held back: it reaches `me` while
/// it is within `BRIEF_HORIZON_MS` of its send on this daemon's run, and one
/// of its files is among those `me` holds, declared, edited or read.
pub(crate) fn reaches(state: &State, me: &Session, message: &Message, now_ms: u64) -> bool {
    let Recipient::Paths {
        paths,
        at_ms,
        generation,
        ..
    } = &message.to
    else {
        return true;
    };
    *generation == state.generation && now_ms.saturating_sub(*at_ms) <= BRIEF_HORIZON_MS && {
        let concerned = concerned_paths(state, me, now_ms);
        paths.iter().any(|path| concerned.contains(path))
    }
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
                    && reaches(state, session, &message, now_ms)
            })
            .map(|session| session.session_id.clone())
            .collect();
        sessions.sort();
        sessions
    });
    Outcome::MessageSent {
        message,
        now_concerned,
        pushed: None,
        reason: None,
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
