use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_steps.txt"),
        16,
    ))]

    #[test]
    fn preflight_failure_is_distinct_from_a_started_step(
        tool in "[a-z]{1,14}",
        limit in 1u32..3600,
        timed in any::<bool>(),
    ) {
        let dir = std::env::temp_dir().join(crate::ownership::status_mine::private_name());
        crate::fs::local::private_directory(&dir).unwrap();
        let log = dir.join("gate.log");
        let mut file = crate::fs::local::new_private_file(&log).unwrap();
        writeln!(file, "land-gate: failed: {tool} missing").unwrap();
        let before = steps(&log).unwrap();
        if timed {
            writeln!(file, "land-gate: 2026-12-01T01:02:03Z {tool}").unwrap();
        } else {
            writeln!(file, "land-gate: {tool} (limit {limit}s)").unwrap();
        }
        drop(file);
        let after = steps(&log).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        prop_assert!(matches!(before, Steps::AnnouncedNone));
        prop_assert!(matches!(after, Steps::Started));
    }

    #[test]
    fn each_step_gets_its_own_budget(
        first in 1u64..1000,
        second in 1001u64..3000,
    ) {
        use std::time::Duration;
        let earlier = deadline::step("before proof", Duration::from_millis(first), Ok).unwrap();
        let start = Instant::now();
        let budget = Duration::from_millis(second);
        let later = deadline::step("after proof", budget, Ok).unwrap();
        prop_assert!(later > earlier);
        prop_assert!(later >= start + budget);
        prop_assert!(later <= Instant::now() + budget);
    }

    #[cfg(unix)]
    #[test]
    fn github_timeouts_report_the_available_budget(
        ms in 1u64..16,
    ) {
        let due = Instant::now() + std::time::Duration::from_millis(ms);
        let error =
            crate::git::github::run(Path::new("/bin/sh"), &["-c", "sleep 3"], due, true).unwrap_err();
        let message = error.to_string();
        let reported = message
            .strip_prefix("gh did not answer within ")
            .and_then(|s| s.strip_suffix(" ms"))
            .and_then(|s| s.parse::<u64>().ok());
        prop_assert!(reported.is_some_and(|value| value <= ms), "{}", message);
    }
}
