use super::*;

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
                || tool_event
                    && matcher != vendor.matcher_for(event, false).map(|m| json!(m)).as_ref()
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
