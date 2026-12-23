use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_reconcile.txt"),
        64,
    ))]

    #[test]
    fn only_complete_green_required_checks_can_release_a_hold(
        outcomes in prop::collection::vec(0u8..4, 1..9),
    ) {
        let required = (0..outcomes.len()).map(|i| format!("job{i}")).collect();
        let checks: Vec<_> = outcomes.iter().enumerate()
            .filter(|(_, result)| **result != 0)
            .map(|(i, result)| {
                serde_json::from_value(serde_json::json!({
                    "name": format!("job{i}"),
                    "status": if *result == 1 { "PENDING" } else { "COMPLETED" },
                    "conclusion": if *result == 2 { "FAILURE" } else { "SUCCESS" },
                })).unwrap()
            })
            .collect();
        prop_assert_eq!(
            passed("owner/repo", &required, &checks),
            outcomes.iter().all(|outcome| *outcome == 3)
        );
        let green: Vec<_> = (0..outcomes.len())
            .map(|i| {
                serde_json::from_value(
                    serde_json::json!({"context":format!("job{i}"),"state":"SUCCESS"}),
                )
                .unwrap()
            })
            .collect();
        prop_assert!(passed("owner/repo", &required, &green));
    }
}
