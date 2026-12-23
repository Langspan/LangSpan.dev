//! Properties of the state directory a user-level entry names (issue #1348).
//! Compiled into the library's tests from `src/install.rs`.
//!
//! - An entry leaves the directory out exactly when it is the default under
//!   HOME with no XDG_STATE_HOME, so a host started with LANGSPAN_STATE_DIR
//!   reaches that coordinator; and what it leaves out is what a host started
//!   without the variable resolves to. Every other directory stays named.

use super::{
    Presence, UserRegistration, Vendor, default_state_dir_from, follows_state_dir_variable,
    names_state_dir_in,
};
use crate::process::terminal_scratch as scratch;
use proptest::prelude::*;
use std::{ffi::OsString, path::PathBuf};

fn config() -> ProptestConfig {
    scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal_state_dir.txt"
        ),
        256,
    )
}

const HOMES: [&str; 2] = ["/nonexistent-a", "/nonexistent-b"];

fn vendor() -> impl Strategy<Value = Vendor> {
    prop::sample::select(vec![Vendor::ClaudeCode, Vendor::Codex, Vendor::Cursor])
}

/// The directory given to setup, spelled as an owner may.
fn chosen() -> impl Strategy<Value = PathBuf> {
    (
        prop::sample::select(vec![
            "/nonexistent-a/.local/state/langspan",
            "/nonexistent-b/.local/state/langspan",
            "/nonexistent-xdg/langspan",
            "/nonexistent-private/state",
        ]),
        prop::sample::select(vec!["", "/", "/."]),
    )
        .prop_map(|(dir, tail)| PathBuf::from(format!("{dir}{tail}")))
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn an_entry_follows_the_variable_exactly_when_it_was_set_up_for_the_default(
        vendor in vendor(),
        home in prop::sample::select(HOMES.to_vec()),
        xdg in prop::sample::select(vec![None, Some(""), Some("/nonexistent-xdg")]),
        chosen in chosen(),
    ) {
        let env = |name: &str| match name {
            "HOME" => Some(OsString::from(home)),
            "XDG_STATE_HOME" => xdg.map(OsString::from),
            _ => None,
        };
        let home_default = PathBuf::from(home).join(".local/state/langspan");
        let set_up_for_the_default =
            xdg.unwrap_or("").is_empty() && chosen.components().eq(home_default.components());

        let named = !follows_state_dir_variable(vendor) || names_state_dir_in(env, &chosen);
        prop_assert_eq!(named, !set_up_for_the_default);
        if !named {
            let resolved = default_state_dir_from(env, false).unwrap();
            let same = chosen.components().eq(resolved.components());
            prop_assert!(same, "resolves to {:?}", resolved);
        }
        let entry = UserRegistration {
            executable: "/opt/bin/langspan".into(),
            state_dir: chosen.clone(),
            share_prompt: true,
            presence: Presence::default(),
            outline_reads: false,
            usage: false,
        };
        let command = entry.body(vendor, Some("PreToolUse"), named);
        prop_assert_eq!(command.contains("--state-dir"), named, "{}", command);
        prop_assert_eq!(command.contains(&*chosen.to_string_lossy()), named, "{}", command);
    }
}
