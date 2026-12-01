//! Reserved numbers (issue #299, ADR 0044): a session takes the next number
//! of a named counter, such as the next ADR or migration, before it uses
//! it, so that a session in another worktree of the repository takes
//! another. Advisory, like an intent: it holds and refuses no file.

use serde::{Deserialize, Serialize};

use crate::{
    BTreeMap, CoreError, Decision, ErrorCode, Event, Outcome, SessionId, State, WorkspaceId,
    current_session, error,
};

/// Keys counted per scope. A new key past this is refused.
pub const MAX_RESERVATION_KEYS: usize = 256;
/// Claims kept per key, newest first. The highest number is kept apart.
const MAX_RESERVATION_CLAIMS: usize = 16;
/// Other sessions' claims a briefing names, newest first.
const BRIEF_RESERVATIONS: usize = 8;
/// Bytes in a counter's key.
const RESERVATION_KEY_BYTES: usize = 64;

/// One number a session took.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    /// Where the counter counts: the repository ID of the session's
    /// checkout, or its workspace ID outside Git.
    pub scope: String,
    pub key: String,
    pub number: u64,
    pub session_id: String,
    pub workspace_id: String,
    pub at_ms: u64,
}

/// A counter: the highest number it handed out, and its newest claims.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Counter {
    pub(crate) highest: u64,
    pub(crate) claims: Vec<Reservation>,
}

pub(crate) fn validate_key(key: &str) -> Result<(), CoreError> {
    if key.is_empty()
        || key.len() > RESERVATION_KEY_BYTES
        || !key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    {
        return Err(error(
            ErrorCode::InvalidKey.as_str(),
            "A reservation key is 1 to 64 lowercase ASCII letters, digits, dots, underscores or hyphens, such as adr or protocol-version",
        ));
    }
    Ok(())
}

/// The scope of `workspace_id`'s counters: every worktree of its repository,
/// or the workspace alone once a scan has found no Git checkout there. `None`
/// until the first scan's outcome is recorded: counting before then could
/// give two new worktrees of one repository the same number.
fn known_scope(state: &State, workspace_id: &str) -> Option<String> {
    if let Some(git) = state.workspace_git.get(workspace_id) {
        Some(git.repository_id.clone())
    } else {
        state
            .scan_failures
            .contains_key(workspace_id)
            .then(|| workspace_id.to_owned())
    }
}

/// Whether `session_id` is running in this generation: not ended, and its
/// process not known to have exited.
fn live(state: &State, session_id: &str) -> bool {
    current_session(state, session_id).is_ok() && !crate::sessions::finished(state, session_id)
}

fn counter_for<'a>(state: &'a State, scope: &str, key: &str) -> (Option<&'a Counter>, bool) {
    let counters = state.reservations.get(scope);
    let counter = counters.and_then(|c| c.get(key));
    (
        counter,
        counter.is_none() && counters.is_some_and(|c| c.len() >= MAX_RESERVATION_KEYS),
    )
}

pub(crate) fn decide_reserve(
    state: &State,
    session_id: &str,
    key: &str,
    after: u64,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let session = current_session(state, session_id)?;
    validate_key(key)?;
    let scope = known_scope(state, &session.workspace_id).ok_or_else(|| {
        error(
            ErrorCode::ScopeUnknown.as_str(),
            "LangSpan has not yet scanned this workspace, so it cannot tell which repository counts its numbers; reserve again in a few seconds",
        )
    })?;
    let (counter, full) = counter_for(state, &scope, key);
    if full {
        return Err(error(
            ErrorCode::TooManyKeys.as_str(),
            "This repository already counts 256 reservation keys; reserve under an existing key",
        ));
    }
    let number = after
        .max(counter.map_or(0, |c| c.highest))
        .checked_add(1)
        .ok_or_else(|| {
            error(
                ErrorCode::InvalidNumber.as_str(),
                "The number to count after is the largest there is; give the highest number your checkout uses instead",
            )
        })?;
    let held = counter
        .into_iter()
        .flat_map(|c| &c.claims)
        .filter(|c| c.session_id != session_id && live(state, &c.session_id))
        .cloned()
        .collect();
    let reservation = Reservation {
        scope,
        key: key.into(),
        number,
        session_id: session_id.into(),
        workspace_id: session.workspace_id.clone(),
        at_ms: now_ms,
    };
    Ok(Decision {
        events: vec![Event::Reserved {
            reservation: reservation.clone(),
        }],
        outcome: Outcome::Reserved { reservation, held },
    })
}

