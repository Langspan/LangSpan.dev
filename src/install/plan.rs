//! Planning a host's settings with LangSpan's hook entries replaced or
//! removed, and every other entry kept where it was.

use serde_json::{Map, Value, json};

use super::{UserRegistration, Vendor, is_user_managed_for};

fn remove_managed(
    vendor: Vendor,
    events: &[&str],
    table: &str,
    settings: &mut Map<String, Value>,
    prune_empty: bool,
    ours: &dyn Fn(&Value) -> bool,
) {
    let Some(Value::Object(hooks)) = settings.get_mut(table) else {
        return;
    };
    let mut removed = 0;
    hooks.retain(|event, groups| {
        let Value::Array(groups) = groups else {
            return true;
        };
        let registered = events.contains(&event.as_str());
        let mut entries = groups.iter().flat_map(super::entries_of);
        if !prune_empty && !registered && !entries.all(ours) {
            return true;
        }
        let before_event = removed;
        groups.retain_mut(|group| {
            if let Some(Value::Array(entries)) = group.get_mut("hooks") {
                let before = entries.len();
                entries.retain(|hook| !ours(hook));
                let changed = before - entries.len();
                removed += changed;
                return changed == 0 || !entries.is_empty();
            }
            let own = ours(group);
            removed += usize::from(own);
            !own
        });
        !groups.is_empty() || removed == before_event || (registered && !prune_empty)
    });
    if prune_empty
        && removed > 0
        && (hooks.is_empty()
            || vendor == Vendor::Antigravity && hooks.keys().all(|key| key == "enabled"))
    {
        settings.shift_remove(table);
    }
}

/// Plan one host's settings with a registration, or without any. Only
/// LangSpan's entries are replaced or removed; anything else in the file is
/// left as it is.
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
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HookFile {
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
) -> Result<Value, String> {
    let events = match file {
        HookFile::Grok => super::grok::EVENTS.to_vec(),
        _ => vendor.hook_events(),
    };
    let mut settings = match existing {
        None => Map::new(),
        Some(Value::Object(map)) => map,
        Some(_) => return Err("settings file must contain a JSON object".into()),
    };
    let table = vendor.table();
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
            if index < tool_events
                && !(file == HookFile::Grok && event.starts_with("PostToolUse"))
                && let Some(matcher) = vendor.matcher(event)
            {
                holder.insert("matcher".into(), matcher.into());
            }
            if vendor.flat(event) {
                groups.push(Value::Object(entry));
            } else {
                group.insert("hooks".into(), json!([entry]));
                groups.push(Value::Object(group));
            }
        }
    }
    Ok(Value::Object(settings))
}
