//! Planning a host's settings with LangSpan's hook entries replaced or
//! removed, and every other entry kept where it was.

use serde_json::{Map, Value, json};

use super::{Registration, UserRegistration, Vendor, is_managed_for, is_user_managed_for};

fn remove_managed(
    vendor: Vendor,
    events: &[&str],
    table: &str,
    settings: &mut Map<String, Value>,
    prune_empty: bool,
    ours: &dyn Fn(&Value) -> bool,
) -> usize {
    let mut removed = 0;
    let Some(Value::Object(hooks)) = settings.get_mut(table) else {
        return 0;
    };
    for &event in events {
        let Some(Value::Array(groups)) = hooks.get_mut(event) else {
            continue;
        };
        let before_event = removed;
        if vendor.flat(event) {
            let before = groups.len();
            groups.retain(|hook| !ours(hook));
            removed += before - groups.len();
        }
        groups.retain_mut(|group| {
            if let Some(Value::Array(entries)) = group.get_mut("hooks") {
                let before = entries.len();
                entries.retain(|hook| !ours(hook));
                let changed = before - entries.len();
                removed += changed;
                return changed == 0 || !entries.is_empty();
            }
            true
        });
        if prune_empty && removed > before_event && groups.is_empty() {
            hooks.shift_remove(event);
        }
    }
    if prune_empty
        && removed > 0
        && (hooks.is_empty()
            || vendor == Vendor::Antigravity && hooks.keys().all(|key| key == "enabled"))
    {
        settings.shift_remove(table);
    }
    removed
}

/// Return the settings with LangSpan's entries replaced (install) or removed.
pub fn plan(existing: Option<Value>, registration: Option<&Registration>) -> Result<Value, String> {
    plan_for(Vendor::ClaudeCode, existing, registration)
}

/// Plan one host's registration without changing another host's entries or
/// trust configuration. Codex inherits project trust from the native host.
pub fn plan_for(
    vendor: Vendor,
    existing: Option<Value>,
    registration: Option<&Registration>,
) -> Result<Value, String> {
    let command = registration.map(|r| move |event: &str| r.command_for_event(vendor, Some(event)));
    plan_hooks(
        vendor,
        existing,
        command.as_ref().map(|c| c as &dyn Fn(&str) -> String),
        &|hook| is_managed_for(vendor, hook),
        HookFile::Project,
        registration.is_some_and(|r| r.outline_reads),
    )
}

/// The same plan for the host's user-level file. Only user-level entries
/// are replaced or removed; anything else in the file is left as it is.
pub fn plan_user_for(
    vendor: Vendor,
    existing: Option<Value>,
    registration: Option<&UserRegistration>,
) -> Result<Value, String> {
    let command = registration.map(|r| move |event: &str| r.command_for_event(vendor, Some(event)));
    plan_hooks(
        vendor,
        existing,
        command.as_ref().map(|c| c as &dyn Fn(&str) -> String),
        &|hook| is_user_managed_for(vendor, hook),
        HookFile::User,
        registration.is_some_and(|r| r.outline_reads),
    )
}

/// What the between-step watcher's command adds to the prompt hook's own
/// (issue #214).
const WATCH_WORDS: &str = " --mode between-steps";

/// The watcher entry for the prompt hook `command`: the same command with
/// `--mode between-steps`, run in the background, past its own bound.
fn watcher_entry(vendor: Vendor, command: &str, user: bool) -> Option<Map<String, Value>> {
    let body = vendor.unmark(command, user)?;
    let mut entry = Map::new();
    entry.insert("type".into(), "command".into());
    entry.insert(
        "command".into(),
        vendor.mark(&format!("{body}{WATCH_WORDS}"), user).into(),
    );
    entry.insert("asyncRewake".into(), true.into());
    entry.insert(
        "timeout".into(),
        crate::hosts::WATCHER_TIMEOUT_SECONDS.into(),
    );
    Some(entry)
}

