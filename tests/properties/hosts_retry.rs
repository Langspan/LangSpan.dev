//! Issue #1294: the hook's wait for a busy coordinator. Compiled into the
//! library's tests from `src/hook_workspace/deadline.rs`.

use super::*;
use crate::hook::hosts_support;
use proptest::prelude::*;
use std::cell::Cell;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    Busy,
    Unreachable,
    TimedOut,
    Refused,
    Decided,
}

fn reply(answer: Answer) -> Result<Response, ClientError> {
    let response = |outcome| {
        Ok(Response {
            version: crate::protocol::PROTOCOL_VERSION,
            request_id: "r".into(),
            replayed: false,
            generation: 0,
            lease_valid: None,
            outcome,
        })
    };
    let error = |code: &str| Outcome::Error {
        code: code.into(),
        message: "m".into(),
    };
    match answer {
        Answer::Busy => response(error(ErrorCode::CoordinationUnavailable.as_str())),
        Answer::Decided => response(error(ErrorCode::InvalidPath.as_str())),
        Answer::Unreachable => Err(ClientError::Unavailable("u".into())),
        Answer::TimedOut => Err(ClientError::TimedOut("t".into())),
        Answer::Refused => Err(ClientError::Refused("r".into())),
    }
}

fn answer() -> impl Strategy<Value = Answer> {
    prop_oneof![
        6 => Just(Answer::Busy),
        1 => Just(Answer::Unreachable),
        1 => Just(Answer::TimedOut),
        1 => Just(Answer::Refused),
        2 => Just(Answer::Decided),
    ]
}

/// The longest pause between two tries.
const LONGEST_PAUSE: Duration = Duration::from_millis(50);

proptest! {
    #![proptest_config(hosts_support::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/hosts_retry.txt"
        ),
        256,
    ))]

    /// A pre-tool call the coordinator is too busy to answer is asked again
    /// while its budget lasts: it gives up only with no time left for
    /// another try, never asks past the budget, and never asks again once
    /// it has a decision. No other call is repeated.
    #[test]
    fn a_busy_coordinator_is_asked_again_until_it_answers_or_time_is_up(
        script in prop::collection::vec((answer(), 0_u64..80), 1..12),
        budget_ms in 1_u64..600,
        pre_tool in any::<bool>(),
        admission in any::<bool>(),
    ) {
        let start = Instant::now();
        let by = start + Duration::from_millis(budget_ms);
        let clock = Cell::new(start);
        let mut given = Vec::new();
        let mut late = false;
        let result = HookDeadline::new(by, pre_tool).call_with(
            admission,
            |deadline| {
                late |= deadline != by || clock.get() >= by;
                let (answer, took) = script[given.len() % script.len()];
                clock.set(clock.get() + Duration::from_millis(took));
                given.push(answer);
                reply(answer)
            },
            || clock.get(),
            |next| clock.set(next),
        );
        prop_assert!(!late, "asked outside the budget");
        let (last, earlier) = given.split_last().unwrap();
        prop_assert_eq!(result, reply(*last));
        prop_assert!(pre_tool || earlier.is_empty());
        let unreachable = earlier.iter().filter(|a| **a == Answer::Unreachable).count();
        prop_assert!(unreachable <= usize::from(admission));
        prop_assert!(
            earlier.iter().all(|a| matches!(a, Answer::Busy | Answer::Unreachable)),
            "asked again after an answer: {given:?}"
        );
        if pre_tool && *last == Answer::Busy {
            prop_assert!(
                clock.get() + LONGEST_PAUSE >= by,
                "gave up with {:?} left: {given:?}",
                by.saturating_duration_since(clock.get())
            );
        }
    }
}
