use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_steps.txt"),
        16,
    ))]

    #[test]
    fn github_timeouts_report_the_available_budget(
        ms in 1u64..16,
    ) {
        let due = Instant::now() + std::time::Duration::from_millis(ms);
        let error =
            run(Path::new("/bin/sh"), &["-c", "sleep 3"], due, true).unwrap_err();
        let message = error.to_string();
        let reported = message
            .strip_prefix("gh did not answer within ")
            .and_then(|s| s.strip_suffix(" ms"))
            .and_then(|s| s.parse::<u64>().ok());
        prop_assert!(reported.is_some_and(|value| value <= ms), "{}", message);
    }
}
