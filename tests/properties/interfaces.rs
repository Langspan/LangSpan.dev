//! Properties of same-named exported methods (issue #118).

use langspan_graph::{Change, FileGraph, Language, diff, extract};
use proptest::prelude::*;
use std::fmt::Write;

const TYPES: [&str; 3] = ["i16", "i32", "i64"];

fn config() -> ProptestConfig {
    crate::generators::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/interfaces.txt"
        ),
        64,
    )
}

fn methods() -> impl Strategy<Value = Vec<usize>> {
    prop::collection::vec(0..TYPES.len(), 1..7)
}

fn source(methods: &[usize]) -> FileGraph {
    let mut rust = String::new();
    for (owner, &kind) in methods.iter().enumerate() {
        let ty = TYPES[kind];
        writeln!(
            rust,
            "pub struct T{owner}; impl T{owner} {{ pub fn text(&self) -> {ty} {{ 0 }} }}"
        )
        .unwrap();
    }
    let graph = extract(Language::Rust, rust.as_bytes()).unwrap();
    assert!(!graph.partial);
    graph
}

fn changes(old: &FileGraph, new: &FileGraph) -> Vec<Change> {
    diff(old, new)
        .into_iter()
        .filter(|item| item.name == "text")
        .map(|item| item.change)
        .collect()
}

fn counts(methods: &[usize]) -> [usize; TYPES.len()] {
    std::array::from_fn(|kind| methods.iter().filter(|&&item| item == kind).count())
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_signature_change_requires_both_a_loss_and_a_gain(old in methods(), new in methods()) {
        let result = changes(&source(&old), &source(&new));
        let pairs = counts(&old).into_iter().zip(counts(&new));
        let lost = pairs.clone().any(|(a, b)| a > b);
        let gained = pairs.clone().any(|(a, b)| a < b);
        prop_assert_eq!(result.len(), usize::from(lost || gained));
        let replaced = matches!(result.as_slice(), [Change::SignatureChanged { .. }]);
        prop_assert_eq!(replaced, lost && gained);
    }
}

// The fixed graph exposes the definitions added or removed and both counts.
proptest! {
    #![proptest_config(config())]

    #[test]
    fn adding_or_removing_methods_reports_each_affected_signature_once(old in methods(), extra in methods()) {
        let larger: Vec<_> = extra.iter().chain(&old).rev().copied().collect();
        let small = source(&old);
        let large = source(&larger);
        let signatures = TYPES.iter().enumerate()
            .filter(|(i, _)| extra.contains(i))
            .map(|(_, ty)| format!("pub fn text(&self) -> {ty}"))
            .collect::<Vec<_>>().join(" | ");
        let before = old.len() as u32;
        let after = larger.len() as u32;
        let added = Change::DefinitionsAdded { signatures: signatures.clone(), before, after };
        let removed = Change::DefinitionsRemoved { signatures, before: after, after: before };
        prop_assert_eq!(changes(&small, &large), [added]);
        prop_assert_eq!(changes(&large, &small), [removed]);
        let reordered = source(&larger.into_iter().rev().collect::<Vec<_>>());
        prop_assert!(changes(&large, &reordered).is_empty());
    }
}
