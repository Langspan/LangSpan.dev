use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing.txt"),
        16,
    ))]

    #[test]
    fn changed_files_have_a_cause_and_recovery(
        paths in prop::collection::btree_set("[a-z]{1,12}", 1..6),
        omitted in 0..20usize,
    ) {
        let files = paths
            .iter()
            .map(|path| integrate::Changed {
                path: path.clone(),
                change: "added",
                untracked: true,
            })
            .collect();
        let cause = InconclusiveCause::ChangedDuringRun;
        let reason = Inconclusive::new(cause, "build", Ok((files, paths.len() + omitted)));
        prop_assert_eq!(reason.cause, cause);
        prop_assert_eq!(reason.changed_total, paths.len() + omitted);
        prop_assert!(reason.next.contains("request_id"));
        for path in paths {
            prop_assert!(reason.message.contains(&path));
            prop_assert!(reason.next.contains(&path));
        }
    }

    #[test]
    fn future_keys_preserve_the_gate_but_cannot_bypass_requires(
        key in "future_[a-z]{1,16}",
        value in any::<u32>(),
        command in "[a-z]{1,10}",
    ) {
        use crate::git::landing_policy::File;
        let mut config =
            serde_json::json!({"version":1,"onto":"trunk","gate":[command], (&key):[value]});
        let parsed = File::parse(&serde_json::to_vec(&config).unwrap()).unwrap();
        prop_assert_eq!(&parsed.gate, &vec![command]);
        prop_assert!(parsed.ignored_warning().unwrap().contains(&key));
        config["requires"] = serde_json::json!("999999.0.0");
        prop_assert!(File::parse(&serde_json::to_vec(&config).unwrap()).is_err());
    }

    #[test]
    fn receipts_keep_each_runs_output(
        tree in "[0-9a-f]{40}",
        outputs in prop::collection::vec("[a-z]{1,16}", 2..7),
    ) {
        let dir = std::env::temp_dir().join(fresh_id("gate", "property", &[]));
        crate::fs::local::private_directory(&dir).unwrap();
        let latest = gate_log::latest(&dir, "workspace");
        let mut receipts = Vec::new();
        for (index, output) in outputs.iter().enumerate() {
            let (id, path) = gate_log::start(&latest, &tree).unwrap();
            let bytes = format!("{index}-{output}");
            std::fs::write(path, &bytes).unwrap();
            receipts.push((id, bytes));
        }
        let current = std::fs::read_to_string(&latest).unwrap();
        let archived: Vec<_> = receipts
            .iter()
            .map(|(id, _)| std::fs::read_to_string(gate_log::path(&latest, id).unwrap()).unwrap())
            .collect();
        std::fs::remove_dir_all(dir).unwrap();
        prop_assert_eq!(&current, &receipts.last().unwrap().1);
        prop_assert_eq!(
            archived,
            receipts.into_iter().map(|(_, s)| s).collect::<Vec<_>>()
        );
    }
}
