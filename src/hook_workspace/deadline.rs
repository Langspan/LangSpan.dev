use crate::ipc::client::{ClientError, call_until};
use crate::protocol::{Request, Response};
use langspan_core::{Command, ErrorCode, Outcome};
use std::{
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};

/// A coordinator still accepts connections in the moment it ends, so one
/// start may find it, and the call after it nobody.
const MOST_STARTS: u32 = 5;
const BEFORE_A_START: Duration = Duration::from_millis(10);

/// Set by `langspan hook` and `mcp`; unset elsewhere: a test has no program to start.
pub(crate) static START: OnceLock<fn(&Path, Instant) -> bool> = OnceLock::new();

fn start_again(state: &Path, by: Instant) -> bool {
    let wait = crate::process::bounded::wait_for_deadline;
    START.get().is_some_and(|start| {
        wait_to_retry(by, BEFORE_A_START, Instant::now, wait)
            && start(
                state,
                Instant::now() + by.saturating_duration_since(Instant::now()) / 2,
            )
    })
}

#[derive(Clone, Copy)]
pub(crate) struct HookDeadline {
    pub(crate) by: Instant,
    pre_tool: bool,
}

impl From<Instant> for HookDeadline {
    fn from(by: Instant) -> Self {
        Self::new(by, false)
    }
}

impl HookDeadline {
    pub(crate) fn new(by: Instant, pre_tool: bool) -> Self {
        Self { by, pre_tool }
    }

    pub(crate) fn call(self, state: &Path, request: &Request) -> Result<Response, ClientError> {
        let mut starts = 0;
        loop {
            let reply = self.call_with(
                matches!(request.command, Command::AdmitTool { .. }),
                |by| call_until(state, request, by),
                Instant::now,
                crate::process::bounded::wait_for_deadline,
            );
            let is_gone = matches!(reply, Err(ClientError::Unavailable(_)));
            if !is_gone || starts == MOST_STARTS || !start_again(state, self.by) {
                return reply;
            }
            starts += 1;
        }
    }

    fn call_with(
        self,
        mut reconcile: bool,
        mut call: impl FnMut(Instant) -> Result<Response, ClientError>,
        now: impl Fn() -> Instant,
        mut wait: impl FnMut(Instant),
    ) -> Result<Response, ClientError> {
        let mut backoff = Duration::from_millis(10);
        loop {
            let reply = call(self.by);
            let retry = match &reply {
                Ok(response) => matches!(&response.outcome, Outcome::Error { code, .. }
                    if code == ErrorCode::CoordinationUnavailable.as_str()),
                Err(ClientError::Unavailable(_)) => std::mem::take(&mut reconcile),
                Err(_) => false,
            };
            if !self.pre_tool || !retry {
                return reply;
            }
            if !wait_to_retry(self.by, backoff, &now, &mut wait) {
                return reply;
            }
            backoff = (backoff * 2).min(Duration::from_millis(50));
        }
    }
}

fn wait_to_retry(
    by: Instant,
    backoff: Duration,
    now: impl Fn() -> Instant,
    mut wait: impl FnMut(Instant),
) -> bool {
    let next = now() + backoff;
    if next >= by {
        return false;
    }
    wait(next);
    now() < by
}

#[cfg(test)]
mod retry {
    use super::*;

    #[test]
    fn a_busy_hook_spaces_every_retry_within_its_original_budget() {
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let by = start + Duration::from_millis(200);
        let mut attempts = Vec::new();
        let busy = Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: "busy".into(),
            replayed: false,
            generation: 0,
            lease_valid: None,
            outcome: Outcome::Error {
                code: ErrorCode::CoordinationUnavailable.as_str().into(),
                message: "workspace reader busy".into(),
            },
        };
        let reply = HookDeadline::new(by, true).call_with(
            false,
            |deadline| {
                assert_eq!(deadline, by);
                assert!(clock.get() < by);
                attempts.push((clock.get() - start).as_millis());
                Ok(busy.clone())
            },
            || clock.get(),
            |next| {
                assert!(next > clock.get() && next < by);
                clock.set(next);
            },
        );
        assert_eq!(attempts, [0, 10, 30, 70, 120, 170]);
        assert_eq!(clock.get() - start, Duration::from_millis(170));
        assert_eq!(reply, Ok(busy));
    }

    #[test]
    fn a_backoff_that_reaches_or_crosses_the_deadline_returns_immediately() {
        let budget = Duration::from_millis(300);
        for backoff in [budget, budget * 2] {
            let start = Instant::now();
            assert!(!wait_to_retry(
                start + budget,
                backoff,
                || start,
                |until| panic!("waited {:?}", until - start),
            ));
        }
    }

    #[test]
    fn busy_reader_exhausts_the_original_hook_budget() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let config = crate::hook::Config::new(
            "state".into(),
            "demo",
            "root".into(),
            crate::install::Vendor::ClaudeCode,
        );
        assert_eq!(config.budget, ms(1500));
        let by = start + config.budget;
        let busy = Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: "busy".into(),
            replayed: false,
            generation: 0,
            lease_valid: None,
            outcome: Outcome::Error {
                code: ErrorCode::CoordinationUnavailable.as_str().into(),
                message: "workspace reader busy".into(),
            },
        };
        for overshoot in [ms(0), ms(178)] {
            let clock = std::cell::Cell::new(start);
            let mut attempts = 0;
            let reply = HookDeadline::new(by, true).call_with(
                false,
                |deadline| {
                    assert_eq!(deadline, by);
                    assert!(clock.get() < by);
                    attempts += 1;
                    Ok(busy.clone())
                },
                || clock.get(),
                |next| {
                    assert!(next < by);
                    clock.set(if next == start + ms(1470) {
                        by + overshoot
                    } else {
                        next
                    });
                },
            );
            assert_eq!(reply, Ok(busy.clone()));
            assert_eq!(attempts, 31);
            assert_eq!(clock.get() - start, ms(1500) + overshoot);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/properties/hosts_retry.rs"]
mod properties;
