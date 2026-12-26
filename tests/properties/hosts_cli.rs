use super::state_dir_from;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

fn config() -> ProptestConfig {
    let regressions = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/proptest-regressions/properties/hosts_cli.txt"
    );
    ProptestConfig {
        cases: 128,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(regressions))),
        ..ProptestConfig::default()
    }
}

fn unusable() -> impl Strategy<Value = Vec<String>> {
    prop_oneof![
        "[a-z]{1,6}".prop_map(|text| vec!["--ttl-ms".into(), text]),
        "[a-z]{1,6}".prop_map(|text| vec!["--budget-ms".into(), text]),
        "[a-z]{1,6}".prop_map(|text| vec!["--event".into(), text]),
        "[a-f]{1,6}".prop_map(|text| vec!["--caller".into(), text]),
    ]
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn an_unusable_option_fails_the_hook(bad in unusable()) {
        let hook = ["hook", "claude-code"].map(str::to_owned);
        let exit = format!("{:?}", crate::cli::hook::hook([&hook[..], &bad[..]].concat()));
        prop_assert_eq!(exit, format!("{:?}", ExitCode::FAILURE));
    }

    #[test]
    fn the_state_directory_variable_acts_as_the_flag(
        dir in "/[a-zA-Z0-9 ._-]{1,12}(/[a-z]{1,6}){0,2}",
        home in prop::option::of("/[a-z]{1,6}"),
        xdg in prop::option::of("/[a-z]{1,6}"),
    ) {
        let env = |named: Option<&str>| {
            let (named, home, xdg) = (named.map(OsString::from), home.clone(), xdg.clone());
            move |name: &str| match name {
                "LANGSPAN_STATE_DIR" => named.clone(),
                "HOME" => home.clone().map(OsString::from),
                "XDG_STATE_HOME" => xdg.clone().map(OsString::from),
                _ => None,
            }
        };
        let by_flag = state_dir_from(Some(dir.clone()), env(None)).unwrap();
        let by_variable = state_dir_from(None, env(Some(&dir)))
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        prop_assert_eq!(&by_variable, &by_flag);
        prop_assert_eq!(by_flag, PathBuf::from(dir));
    }
}
