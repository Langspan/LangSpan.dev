//! Properties of installing and removing user-level host hooks (issue #131).
//!
//! Installing LangSpan's hooks into a host's settings file and then removing
//! them gives back the original JSON value. When the file did not exist before
//! install, removing LangSpan's hooks leaves a file `json_left_empty` marks
//! for deletion, so uninstall leaves no empty `{}` or bare Cursor `version`
//! file behind.

use crate::generators as g;
use langspan::install::{
    Presence, UserRegistration, Vendor, json_bytes, json_left_empty, plan_user_for,
};
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use std::path::PathBuf;

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/install.txt"
        ),
        128,
    )
}

fn json_vendor() -> impl Strategy<Value = Vendor> {
    prop::sample::select(vec![
        Vendor::ClaudeCode,
        Vendor::Codex,
        Vendor::Cursor,
        Vendor::Antigravity,
    ])
}

#[derive(Debug, Clone)]
struct RegSpec {
    executable: &'static str,
    state_dir: &'static str,
    share_prompt: bool,
    presence_shown: bool,
    presence_minutes: Option<u64>,
    outline_reads: bool,
    usage: bool,
}

impl RegSpec {
    fn to_registration(&self) -> UserRegistration {
        UserRegistration {
            executable: PathBuf::from(self.executable),
            state_dir: PathBuf::from(self.state_dir),
            share_prompt: self.share_prompt,
            presence: Presence {
                shown: self.presence_shown,
                minutes: self.presence_minutes,
            },
            outline_reads: self.outline_reads,
            usage: self.usage,
        }
    }
}

fn registration() -> impl Strategy<Value = RegSpec> {
    let minutes = prop_oneof![
        Just(None),
        (1_u64..=30)
            .prop_filter("default minutes is represented as None", |&m| {
                m != langspan::install::PRESENCE_MINUTES
            })
            .prop_map(Some),
    ];
    (
        prop::sample::select(vec![
            "/usr/local/bin/langspan",
            "/opt/my tools/langspan",
            "/var/lib/langspan/bin/langspan",
        ]),
        prop::sample::select(vec!["/tmp/state", "/tmp/my state/dir"]),
        any::<bool>(),
        any::<bool>(),
        minutes,
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(
                executable,
                state_dir,
                share_prompt,
                presence_shown,
                presence_minutes,
                outline_reads,
                usage,
            )| RegSpec {
                executable,
                state_dir,
                share_prompt,
                presence_shown,
                presence_minutes,
                outline_reads,
                usage,
            },
        )
}

/// A user-owned settings object for `vendor`, with optional unrelated keys and
/// optional user-owned hook entries under the vendor's hook table.
fn existing_settings(vendor: Vendor) -> impl Strategy<Value = Value> {
    let extra_keys = prop::collection::vec(
        (
            prop::sample::select(vec!["theme", "model", "timeout", "permissions", "custom"]),
            prop::sample::select(vec![
                json!(true),
                json!(42),
                json!("keep"),
                json!(["a", "b"]),
            ]),
        ),
        0..=4,
    );
    let user_hook_count = 0_usize..=2;
    let cursor_has_version = any::<bool>();
    (extra_keys, user_hook_count, cursor_has_version).prop_map(
        move |(extra_keys, user_hook_count, cursor_has_version)| {
            let mut root = Map::new();
            for (key, value) in extra_keys {
                root.insert(key.to_owned(), value);
            }
            if vendor == Vendor::Cursor && cursor_has_version {
                root.insert("version".into(), json!(1));
            }
            if user_hook_count > 0 {
                let table_key = if vendor == Vendor::Antigravity {
                    langspan::install::ANTIGRAVITY_HOOK_NAME
                } else {
                    "hooks"
                };
                let events = vendor.hook_events();
                let mut table = Map::new();
                for event in events.into_iter().take(user_hook_count) {
                    let entry = match vendor {
                        Vendor::Cursor => json!([{"command": "echo user-hook", "matcher": ".*"}]),
                        Vendor::Antigravity
                            if !langspan::install::ANTIGRAVITY_EVENTS.contains(&event) =>
                        {
                            json!([{"type": "command", "command": "echo user-hook"}])
                        }
                        _ => json!([{
                            "matcher": ".*",
                            "hooks": [{"type": "command", "command": "echo user-hook"}]
                        }]),
                    };
                    table.insert(event.to_owned(), entry);
                }
                root.insert(table_key.to_owned(), Value::Object(table));
            }
            Value::Object(root)
        },
    )
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn installing_into_an_absent_file_then_removing_leaves_it_empty(
        vendor in json_vendor(),
        spec in registration(),
    ) {
        let reg = spec.to_registration();
        let installed = plan_user_for(vendor, None, Some(&reg))
            .map_err(TestCaseError::fail)?;
        let installed_bytes = json_bytes(&installed)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert!(!json_left_empty(vendor, &installed_bytes));

        let again = plan_user_for(vendor, Some(installed.clone()), Some(&reg))
            .map_err(TestCaseError::fail)?;
        prop_assert_eq!(&installed, &again, "install is idempotent");

        let removed = plan_user_for(vendor, Some(installed), None)
            .map_err(TestCaseError::fail)?;
        let removed_bytes = json_bytes(&removed)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert!(
            json_left_empty(vendor, &removed_bytes),
            "{vendor:?} left non-empty after uninstall: {removed}"
        );
    }

    #[test]
    fn installing_then_removing_preserves_existing_settings(
        (vendor, existing) in json_vendor().prop_flat_map(|v| (Just(v), existing_settings(v))),
        spec in registration(),
    ) {
        let reg = spec.to_registration();
        let existing_bytes = json_bytes(&existing)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let was_empty = json_left_empty(vendor, &existing_bytes);

        let installed = plan_user_for(vendor, Some(existing.clone()), Some(&reg))
            .map_err(TestCaseError::fail)?;
        let removed = plan_user_for(vendor, Some(installed), None)
            .map_err(TestCaseError::fail)?;
        let removed_bytes = json_bytes(&removed)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;

        // Cursor adds `"version": 1` when absent on install and keeps it on
        // removal (where `json_left_empty` marks a bare `{"version": 1}` for
        // deletion). Every other setting round-trips verbatim.
        if vendor == Vendor::Cursor && existing.get("version").is_none() {
            let mut expected = existing.clone();
            expected
                .as_object_mut()
                .unwrap()
                .insert("version".into(), json!(1));
            prop_assert_eq!(&removed, &expected);
        } else {
            prop_assert_eq!(&removed, &existing);
        }
        prop_assert_eq!(json_left_empty(vendor, &removed_bytes), was_empty);
    }
}
