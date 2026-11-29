//! How a message reaches a session, and a message pushed into the
//! recipient's running session at once (ADR 0048): the core's part. It
//! checks that a message sent with `now` names one session on this machine
//! and answers it as not pushed; the daemon's push path changes that answer
//! when it pushes.

use serde::{Deserialize, Serialize};

use crate::{Command, CoreError, Decision, Outcome, State, messages, validate::error};

/// `send_message`: with `now`, checked first and answered as not pushed.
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
        remote,
        sender_source,
        now,
    } = command
    else {
        return Err(error("invalid_request", "expected send_message"));
    };
    check(*now, to.as_ref(), *remote)?;
    messages::decide_send_message(
        state,
        workspace_id,
        (from, sender_source),
        to,
        text,
        (paths, to_paths, to_symbol),
        *remote,
        request_id,
        now_ms,
    )
    .map(|decision| not_yet(decision, *now))
}

/// `ack_message`: recorded as delivered by the session's own push or ack.
pub(crate) fn decide_ack(
    state: &State,
    command: &Command,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let Command::AckMessage {
        session_id,
        message_id,
        pushed,
    } = command
    else {
        return Err(error("invalid_request", "expected ack_message"));
    };
    let via = if *pushed {
        Delivery::Push
    } else {
        Delivery::Ack
    };
    messages::decide_ack_message(state, (session_id, message_id), via, now_ms)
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
    /// Pushed into the running session by its `langspan mcp` process
    /// (ADR 0048).
    Push,
}

/// Why a message sent with `now` was not pushed into the recipient's
/// running session. It waits for the recipient's next hook.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PushReason {
    /// The recipient's session did not turn pushes on.
    NotAccepting,
    /// It did, and no `langspan mcp` process of it is listening now.
    NoListener,
    /// Its listener did not confirm the push within the bound.
    Timeout,
    /// It was pushed a message too recently.
    RateLimited,
}

/// A message sent with `now` goes to one named session on this machine.
pub(crate) fn check(now: bool, to: Option<&String>, remote: bool) -> Result<(), CoreError> {
    if now && (to.is_none() || remote) {
        return Err(error(
            "invalid_message",
            "A message pushed at once goes to one session on this machine; name it with --to, and leave out --remote",
        ));
    }
    Ok(())
}

/// `decision`, for a message sent with `now`, answered as not pushed.
pub(crate) fn not_yet(mut decision: Decision, now: bool) -> Decision {
    if let Outcome::MessageSent { pushed, reason, .. } = &mut decision.outcome
        && now
    {
        (*pushed, *reason) = (Some(false), Some(PushReason::NotAccepting));
    }
    decision
}
