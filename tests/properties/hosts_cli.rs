//! Properties of the command line that fixed bugs violated: #288 and #941.
//! Compiled into the `langspan` binary's tests from `src/cli/flags.rs`.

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

/// Options the hook cannot run with: unknown, or with a value or partner it
/// does not take.
fn unusable() -> impl Strategy<Value = Vec<String>> {
    prop_oneof![
        "[a-z]{3,8}".prop_map(|name| vec![format!("--no-such-{name}"), "x".into()]),
        "[a-z]{1,6}".prop_map(|text| vec!["--ttl-ms".into(), text]),
        "[a-z]{1,6}".prop_map(|text| vec!["--budget-ms".into(), text]),
        "[a-z]{1,6}".prop_map(|text| vec!["--event".into(), text]),
        "[a-z]{1,6}".prop_map(|text| vec!["--workspace".into(), text]),
        "[a-f]{1,6}".prop_map(|text| vec!["--caller".into(), text]),
    ]
}

proptest! {
    #![proptest_config(config())]

    /// Issue #288: the between-steps watcher runs in the background, where
    /// a failing exit wakes or refuses the model, so no option it cannot
    /// run with fails it. The same options fail a hook in the foreground.
    #[test]
    fn no_option_makes_the_background_watcher_fail(
        bad in unusable(),
        mode_first in any::<bool>(),
    ) {
        let hook = ["hook", "claude-code"].map(str::to_owned);
        let mode = ["--mode", "between-steps"].map(str::to_owned);
        let exit = |words: Vec<String>| format!("{:?}", crate::hook::hook(words));
        let watcher = if mode_first {
            [&hook[..], &mode[..], &bad[..]].concat()
        } else {
            [&hook[..], &bad[..], &mode[..]].concat()
        };
        prop_assert_eq!(exit(watcher), format!("{:?}", ExitCode::SUCCESS));
        let foreground = [&hook[..], &bad[..]].concat();
        prop_assert_eq!(exit(foreground), format!("{:?}", ExitCode::FAILURE));
    }

    /// Issue #941: a state directory from `LANGSPAN_STATE_DIR` alone is the
    /// one `--state-dir` would give, whatever else the environment names.
    #[test]
    fn the_state_directory_variable_acts_as_the_flag(
        dir in "/[a-zA-Z0-9 ._-]{1,12}(/[a-z]{1,6}){0,2}",
        home in prop::option::of("/[a-z]{1,6}"),
        xdg in prop::option::of("/[a-z]{1,6}"),
        windows in any::<bool>(),
    ) {
        let env = |named: Option<&str>| {
            let (named, home, xdg) = (named.map(OsString::from), home.clone(), xdg.clone());
            move |name: &str| match name {
                "LANGSPAN_STATE_DIR" => named.clone(),
                "HOME" | "USERPROFILE" => home.clone().map(OsString::from),
                "XDG_STATE_HOME" | "LOCALAPPDATA" => xdg.clone().map(OsString::from),
                _ => None,
            }
        };
        let by_flag = state_dir_from(Some(dir.clone()), env(None), windows).unwrap();
        let by_variable = state_dir_from(None, env(Some(&dir)), windows)
            .map_err(|error| TestCaseError::fail(error.to_string()))?;
        prop_assert_eq!(&by_variable, &by_flag);
        prop_assert_eq!(by_flag, PathBuf::from(dir));
    }
}