pub(crate) fn apply_reserved(
    state: &mut State,
    reservation: &Reservation,
) -> Result<(), CoreError> {
    let session = current_session(state, &reservation.session_id)?;
    validate_key(&reservation.key)?;
    let invalid = |msg| error(ErrorCode::InvalidEvent.as_str(), msg);
    if session.workspace_id != reservation.workspace_id {
        return Err(invalid("A reservation must name its session's workspace"));
    }
    // Checked before the scope and key are created: a refused event changes
    // nothing.
    let (counter, full) = counter_for(state, &reservation.scope, &reservation.key);
    if full {
        return Err(invalid("A reservation exceeds the key bound"));
    }
    if reservation.number <= counter.map_or(0, |c| c.highest) {
        return Err(invalid(
            "A reservation must take a number above every earlier one of its key",
        ));
    }
    let counter = state
        .reservations
        .entry(reservation.scope.clone())
        .or_default()
        .entry(reservation.key.clone())
        .or_default();
    counter.highest = reservation.number;
    counter.claims.insert(0, reservation.clone());
    counter.claims.truncate(MAX_RESERVATION_CLAIMS);
    Ok(())
}

/// A Git checkout whose first scans failed counted on its own. Once a scan
/// names its repository, its counters join the repository's, so that no
/// worktree of the repository takes a number it already handed out. A key
/// past the repository's bound stays behind; reserving it there is refused.
pub(crate) fn join_repository(state: &mut State, workspace_id: &str, repository_id: &str) {
    if workspace_id == repository_id {
        return;
    }
    let Some(alone) = state.reservations.remove(workspace_id) else {
        return;
    };
    let counters = state
        .reservations
        .entry(repository_id.to_owned())
        .or_default();
    let mut left = BTreeMap::new();
    for (key, own) in alone {
        if !counters.contains_key(&key) && counters.len() >= MAX_RESERVATION_KEYS {
            left.insert(key, own);
            continue;
        }
        let counter = counters.entry(key).or_default();
        counter.highest = counter.highest.max(own.highest);
        counter.claims.extend(own.claims);
        counter
            .claims
            .sort_by_key(|claim| core::cmp::Reverse((claim.at_ms, claim.number)));
        counter.claims.truncate(MAX_RESERVATION_CLAIMS);
    }
    if !left.is_empty() {
        state.reservations.insert(workspace_id.to_owned(), left);
    }
}

/// The live claims of sessions other than `session_id` in its scope, newest
/// first, at most `BRIEF_RESERVATIONS`.
pub(crate) fn peer_claims(
    state: &State,
    session_id: &SessionId,
    workspace_id: &WorkspaceId,
) -> Vec<Reservation> {
    let scope =
        known_scope(state, workspace_id.as_str()).unwrap_or_else(|| workspace_id.as_str().into());
    let mut claims: Vec<&Reservation> = state
        .reservations
        .get(&scope)
        .into_iter()
        .flat_map(BTreeMap::values)
        .flat_map(|counter| &counter.claims)
        .filter(|c| c.session_id != session_id.as_str() && live(state, &c.session_id))
        .collect();
    claims.sort_by(|a, b| (b.at_ms, b.number, &b.key).cmp(&(a.at_ms, a.number, &a.key)));
    claims.truncate(BRIEF_RESERVATIONS);
    claims.into_iter().cloned().collect()
}
