use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_moved.txt"),
        64,
    ))]

    #[test]
    fn equivalent_paths_are_silent(
        changes in prop::collection::vec(any::<bool>(), 1..24),
    ) {
        let paths: Vec<_> = (0..changes.len()).map(|i| format!("file{i}")).collect();
        let differing: Vec<_> = paths
            .iter()
            .zip(&changes)
            .filter(|(_, changed)| **changed)
            .map(|(path, _)| path.as_str())
            .collect();
        let diff: String = differing
            .iter()
            .map(|path| format!("M\0{path}\0"))
            .collect();
        let mut pending: Vec<_> = paths
            .iter()
            .map(|p| (p.as_str(), vec![Item::FileChanged("digest".into())]))
            .collect();
        retain_differences(&mut pending, &|_| Some(diff.clone()), "branch", "tip");
        prop_assert_eq!(
            pending.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
            differing
        );
    }
}
