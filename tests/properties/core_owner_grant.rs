//! An owner-grant refusal names a repair that works (issue #1309). Compiled
//! into the library's tests from `src/daemon/connection.rs`, as the refusal
//! is private to the coordinator.

use super::*;
use crate::fs::core_scratch;
use proptest::prelude::*;
use std::os::unix::fs::PermissionsExt;

proptest! {
    #![proptest_config(core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_owner_grant.txt"
        ),
        64,
    ))]

    /// Whatever state `config.json` is in, doing what the refusal's command
    /// says once gets the owner-only command through.
    #[test]
    fn following_the_owner_grant_refusal_once_lets_the_command_through(
        opened_to_others in prop::option::of(1..=0o177_u32),
    ) {
        let scratch = core_scratch::Scratch::new();
        let directory = scratch.path();
        let config = directory.join("config.json");
        if let Some(extra) = opened_to_others {
            std::fs::write(&config, r#"{"owner_grants": true}"#).unwrap();
            let mode = std::fs::Permissions::from_mode(0o600 | extra);
            std::fs::set_permissions(&config, mode).unwrap();
        }
        let command = Command::WorkspaceRemove { workspace_id: "w".into(), apply: true };
        let refusal = || owner_grant_refusal(directory, "grant", &command);
        let said = refusal().expect("not granted yet");
        let run = |prefix: &str, suffix: &str| {
            said.lines()
                .find_map(|line| line.strip_prefix(prefix)?.strip_suffix(suffix))
                .map(str::to_owned)
        };
        if let Some(extra) = opened_to_others {
            prop_assert!(said.contains(&format!("{:04o}", 0o600 | extra)), "{}", said);
            let mode = run("chmod ", " config.json");
            let mode = mode.and_then(|mode| u32::from_str_radix(&mode, 8).ok());
            prop_assert!(mode.is_some(), "no chmod command in {}", said);
            let mode = std::fs::Permissions::from_mode(mode.unwrap());
            std::fs::set_permissions(&config, mode).unwrap();
        } else {
            let text = run("(umask 077; set -C; echo '", "' > config.json)");
            prop_assert!(text.is_some(), "no command creating the file in {}", said);
            std::fs::write(&config, text.unwrap()).unwrap();
            let mode = std::fs::Permissions::from_mode(0o666 & !0o077);
            std::fs::set_permissions(&config, mode).unwrap();
        }
        prop_assert_eq!(refusal(), None);
    }
}
