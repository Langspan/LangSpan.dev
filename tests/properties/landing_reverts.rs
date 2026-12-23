use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_reverts.txt"),
        64,
    ))]

    #[test]
    fn removals_name_only_peers_whose_substantial_lines_disappear(
        rows in prop::collection::vec((generators::session(), 1usize..14, any::<bool>()), 1..16),
    ) {
        let mut peers = PeerLines::default();
        let mut expected = BTreeSet::new();
        let mut patch = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,{} +0,0 @@\n",
            rows.len()
        );
        for (i, (session, len, same_path)) in rows.into_iter().enumerate() {
            let line = format!("{}{}\n", char::from(b'a' + i as u8), "x".repeat(len - 1));
            peers.add(
                if same_path { "f" } else { "other" },
                &crate::regions::line_keys::line_key(line.as_bytes()),
                session,
            );
            patch.push_str(&format!("-{line}"));
            if same_path && len >= 4 {
                expected.insert(session.to_owned());
            }
        }
        let files = super::super::commit_diff::parse_diff(patch.as_bytes()).unwrap();
        let found = reverted("f", &files[0].hunks, &peers);
        prop_assert_eq!(
            found.into_iter().map(|r| r.session_id).collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
    }
}
