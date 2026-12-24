//! LangSpan's hooks in a Codex hooks file, and whether Codex has a review of
//! them on record.
use crate::ids::sha256;
use crate::install;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Default, Deserialize)]
struct Config {
    model_provider: Option<String>,
    profile: Option<String>,
    #[serde(default)]
    profiles: BTreeMap<String, Profile>,
    #[serde(default)]
    hooks: Hooks,
    #[serde(default)]
    features: Features,
}

#[derive(Deserialize)]
struct Profile {
    model_provider: Option<String>,
}

#[derive(Default, Deserialize)]
struct Features {
    hooks: Option<bool>,
}

#[derive(Default, Deserialize)]
struct Hooks {
    #[serde(default)]
    state: BTreeMap<String, HookState>,
}

#[derive(Deserialize)]
struct HookState {
    trusted_hash: Option<String>,
    enabled: Option<bool>,
}

pub(super) fn recorded(config: &Path) -> Result<BTreeMap<String, String>, &'static str> {
    let states = saved(config)?.hooks.state.into_iter();
    Ok(states
        .filter_map(|(key, state)| Some((key, state.trusted_hash?)))
        .collect())
}

fn saved(config: &Path) -> Result<Config, &'static str> {
    let text = install::read_text(config).map_err(|_| "cannot read")?;
    toml::from_str(text.as_deref().unwrap_or_default()).map_err(|_| "cannot parse")
}

/// Whether Codex talks to another provider, which has its own key: `codex
/// login status` says nothing about that one.
pub(crate) fn other_provider(config: &Path) -> bool {
    let mut saved = saved(config).unwrap_or_default();
    let profile = saved.profile.and_then(|name| saved.profiles.remove(&name));
    let provider = profile.and_then(|own| own.model_provider);
    let provider = provider.or(saved.model_provider);
    provider.is_some_and(|name| name != "openai")
}

/// Whether Codex runs the hook with this key once it is approved.
pub(super) fn turned_on(config: &Path) -> impl Fn(&str) -> bool + use<> {
    let saved = saved(config).unwrap_or_default();
    move |key| {
        saved.features.hooks != Some(false)
            && saved.hooks.state.get(key).and_then(|state| state.enabled) != Some(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hook {
    pub(super) event: String,
    pub(super) matcher: Option<String>,
    pub(super) command: String,
    pub(super) suffix: String,
    pub(super) settings: Vec<String>,
    pub(super) hash: String,
}

pub(super) fn hooks_in(settings: &Value, ours: impl Fn(&Value) -> bool) -> Vec<Hook> {
    let mut found = Vec::new();
    let events = settings.get("hooks").and_then(Value::as_object);
    for (event, groups) in events.into_iter().flatten() {
        let event_key = event_key(event);
        for (g, group) in groups.as_array().into_iter().flatten().enumerate() {
            let hooks = group.get("hooks").and_then(Value::as_array);
            for (h, hook) in hooks.into_iter().flatten().enumerate() {
                if ours(hook) {
                    let text = |value: Option<&Value>| Some(value?.as_str()?.to_owned());
                    let identity = identity(&event_key, group, hook);
                    found.push(Hook {
                        event: event.clone(),
                        matcher: text(group.get("matcher")),
                        command: text(hook.get("command")).unwrap_or_default(),
                        suffix: format!("{event_key}:{g}:{h}"),
                        settings: settings_of(&identity),
                        hash: format!(
                            "sha256:{}",
                            sha256::hex(&sha256::digest(identity.to_string().as_bytes()))
                        ),
                    });
                }
            }
        }
    }
    found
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

fn identity(event: &str, group: &Value, hook: &Value) -> Value {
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
    identity
}

fn settings_of(identity: &Value) -> Vec<String> {
    let handler = identity.pointer("/hooks/0").and_then(Value::as_object);
    handler
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| match (name.as_str(), value) {
            ("type" | "command", _) | ("async", Value::Bool(false)) => None,
            ("timeout", seconds) => Some(format!("time limit {seconds} s")),
            _ => Some(format!("{name} {value}")),
        })
        .collect()
}

pub(crate) fn kept_approval(path: &Path, config: &Path, settings: &Value) -> Option<String> {
    let file = install::resolved(path);
    let recorded = recorded(config).ok()?;
    let ours = |hook: &Value| install::is_user_managed_for(install::Vendor::Codex, hook);
    let kept = hooks_in(settings, ours)
        .iter()
        .any(|hook| recorded.contains_key(&format!("{}:{}", file.display(), hook.suffix)));
    kept.then(|| {
        format!(
            "Codex keeps its own record that these hooks were approved, so installing the same hooks again needs no new yes. LangSpan leaves that record alone. To have Codex ask again, delete the [hooks.state] entries that name {} from {}.",
            file.display(),
            config.display()
        )
    })
}

pub(crate) fn problem(
    path: &Path,
    config: &Path,
    root: Option<&Path>,
    settings: &Value,
    ours: impl Fn(&Value) -> bool,
) -> Option<String> {
    let hooks = hooks_in(settings, ours);
    if hooks.is_empty() {
        return None;
    }
    let Ok(path) = path.canonicalize() else {
        return Some("codex: cannot resolve hooks.json to check hook trust.".into());
    };
    let recorded = match recorded(config) {
        Ok(recorded) => recorded,
        Err(what) => return Some(format!("codex: {what} config.toml to check hook trust.")),
    };
    let mut problems = Vec::new();
    for hook in hooks {
        let reason = match recorded.get(&format!("{}:{}", path.display(), hook.suffix)) {
            Some(saved) if *saved == hook.hash => continue,
            Some(_) => "stale",
            None => "not recorded",
        };
        problems.push(format!("{} ({}) {reason}", hook.event, hook.suffix));
    }
    (!problems.is_empty()).then(|| {
        let checkout = root
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.to_owned()).display().to_string())
            .unwrap_or_else(|| "the checkout where you use LangSpan".into());
        let project = root.is_some_and(|root| path.starts_with(install::resolved(root)));
        let setup = if project { "" } else { "run `langspan setup`, which shows them and asks, or " };
        format!(
            "codex: hook trust in {}: {}. To trust the current LangSpan hooks, {setup}open Codex at {checkout} and review them with /hooks.",
            config.display(), problems.join(", ")
        )
    })
}
