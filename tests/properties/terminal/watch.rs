//! Properties of the between-steps watcher's turn marks (issue #1311).
//! Compiled into the library's tests from
//! `src/hook/between_steps/watch_turn.rs`.
//!
//! - A watcher ends at its first poll after its turn's stop or after another
//!   prompt, and keeps running while neither happened, whether or not the
//!   host gives prompts an ID.
//! - One session never has two watchers, and a successor takes over once its
//!   predecessor has ended.

use super::{WatchTurn, record};
use crate::process::terminal_scratch::{self as scratch, Scratch};
use proptest::prelude::*;
use std::time::Instant;

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_watch.txt"
        ),
        32,
    )
}

const HOST: &str = "host-session";

/// What the host does between two polls of the watcher.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// The turn ends: Stop, StopFailure or SessionEnd.
    Stop,
    /// A new prompt, with or without a stop before it (an interrupt), whose
    /// hook and watcher both start.
    Prompt,
    /// The prompt hook of the running turn records its mark late.
    LatePrompt,
    /// Nothing but a poll.
    Quiet,
    /// The host starts a second watcher for the running turn.
    Duplicate,
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec(
        prop_oneof![
            2 => Just(Step::Stop),
            3 => Just(Step::Prompt),
            1 => Just(Step::LatePrompt),
            1 => Just(Step::Quiet),
            1 => Just(Step::Duplicate),
        ],
        1..10,
    )
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_watcher_lives_exactly_as_long_as_its_turn(
        steps in steps(),
        host_gives_ids in any::<bool>(),
    ) {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        let id = |turn: usize| host_gives_ids.then(|| format!("prompt-{turn}"));
        let mark = |opened: bool, id: &Option<String>| {
            record(&state, HOST, opened, id.as_deref()).unwrap();
        };
        let watch = |id: &Option<String>| {
            WatchTurn::acquire(&state, HOST, id.as_deref(), Instant::now()).unwrap()
        };
        let mut turn = 0;
        mark(true, &id(turn));
        let mut watcher = watch(&id(turn));
        prop_assert!(watcher.is_some(), "the first turn has a watcher");
        for step in steps {
            let running = id(turn);
            match step {
                Step::Stop => {
                    mark(false, &running);
                    if let Some(mut old) = watcher.take() {
                        prop_assert!(!old.open(running.as_deref()).unwrap(), "outlived its stop");
                    }
                    if host_gives_ids {
                        prop_assert!(watch(&running).is_none(), "started after its turn's stop");
                    }
                }
                Step::Prompt => {
                    turn += 1;
                    mark(true, &id(turn));
                    if let Some(mut old) = watcher.take() {
                        prop_assert!(watch(&id(turn)).is_none(), "two watchers of one session");
                        prop_assert!(
                            !old.open(running.as_deref()).unwrap(),
                            "outlived the next prompt"
                        );
                    }
                    watcher = watch(&id(turn));
                    prop_assert!(watcher.is_some(), "the successor did not take over");
                }
                Step::LatePrompt if watcher.is_some() => mark(true, &running),
                Step::Duplicate if host_gives_ids && watcher.is_some() => {
                    prop_assert!(watch(&running).is_none(), "two watchers of one turn");
                }
                Step::LatePrompt | Step::Duplicate | Step::Quiet => {}
            }
            if let Some(live) = &mut watcher {
                prop_assert!(live.open(id(turn).as_deref()).unwrap(), "ended during its turn");
            }
        }
    }
}
