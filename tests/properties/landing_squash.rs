use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

use crate::fs::landing_repo::Repo;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_squash.txt"),
        8,
    ))]

    #[test]
    fn sync_uses_the_promoted_ancestor(
        depth in 1usize..5,
        branch in "work[a-z]{1,6}",
    ) {
        let repo = Repo::new();
        let base = repo.commit(None, "base");
        let head = repo.commit(Some(&base), "promoted");
        let main = repo.commit(Some(&base), "squash");
        let mut tip = head.clone();
        for i in 0..depth {
            tip = repo.commit(Some(&tip), &i.to_string());
        }
        let merged: Merged = serde_json::from_value(serde_json::json!({
            "headRefName": branch, "headRefOid": head,
            "isCrossRepository": false, "mergeCommit": {"oid": main}
        }))
        .unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        prop_assert_eq!(
            promoted_commit_tip_lacks_back(&repo.0, &tip, &main, &branch, &[merged], deadline),
            Some(head)
        );
    }
}
