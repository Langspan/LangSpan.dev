use super::*;
use std::collections::BTreeSet;

pub(super) const LEGACY_MARK: &str = " # langspan-managed:antigravity:user:v1";

pub(super) fn implicit_legacy_user_hook(hook: &Value) -> bool {
    let Some(command) = hook.get("command").and_then(Value::as_str) else {
        return false;
    };
    let Some(body) = command.strip_suffix(LEGACY_MARK) else {
        return false;
    };
    let Some((exe, tail)) = body.rsplit_once(" hook antigravity --event ") else {
        return false;
    };
    let (event, options) = tail.split_at(tail.find(' ').unwrap_or(tail.len()));
    let mut explicit = hook.clone();
    let Some(field) = explicit.get_mut("command") else {
        return false;
    };
    *field = format!("{exe} hook antigravity --event {event} --state-dir ''{options}{LEGACY_MARK}")
        .into();
    parse_user_hook(Vendor::Antigravity, &explicit).is_some()
}

pub(crate) fn older_destinations(
    settings: &Value,
    state: &Path,
    root: &Path,
    project: &Value,
) -> BTreeSet<PathBuf> {
    let Some(group) = settings.get(ANTIGRAVITY_HOOK_NAME) else {
        return BTreeSet::new();
    };
    if group.get("enabled").and_then(Value::as_bool) == Some(false) {
        return BTreeSet::new();
    }
    Vendor::Antigravity
        .hook_events()
        .into_iter()
        .flat_map(|event| {
            rows(group, event)
                .flat_map(entries_of)
                .map(move |entry| (event, entry))
        })
        .filter_map(|(event, entry)| {
            let command = entry.get("command")?.as_str()?;
            let body = Vendor::Antigravity.unmark(command, true)?;
            let words = words(body)?;
            if words.get(1)? != "hook" || words.get(2)? != "antigravity" {
                return None;
            }
            if command.ends_with(Vendor::Antigravity.user_marker())
                && covers(project, root, event, Path::new(words.first()?))
            {
                return None;
            }
            let (options, _) = words.get(3..)?.as_chunks::<2>();
            let explicit = options
                .iter()
                .find_map(|[flag, value]| (flag == "--state-dir").then_some(value));
            Some(explicit.map_or_else(|| state.to_owned(), |dir| root.join(".agents").join(dir)))
        })
        .collect()
}

fn rows<'a>(group: &'a Value, event: &str) -> impl Iterator<Item = &'a Value> {
    group
        .get(event)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

pub(crate) fn covers(settings: &Value, root: &Path, event: &str, exe: &Path) -> bool {
    let vendor = Vendor::Antigravity;
    let Some(group) = settings.get(ANTIGRAVITY_PROJECT_GROUP) else {
        return false;
    };
    group.get("enabled").and_then(Value::as_bool) != Some(false)
        && rows(group, event).any(|row| {
            let matcher = row.get("matcher");
            let tool_event = vendor.events().contains(&event);
            if tool_event != row.get("hooks").is_some_and(Value::is_array)
                || tool_event && matcher != Some(&json!(vendor.matcher_for(event, false)))
                || !tool_event && matcher.is_some()
            {
                return false;
            }
            entries_of(row).into_iter().any(|entry| {
                parse_project_hook(vendor, entry).is_some_and(|hook| {
                    same_directory(&hook.root, root)
                        && same_directory(&hook.executable, exe)
                        && entry.get("command").and_then(Value::as_str)
                            == Some(&hook.command_for_event(vendor, Some(event)))
                })
            })
        })
}
