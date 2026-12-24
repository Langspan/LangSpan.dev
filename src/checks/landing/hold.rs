//! Keeping the push turn while the landing that holds it lives (ADR 0054).
//! The turn's deadline is short, and a thread renews it until the landing's
//! work returns, so a landing whose process ended leaves the turn for at
//! most that deadline instead of the gate's whole timeout. Renewing stops at
//! `bound`, the longest the landing's work may take, so no turn is held
//! without a limit. A renewal is the holder asking for its own turn, never
//! liveness: a turn that has ended is not brought back.

use super::{Target, ask, fresh_id};
use langspan_core::{Command, ErrorCode, Turn};
use std::{
    path::Path,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

/// The turn's deadline, counted from each renewal.
const TTL: Duration = Duration::from_secs(60);
/// Renewals per deadline: two may fail before the turn ends.
const RENEWALS_PER_TTL: u32 = 3;

/// The turn's deadline: `TTL`, or for tests only `LANGSPAN_TEST_TURN_TTL_MS`,
/// between 300 ms and `TTL`, so a test can see a turn end without waiting a
/// minute. Not a setting: it is undocumented for users and can only shorten
/// the deadline.
pub(super) fn ttl() -> Duration {
    crate::text::test_setting::var("LANGSPAN_TEST_TURN_TTL_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map(|ms| Duration::from_millis(ms.clamp(300, TTL.as_millis() as u64)))
        .unwrap_or(TTL)
}

fn renew_until_stopped(
    ttl: Duration,
    bound: Duration,
    now: impl Fn() -> Instant,
    stopped: impl Fn(Duration) -> bool,
    mut renew: impl FnMut(u32) -> bool,
) {
    let start = now();
    let until = start + bound;
    let interval = ttl / RENEWALS_PER_TTL;
    let mut next = start + interval;
    for renewal in 1.. {
        if stopped(next.saturating_duration_since(now())) {
            return;
        }
        let sent = now();
        if sent >= until || !renew(renewal) {
            return;
        }
        next = sent + interval;
    }
}

/// Runs `work` while renewing `turn` to `ttl` from now, `RENEWALS_PER_TTL`
/// times per `ttl`, until `work` returns or `bound` has passed.
pub(super) fn keep<T>(
    state_dir: &Path,
    request_id: &str,
    target: &Target,
    turn: &Turn,
    (ttl, bound): (Duration, Duration),
    work: impl FnOnce() -> T,
) -> T {
    let (stop, stopped) = mpsc::channel::<()>();
    let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let stopped = |delay| stopped.recv_timeout(delay) != Err(RecvTimeoutError::Timeout);
            renew_until_stopped(ttl, bound, Instant::now, stopped, |renewal| {
                let renewed = ask(
                    state_dir,
                    fresh_id(request_id, "keep", &[&renewal.to_string()]),
                    Command::TakeTurn {
                        workspace_id: target.workspace_id.clone(),
                        onto: target.onto.clone(),
                        session_id: turn.session_id.clone(),
                        ttl_ms,
                        turn_id: Some(turn.turn_id.clone()),
                        queue: None,
                    },
                );
                let Err(error) = renewed else { return true };
                let error = error.to_string();
                let lost = error.starts_with(ErrorCode::TurnLost.as_str());
                crate::text::log_line::log_json(&serde_json::json!({
                    "level": "warn",
                    "message": format!("could not renew the push turn: {error}"),
                }));
                !lost
            });
        });
        let result = work();
        drop(stop);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn renewal_reply_latency_counts_toward_the_next_request() {
        let start = Instant::now();
        let now = Cell::new(start);
        let mut requests = Vec::new();
        renew_until_stopped(
            Duration::from_millis(600),
            Duration::from_secs(5),
            || now.get(),
            |delay| {
                now.set(now.get() + delay);
                false
            },
            |renewal| {
                requests.push((now.get() - start).as_millis());
                if renewal == 1 {
                    now.set(now.get() + Duration::from_millis(450));
                }
                renewal < 3
            },
        );
        assert_eq!(requests, [200, 650, 850]);
    }
}
