//! The push turn held around a landing's work (issue #886): taken, waiting
//! in line; renewed while the work runs; released on every return. `land`
//! makes one run in it, and a batch of landings as many as it needs.

use super::{
    Check, GIT_BUDGET, Landed, LandingAttempt, SNAPSHOT_BUDGET, Target, ask, attempt, hold,
    read_state, root_in, step_id, validate, wait_for_turn,
};
use langspan_core::{
    AttemptResult, Command, LeftQueue, MAX_LANDING_ATTEMPTS, MAX_TURN_WAIT_MS, Turn,
};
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
}

/// One attempt at landing `target` while the push turn is held: the
/// signature of [`attempt`] with the turn bound. `request_id` names the
/// attempt's steps, so each run in one turn needs its own.
pub(super) type Run<'a> =
    dyn FnMut(&Target, &str, &super::submission::BatchRun) -> Result<Landed, crate::Error> + 'a;

/// What holds a waiting landing out of the push turn, if anything does,
/// asked before each request for it.
pub(super) struct Waiting<'a> {
    pub held: &'a dyn Fn() -> Result<Option<Landed>, crate::Error>,
    pub overflow: bool,
}

pub(super) type Held<'a> = Option<&'a Waiting<'a>>;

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

/// The hold `held` answers for a landing waiting for `target`'s push turn,
/// taking it out of line when it `joined` one, so a turn is never granted
/// to a landing that may not land.
pub(super) fn held_out(
    state_dir: &Path,
    request_id: &str,
    target: &Target,
    joined: bool,
    held: Held,
) -> Result<Option<Box<Landed>>, crate::Error> {
    let Some(landed) = held.map_or(Ok(None), |waiting| (waiting.held)())? else {
        return Ok(None);
    };
    if joined {
        // If this fails, the coordinator drops it when it stops asking.
        let _ = super::cancel(
            state_dir,
            &target.workspace_id,
            &target.onto,
            request_id,
            LeftQueue::Cancelled,
        );
    }
    Ok(Some(Box::new(landed)))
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
    held: Held,
    work: impl FnOnce(&Path, &Turn, u64, &mut Vec<LandingAttempt>) -> Result<T, crate::Error>,
) -> Result<Result<(Result<T, crate::Error>, u64), Landed>, crate::Error> {
    let state = read_state(state_dir)?;
    let root = root_in(&state, &target.workspace_id)?;
    // The turn's deadline is short and renewed while this landing lives, so
    // a crashed landing blocks the target only that long. Renewing stops
    // after every attempt's fetch, combine, check if one may run, and push.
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
        held,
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
    // A batch makes several runs in one turn; the coordinator keeps the
    // last attempts of the turn.
    let keep_from = attempts.len().saturating_sub(MAX_LANDING_ATTEMPTS);
    let attempts = attempts.split_off(keep_from);
    // Released on every return. If this fails, the turn's deadline ends it.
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
        eprintln!(
            "{}",
            serde_json::json!({
                "level": "warn",
                "message": format!("could not release the push turn; it ends at its deadline: {error}"),
            })
        );
    }
    Ok(Ok((result, waited_ms)))
}

/// Land in batches (issue #886): take the push turn for `target`'s branch,
/// then let `work` make as many runs as it needs while the turn is held,
/// each an [`attempt`] on a target of its choosing. `runs` bounds how many.
/// `Err(Landed)`: the turn was not taken, or `held` held it out of line.
#[allow(clippy::too_many_arguments)]
pub(super) fn land_batched<T>(
    state_dir: &Path,
    request_id: &str,
    target: &Target,
    check: &Check,
    session_id: Option<&str>,
    wait_s: u64,
    runs: u32,
    held: Held,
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
        held,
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
            };
            work(&mut run)
        },
    )?;
    match turned {
        Ok((result, _)) => result.map(Ok),
        Err(busy) => Ok(Err(busy)),
    }
}
