use crate::generators as g;
use langspan::text::redact::redact_command;
use langspan_core::{
    Command, MAX_CHECKOUT_COMMAND_BYTES, MAX_INTENT_SUMMARY_BYTES, MAX_PROMPT_SUMMARY_BYTES,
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
                "op": "observe_checkout_run", "session_id": "s-a", "to_branch": null,
                "to_head": null, "ran_ms": 1,
            }),
            "command",
            MAX_CHECKOUT_COMMAND_BYTES,
        ),
    ])
}

fn near_the_limit(secret: &str, limit: usize, slack: usize) -> String {
    let room = limit.saturating_sub(secret.len() + slack + 1);
    let mut text = "run x ".repeat(room / 6 + 1);
    text.truncate(room);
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
}