/// Whether `hook` is a watcher LangSpan wrote: a background entry whose
/// command is one of `ours` with `--mode between-steps` added.
fn is_watcher(vendor: Vendor, hook: &Value, user: bool, ours: &dyn Fn(&Value) -> bool) -> bool {
    vendor.watcher_event().is_some()
        && hook.get("asyncRewake") == Some(&json!(true))
        && hook
            .get("command")
            .and_then(Value::as_str)
            .and_then(|command| vendor.unmark(command, user))
            .and_then(|body| body.strip_suffix(WATCH_WORDS))
            .is_some_and(|body| {
                ours(&json!({"type": "command", "command": vendor.mark(body, user)}))
            })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HookFile {
    Project,
    User,
    Grok,
}

/// `command` gives the generated command for each event.
pub(super) fn plan_hooks(
    vendor: Vendor,
    existing: Option<Value>,
    command: Option<&dyn Fn(&str) -> String>,
    ours: &dyn Fn(&Value) -> bool,
    file: HookFile,
    outline_reads: bool,
) -> Result<Value, String> {
    let user = file != HookFile::Project;
    let events = match file {
        HookFile::Grok => super::grok::EVENTS.to_vec(),
        _ => vendor.hook_events(),
    };
    let ours = &|hook: &Value| ours(hook) || is_watcher(vendor, hook, user, ours);
    let mut settings = match existing {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err("settings file must contain a JSON object".into()),
    };
    let table = if vendor == Vendor::Antigravity && !user {
        let old = super::ANTIGRAVITY_HOOK_NAME;
        if settings.get(old).is_some_and(|value| !value.is_object()) {
            return Err(format!(
                "settings `{old}` must be a JSON object; nothing was changed"
            ));
        }
        let disabled =
            settings.get(old).and_then(|group| group.get("enabled")) == Some(&Value::Bool(false));
        let removed = remove_managed(vendor, &events, old, &mut settings, true, ours);
        if command.is_some() && removed > 0 && disabled {
            settings
                .entry(super::ANTIGRAVITY_PROJECT_GROUP)
                .or_insert(json!({"enabled":false}));
        }
        super::ANTIGRAVITY_PROJECT_GROUP
    } else {
        vendor.table()
    };
    if let Some(hooks) = settings.get(table)
        && !hooks.is_object()
    {
        return Err(format!(
            "settings `{table}` must be a JSON object; nothing was changed"
        ));
    }
    remove_managed(
        vendor,
        &events,
        table,
        &mut settings,
        command.is_none() || file == HookFile::Grok,
        ours,
    );
    if let Some(command) = command {
        let hooks = settings
            .entry(table)
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
            .ok_or_else(|| format!("settings `{table}` must be a JSON object"))?;
        let tool_events = match file {
            HookFile::Grok => super::grok::TOOL_EVENTS,
            _ => vendor.events().len(),
        };
        for (index, event) in events.into_iter().enumerate() {
            let groups = hooks
                .entry(event)
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| format!("settings `{table}.{event}` must be an array"))?;
            let mut entry = vendor.hook_entry(event, command(event));
            let mut group = Map::new();
            let holder = if vendor.flat(event) {
                &mut entry
            } else {
                &mut group
            };
            let matcher = match file {
                HookFile::Grok => super::grok::matcher(event, outline_reads),
                _ => vendor.matcher_for(event, outline_reads).map(str::to_owned),
            };
            if index < tool_events
                && let Some(matcher) = matcher
            {
                holder.insert("matcher".into(), matcher.into());
            }
            if vendor.flat(event) {
                groups.push(Value::Object(entry));
            } else {
                let watcher = (file != HookFile::Grok && vendor.watcher_event() == Some(event))
                    .then(|| watcher_entry(vendor, &command(event), user))
                    .flatten();
                let entries = std::iter::once(entry).chain(watcher).map(Value::Object);
                group.insert("hooks".into(), Value::Array(entries.collect()));
                groups.push(Value::Object(group));
            }
        }
    }
    Ok(Value::Object(settings))
}
