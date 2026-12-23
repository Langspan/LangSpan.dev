//! Properties of `dispatch::choose` (issue #956). Compiled into the library's
//! tests from `src/dispatch.rs`, as the function is private to it.
//!
//! - An issue in the parked file never starts, whatever the queue, the work
//!   mix, the limits and the agents already working; with room for every
//!   issue, exactly the others start. A pass decides from the parked file it
//!   read, so an edit counts from the next one.

use super::{Entry, Host, Input, Issue, Models, choose, parse_queue};
use crate::process::terminal_scratch as scratch;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_dispatch.txt"
        ),
        256,
    )
}

const ISSUES: std::ops::RangeInclusive<u64> = 1..=12;

/// The parked file as an owner writes it: a comment, and lines with or
/// without the queue's second column.
fn parked_file() -> impl Strategy<Value = (BTreeSet<u64>, String)> {
    prop::collection::btree_map(ISSUES, any::<bool>(), 0..=8).prop_map(|lines| {
        let mut text = String::from("# parked by the owner\n");
        for (issue, column) in &lines {
            text += &format!("{issue}{}\n", if *column { " -" } else { "" });
        }
        (lines.into_keys().collect(), text)
    })
}

#[derive(Debug, Clone)]
struct World {
    labels: BTreeMap<u64, Vec<&'static str>>,
    mix: [u64; 3],
    max: usize,
    per_area: Option<u64>,
    working: Vec<Option<u64>>,
    attempts: BTreeMap<u64, u32>,
}

fn world() -> impl Strategy<Value = World> {
    let labels = prop::sample::subsequence(vec!["bug", "type: enabler", "area: A", "P1"], 0..=4);
    (
        prop::collection::btree_map(ISSUES, labels, 1..=12),
        prop::sample::select(vec![[70, 20, 10], [20, 40, 40], [100, 0, 0], [0, 0, 100]]),
        1_usize..=12,
        prop::option::of(1_u64..=3),
        prop::collection::vec(prop::option::of(ISSUES), 0..=3),
        prop::collection::btree_map(ISSUES, 1_u32..=3, 0..=4),
    )
        .prop_map(|(labels, mix, max, per_area, working, attempts)| World {
            labels,
            mix,
            max,
            per_area,
            working,
            attempts,
        })
}

impl World {
    /// The issues one pass starts with the parked file `text`.
    fn pass(&self, text: &str) -> BTreeSet<u64> {
        let queue: Vec<Entry> = self
            .labels
            .keys()
            .map(|&issue| Entry {
                issue,
                needs: Vec::new(),
            })
            .collect();
        let open = self
            .labels
            .iter()
            .map(|(&n, labels)| {
                let labels = labels.iter().map(|l| (*l).to_owned()).collect();
                (n, Issue::new(labels, "", ""))
            })
            .collect();
        let parked = parse_queue(text)
            .unwrap()
            .into_iter()
            .map(|entry| entry.issue)
            .collect();
        let models = Models {
            host: Host::ClaudeCode,
            model: "sonnet".into(),
            strong: "opus".into(),
        };
        choose(&Input {
            queue: &queue,
            open: &open,
            landed: &BTreeSet::new(),
            parked: &parked,
            working: &self.working,
            attempts: &self.attempts,
            max: self.max,
            mix: self.mix,
            per_area: self.per_area,
            models: &models,
        })
        .into_iter()
        .filter_map(|(issue, verdict)| verdict.ok().map(|_| issue))
        .collect()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_parked_issue_never_starts_from_the_pass_that_reads_it_on(
        world in world(),
        first in parked_file(),
        edited in parked_file(),
    ) {
        for (parked, text) in [&first, &edited] {
            let started = world.pass(text);
            prop_assert!(started.is_disjoint(parked), "started {started:?}, parked {parked:?}");
        }
        let roomy = World {
            max: ISSUES.count(),
            per_area: None,
            working: Vec::new(),
            ..world
        };
        for (parked, text) in [&first, &edited] {
            let unparked: BTreeSet<u64> =
                roomy.labels.keys().copied().filter(|n| !parked.contains(n)).collect();
            prop_assert_eq!(roomy.pass(text), unparked);
        }
    }
}
