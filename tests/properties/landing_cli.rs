use super::*;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_cli.txt")))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn repeated_messages_preserve_paragraph_order(
        parts in prop::collection::vec((any::<bool>(), "[a-zA-Z ]{1,20}"), 2..9),
    ) {
        let mut args = vec!["commit".to_owned(), "--mine".to_owned()];
        for (short, text) in &parts {
            args.extend([
                if *short { "-m" } else { "--message" }.to_owned(),
                text.clone(),
            ]);
        }
        let parsed = parse_options(args).unwrap();
        let expected = parts
            .into_iter()
            .map(|(_, s)| s)
            .collect::<Vec<_>>()
            .join("\n\n");
        prop_assert_eq!(&parsed.options["--message"], &expected);
    }
}
