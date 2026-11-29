//! Properties of the redaction of stored command fields (issues #8 and #95).
//!
//! For every field a client's command carries owner or agent text in, and
//! the daemon bounds: whatever secret the text holds, and however close to
//! the bound it is, the redacted field holds no secret, stays within the
//! bound and is a fixed point, so a retry redacted twice still equals its
//! first request. A check record stored before check commands were redacted
//! is redacted the same way when it is read.

use crate::generators as g;
use langspan::text::redact::{redact_check, redact_command};
use langspan_core::{
    CheckRecord, Command, MAX_CHECK_COMMAND_BYTES, MAX_CHECKOUT_COMMAND_BYTES,
    MAX_INTENT_SUMMARY_BYTES, MAX_PROMPT_SUMMARY_BYTES,
};
use proptest::prelude::*;
use serde_json::{Value, json};

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/redact.txt"
        ),
        256,
    )
}

/// A command with one bounded text field: its JSON without the field, the
/// field's name and its bound.
fn field() -> impl Strategy<Value = (Value, &'static str, usize)> {
    prop::sample::select(vec![
        (
            json!({"op": "session_prompt", "session_id": "s-a"}),
            "summary",
            MAX_PROMPT_SUMMARY_BYTES,
        ),
        (
            json!({"op": "intent_set", "session_id": "s-a", "paths": ["src/a.rs"]}),
            "summary",
            MAX_INTENT_SUMMARY_BYTES,
        ),
        (
            json!({
                "op": "record_check", "workspace_id": "w", "name": "test", "tree_oid": "t",
                "head_oid": null, "inputs": [], "result": {"type": "passed"}, "duration_ms": 1,
            }),
            "command",
            MAX_CHECK_COMMAND_BYTES,
        ),
        (
            json!({
                "op": "observe_checkout_run", "session_id": "s-a", "to_branch": null,
                "to_head": null, "ran_ms": 1,
            }),
            "command",
            MAX_CHECKOUT_COMMAND_BYTES,
        ),
    ])
}

/// Text of at most `limit` bytes that holds `secret` (its value) once, with
/// low-entropy words before it, within `slack` bytes of the limit.
fn near_the_limit(secret: &str, limit: usize, slack: usize) -> String {
    let room = limit.saturating_sub(secret.len() + slack + 1);
    let mut text = "run x ".repeat(room / 6 + 1);
    text.truncate(room);
    // A key starts a word.
    text.push(' ');
    text.push_str(secret);
    text
}

fn redacted(mut command: Command, name: &str) -> Result<(Command, String), TestCaseError> {
    redact_command(&mut command);
    let value = serde_json::to_value(&command).map_err(|e| TestCaseError::fail(e.to_string()))?;
    let text = value[name].as_str().unwrap_or_default().to_owned();
    Ok((command, text))
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_bounded_field_holds_no_secret_and_stays_within_its_bound(
        (base, name, limit) in field(),
        (written, value) in g::secret(),
        slack in 0_usize..24,
    ) {
        let text = near_the_limit(&written, limit, slack);
        prop_assume!(text.len() <= limit);
        let mut json = base;
        json[name] = Value::String(text.clone());
        let command: Command =
            serde_json::from_value(json).map_err(|e| TestCaseError::fail(e.to_string()))?;
        let (once, field) = redacted(command, name)?;
        prop_assert!(field.len() <= limit, "{} bytes over {limit}: {field:?}", field.len());
        prop_assert!(!field.contains(&value), "{value:?} survived in {field:?}");
        let (twice, _) = redacted(once.clone(), name)?;
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn a_stored_check_command_is_redacted_when_read(
        (written, value) in g::secret(),
        slack in 0_usize..24,
    ) {
        let text = near_the_limit(&written, MAX_CHECK_COMMAND_BYTES, slack);
        let mut check: CheckRecord = serde_json::from_value(json!({
            "check_id": "c1", "workspace_id": "w", "name": "test", "command": text,
            "tree_oid": "t", "head_oid": null, "inputs": [], "result": {"type": "passed"},
            "duration_ms": 1, "recorded_ms": 1, "generation": 1,
        }))
        .map_err(|e| TestCaseError::fail(e.to_string()))?;
        redact_check(&mut check);
        prop_assert!(check.command.len() <= MAX_CHECK_COMMAND_BYTES);
        prop_assert!(!check.command.contains(&value), "{value:?} survived");
    }
}
