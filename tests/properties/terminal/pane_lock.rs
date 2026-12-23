//! Properties of a swarm's pane lock (issue #1403). Compiled into the
//! library's tests from `src/swarm/stop.rs`.
//!
//! - A stop succeeds when the pane operation it races with ends within the
//!   stop's wait, however long that operation takes.
//! - A caller whose wait runs out is refused with the holder's role and
//!   process, whoever holds the lock.

use super::lock_panes;
use crate::process::terminal_scratch::{self as scratch, Scratch};
use proptest::prelude::*;
use std::time::Duration;

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_pane_lock.txt"
        ),
        16,
    )
}

/// Far past every hold below, so that only a stop that doesn't wait fails.
const LONG_WAIT: Duration = Duration::from_secs(30);

fn role() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["start", "control pane", "stop"])
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_stop_outwaits_the_pane_operation_it_races_with(
        holder in role(),
        held_steps in 5_u32..40,
    ) {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        crate::fs::local::private_directory(&state).unwrap();
        let held = lock_panes(&state, "s", holder, Duration::ZERO).unwrap();
        let taken = std::thread::scope(|scope| {
            scope.spawn(move || {
                for _ in 0..held_steps {
                    // INVARIANT: how long the pane operation takes is the generated input
                    std::thread::sleep(Duration::from_millis(1));
                }
                drop(held);
            });
            lock_panes(&state, "s", "stop", LONG_WAIT).map(drop)
        });
        prop_assert!(taken.is_ok(), "{}", taken.unwrap_err());
    }

    #[test]
    fn a_refused_caller_learns_who_holds_the_panes(
        holder in role(),
        caller in role(),
        wait_ms in 0_u64..20,
    ) {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        crate::fs::local::private_directory(&state).unwrap();
        let held = lock_panes(&state, "s", holder, Duration::ZERO).unwrap();
        let refused = lock_panes(&state, "s", caller, Duration::from_millis(wait_ms));
        let text = refused.expect_err("two holders of one swarm's panes").to_string();
        let named = format!("the {holder} process (pid {})", std::process::id());
        prop_assert!(text.contains(&named), "{}", text);
        drop(held);
        prop_assert!(lock_panes(&state, "s", caller, Duration::ZERO).is_ok());
    }
}
