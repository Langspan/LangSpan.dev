use crate::ids::sha256;
use crate::install;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;

#[derive(Default, Deserialize)]
struct Config {
    #[serde(default)]
    hooks: Hooks,
}

#[derive(Default, Deserialize)]
struct Hooks {
    #[serde(default)]
    state: HashMap<String, HookState>,
}

#[derive(Deserialize)]
struct HookState {
    trusted_hash: Option<String>,
}

fn event_key(event: &str) -> String {
    let mut key = String::new();
    for ch in event.chars() {
        if ch.is_ascii_uppercase() && !key.is_empty() {
            key.push('_');
        }
        key.push(ch.to_ascii_lowercase());
    }
    key
}

fn hook_hash(event: &str, group: &Value, hook: &Value) -> String {
    let timeout = hook.get("timeout").and_then(Value::as_u64);
    let timeout = match event {
        "session_end" | "interrupt" => timeout.unwrap_or(1).clamp(1, 3),
        _ => timeout.unwrap_or(600).max(1),
    };
    let command = if cfg!(windows) {
        hook.get("commandWindows")
            .or_else(|| hook.get("command_windows"))
            .or_else(|| hook.get("command"))
    } else {
        hook.get("command")
    };
    let mut handler = Map::new();
    handler.insert("type".into(), "command".into());
    handler.insert("command".into(), command.cloned().unwrap_or(Value::Null));
    handler.insert("timeout".into(), timeout.into());
    let asynchronous = hook.get("async").and_then(Value::as_bool).unwrap_or(false);
    handler.insert("async".into(), asynchronous.into());
    for field in ["onFailure", "statusMessage"] {
        if let Some(value) = hook.get(field).filter(|v| !v.is_null()) {
            handler.insert(field.into(), value.clone());
        }
    }
    if matches!(
        event,
        "pre_tool_use"
            | "post_tool_use"
            | "session_start"
            | "user_prompt_submit"
            | "subagent_start"
    ) && let Some(limit) = hook.get("additionalContextLimit").and_then(Value::as_u64)
        && limit != 2500
    {
        handler.insert("additionalContextLimit".into(), limit.into());
    }
    let mut identity = Map::new();
    identity.insert("event_name".into(), event.into());
    identity.insert("hooks".into(), json!([handler]));
    if !matches!(
        event,
        "stop" | "user_prompt_submit" | "interrupt" | "pre_model_request" | "post_model_request"
    ) && let Some(matcher) = group.get("matcher").and_then(Value::as_str)
    {
        identity.insert("matcher".into(), matcher.into());
    }
    let mut identity = Value::Object(identity);
    identity.sort_all_objects();
    format!(
        "sha256:{}",
        sha256::hex(&sha256::digest(identity.to_string().as_bytes()))
    )
}

pub(super) fn problem(
    path: &Path,
    config: &Path,
    root: Option<&Path>,
    settings: &Value,
    ours: impl Fn(&Value) -> bool,
) -> Option<String> {
    let mut entries = Vec::new();
    for (event, groups) in settings.get("hooks")?.as_object()? {
        let event_key = event_key(event);
        for (g, group) in groups.as_array().into_iter().flatten().enumerate() {
            let Some(hooks) = group.get("hooks").and_then(Value::as_array) else {
                continue;
            };
            for (h, hook) in hooks.iter().enumerate() {
                if ours(hook) {
                    entries.push((
                        event,
                        format!("{event_key}:{g}:{h}"),
                        hook_hash(&event_key, group, hook),
                    ));
                }
            }
        }
    }
    if entries.is_empty() {
        return None;
    }
    let Ok(path) = path.canonicalize() else {
        return Some("codex: cannot resolve hooks.json to check hook trust.".into());
    };
    let Ok(text) = install::read_text(config) else {
        return Some("codex: cannot read config.toml to check hook trust.".into());
    };
    let Ok(saved) = toml::from_str::<Config>(text.as_deref().unwrap_or_default()) else {
        return Some("codex: cannot parse config.toml to check hook trust.".into());
    };
    let mut problems = Vec::new();
    for (event, suffix, hash) in entries {
        let key = format!("{}:{suffix}", path.display());
        let recorded = saved
            .hooks
            .state
            .get(&key)
            .and_then(|s| s.trusted_hash.as_deref());
        let reason = match recorded {
            Some(saved) if saved == hash => continue,
            Some(_) => "stale",
            None => "not recorded",
        };
        problems.push(format!("{event} ({suffix}) {reason}"));
    }
    (!problems.is_empty()).then(|| {
        let checkout = root
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_owned()).display().to_string())
            .unwrap_or_else(|| "the checkout where you use LangSpan".into());
        format!(
            "codex: hook trust in {}: {}. To trust the current LangSpan hooks, open Codex at {checkout} and review them with /hooks.",
            config.display(), problems.join(", ")
        )
    })
}
