//! A message pushed into the recipient's running session at once (ADR 0048):
//! the core's part. It checks that a message sent with `now` names one
//! session on this machine and answers it as not pushed; the daemon's push
//! path changes that answer when it pushes.

use serde::{Deserialize, Serialize};

use crate::{CoreError, Decision, Outcome, validate::error};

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
