use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_submission.txt"),
        32,
    ))]

    #[test]
    fn retries_never_reuse_a_receipt_directory(
        ticket in "[a-z0-9]{8,20}",
        count in 2u64..32,
    ) {
        let paths: std::collections::BTreeSet<_> = (0..count)
            .map(|n| directory(Path::new("state"), "workspace", &attempt_key(&ticket, n)))
            .collect();
        prop_assert_eq!(paths.len(), count as usize);
        prop_assert!(paths.contains(&directory(Path::new("state"), "workspace", &ticket)));
    }
}
