//! A teammate is shown only on a rise this receiver watched (issue #1307).
//! Compiled into the library's tests from `src/git/remote.rs`, as the
//! baselines are private to it.

use super::*;
use crate::fs::core_scratch;
use langspan_core::REMOTE_HORIZON_MS;
use proptest::prelude::*;

const PEERS: [&str; 2] = ["peer-a", "peer-b"];

#[derive(Debug, Clone)]
enum Step {
    /// The receiver restarts, and so has watched nothing yet.
    Restart,
    Read {
        peer: usize,
        rise: u64,
        withdrawn: bool,
        after_ms: u64,
    },
}

fn step() -> impl Strategy<Value = Step> {
    let gap = prop_oneof![
        4 => 0..60_000_u64,
        1 => Just(REMOTE_HORIZON_MS),
        1 => Just(REMOTE_HORIZON_MS + 1),
    ];
    prop_oneof![
        1 => Just(Step::Restart),
        6 => (0..PEERS.len(), 0..3_u64, prop::bool::weighted(0.1), gap).prop_map(
            |(peer, rise, withdrawn, after_ms)| Step::Read { peer, rise, withdrawn, after_ms }
        ),
    ]
}

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_remote.txt"
        ),
        256,
    ))]

    #[test]
    fn a_publication_is_shown_only_on_a_rise_watched_in_this_run(
        steps in prop::collection::vec(step(), 1..24),
    ) {
        let mut baselines = Baselines::default();
        let mut now_ms = 1_000;
        let mut sequences = [1_u64; PEERS.len()];
        let mut reads_this_run: Vec<(usize, u64, u64)> = Vec::new();
        for step in steps {
            let Step::Read { peer, rise, withdrawn, after_ms } = step else {
                baselines = Baselines::default();
                reads_this_run.clear();
                continue;
            };
            now_ms += after_ms;
            sequences[peer] += rise;
            let publication = Publication {
                participant: PEERS[peer].into(),
                name: "Teammate".into(),
                sequence: sequences[peer],
                work: Vec::new(),
                withdrawn,
                messages: Vec::new(),
            };
            let shown = !baselines.advanced([publication].into_iter(), now_ms).is_empty();
            let last = reads_this_run.iter().rfind(|(read, ..)| *read == peer);
            let rose = last.is_some_and(|(_, sequence, at_ms)| {
                *sequence < sequences[peer] && now_ms - at_ms <= REMOTE_HORIZON_MS
            });
            prop_assert_eq!(shown, withdrawn || rose, "after {:?}", reads_this_run);
            reads_this_run.push((peer, sequences[peer], now_ms));
        }
    }
}
