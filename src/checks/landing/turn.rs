//! The push turn held around a landing's work (issue #886): taken, waiting
//! in line; renewed while the work runs; released on every return. `land`
//! makes one run in it, and a batch of landings as many as it needs.

use super::{
    Check, GIT_BUDGET, Landed, LandingAttempt, SNAPSHOT_BUDGET, Target, ask, attempt, hold,
    read_state, root_in, step_id, validate, wait_for_turn,
};
use langspan_core::{AttemptResult, Command, MAX_LANDING_ATTEMPTS, MAX_TURN_WAIT_MS, Turn};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// Who holds a target's push turn and who waits for it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct QueueView {
    pub workspace_id: String,
    pub onto: String,
    pub holder: Option<Turn>,
    pub held_ms: Option<u64>,
    pub waiting: Vec<langspan_core::QueuedLanding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_failures: Vec<String>,
    /// Filled in only for the person who asks with `land-queue`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<super::Held>,
}

/// One attempt at landing `target` while the push turn is held: the
/// signature of [`attempt`] with the turn bound. `request_id` names the
/// attempt's steps, so each run in one turn needs its own.
pub(super) type Run<'a> =
    dyn FnMut(&Target, &str, &super::submission::BatchRun) -> Result<Landed, crate::Error> + 'a;

/// What a landing in line for the push turn does when it gets no place.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Waiter {
    /// Asks again through a coordinator's outage; a full line ends it.
    Named,
    /// Ends once the coordinator stays away; a full line ends it.
    Batched,
    /// A saved submission: as `Batched`, but asks again while the line is
    /// full. Its supervisor resumes it after an outage.
    Submitted,
}

pub(super) fn take(
    state: &Path,
    target: &Target,
    session: Option<&str>,
    ttl_ms: u64,
    queue: Option<langspan_core::TurnQueueing>,
    id: String,
) -> Result<langspan_core::Outcome, crate::Error> {
    Ok(crate::ipc::client::call(
        state,
        &crate::protocol::Request::new(
            id,
            Command::TakeTurn {
                workspace_id: target.workspace_id.clone(),
                onto: target.onto.clone(),
                session_id: session.map(Into::into),
                ttl_ms,
                turn_id: None,
                queue,
            },
        ),
    )?
    .outcome)
}

pub(super) fn renew(
    state: &Path,
    request: &str,
    turn: &Turn,
    ttl_ms: u64,
    step: &str,
) -> Result<u16, crate::Error> {
    ask(
        state,
        super::fresh_id(request, "renew", &[step]),
        Command::TakeTurn {
            workspace_id: turn.workspace_id.clone(),
            onto: turn.onto.clone(),
            session_id: turn.session_id.clone(),
            ttl_ms,
            turn_id: Some(turn.turn_id.clone()),
            queue: None,
        },
    )
    .map(|response| response.version)
}

/// Take the push turn for `target`'s branch (waiting in line up to
/// `wait_s`), run `work` while holding and renewing it, and release it on
/// every return. `runs` is how many gate runs `work` may make, which bounds
/// how long the turn is renewed. `Err(Landed)` is the result when the turn
/// was not taken; otherwise `work`'s result and how long the wait took.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn with_turn<T>(
    state_dir: &Path,
    request_id: &str,
    target: &Target,
    check_again: Option<&Check>,
    session_id: Option<&str>,
    wait_s: u64,
    runs: u32,
    waiter: Waiter,
    work: impl FnOnce(&Path, &Turn, u64, &mut Vec<LandingAttempt>) -> Result<T, crate::Error>,
) -> Result<Result<(Result<T, crate::Error>, u64), Landed>, crate::Error> {
    let state = read_state(state_dir)?;
    let root = root_in(&state, &target.workspace_id)?;
    let one = GIT_BUDGET * 3
        + SNAPSHOT_BUDGET * 2
        + check_again.map_or(Duration::ZERO, |check| Duration::from_secs(check.timeout_s))
        + Duration::from_secs(60);
    let ttl = (hold::ttl(), one * MAX_LANDING_ATTEMPTS as u32 * runs.max(1));
    let ttl_ms = u64::try_from(ttl.0.as_millis()).unwrap_or(u64::MAX);
    let waited = Instant::now();
    let turn = match wait_for_turn(
        state_dir,
        request_id,
        target,
        session_id,
        ttl_ms,
        Duration::from_secs(wait_s),
        waiter,
    )? {
        Ok(turn) => turn,
        Err(busy) => return Ok(Err(*busy)),
    };
    let waited_ms = u64::try_from(waited.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut attempts = Vec::new();
    let result = hold::keep(state_dir, request_id, target, &turn, ttl, || {
        work(&root, &turn, ttl_ms, &mut attempts)
    });
    if result.is_err() && attempts.len() < MAX_LANDING_ATTEMPTS {
        attempts.push(LandingAttempt {
            target_oid: None,
            commit_oid: None,
            result: AttemptResult::Error {},
        });
    }
    let keep_from = attempts.len().saturating_sub(MAX_LANDING_ATTEMPTS);
    let attempts = attempts.split_off(keep_from);
    if let Err(error) = ask(
        state_dir,
        step_id(request_id, "release", &[]),
        Command::ReleaseTurn {
            workspace_id: target.workspace_id.clone(),
            onto: target.onto.clone(),
            turn_id: turn.turn_id.clone(),
            attempts,
        },
    ) {
        crate::text::log_line::log_json(&serde_json::json!({
            "level": "warn",
            "message": format!("could not release the push turn; it ends at its deadline: {error}"),
        }));
    }
    Ok(Ok((result, waited_ms)))
}

/// Land in batches (issue #886): take the push turn for `target`'s branch,
/// then let `work` make as many runs as it needs while the turn is held,
/// each an [`attempt`] on a target of its choosing. `runs` bounds how many.
/// `Err(Landed)`: the turn was not taken.
#[allow(clippy::too_many_arguments)]
pub(super) fn land_batched<T>(
    state_dir: &Path,
    request_id: &str,
    target: &Target,
    check: &Check,
    session_id: Option<&str>,
    wait_s: u64,
    runs: u32,
    waiter: Waiter,
    work: impl FnOnce(&mut Run) -> Result<T, crate::Error>,
) -> Result<Result<T, Landed>, crate::Error> {
    validate(request_id, target, Some(check))?;
    if wait_s > MAX_TURN_WAIT_MS / 1000 {
        return Err(format!(
            "a landing waits 0 to {} seconds for the push turn",
            MAX_TURN_WAIT_MS / 1000
        )
        .into());
    }
    let turned = with_turn(
        state_dir,
        request_id,
        target,
        Some(check),
        session_id,
        wait_s,
        runs,
        waiter,
        |root, turn, ttl_ms, attempts| {
            let mut run = |target: &Target, id: &str, batch: &super::submission::BatchRun| {
                validate(id, target, Some(check))?;
                attempt(
                    state_dir,
                    root,
                    id,
                    target,
                    Some(check),
                    turn,
                    ttl_ms,
                    attempts,
                    batch,
                )
                .or_else(super::retention::landing_refusal)
            };
            work(&mut run)
        },
    )?;
    match turned {
        Ok((result, _)) => result.map(Ok),
        Err(busy) => Ok(Err(busy)),
    }
}
