use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

use crate::fs::landing_repo::Repo;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_review.txt"),
        8,
    ))]

    #[test]
    fn review_includes_every_producer_commit_in_order(
        count in 2usize..5,
        producer in generators::session(),
    ) {
        let repo = Repo::new();
        repo.run(&["remote", "add", "origin", "."]);
        let mut tip = repo.commit(None, "base");
        repo.run(&["update-ref", "refs/heads/trunk", &tip]);
        let mut expected = Vec::new();
        for i in 0..count {
            tip = repo.commit(Some(&tip), &i.to_string());
            repo.run(&[
                "update-ref",
                "-m",
                &format!("langspan commit --mine {producer}"),
                "refs/heads/review",
                &tip,
            ]);
            expected.push(tip.clone());
        }
        let config =
            crate::checks::landing::gate::parse(br#"{"version":1,"onto":"trunk","gate":["check"]}"#)
                .unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        prop_assert_eq!(
            commits(&repo.0, &config, producer, &tip, deadline).unwrap(),
            expected
        );
    }
}
