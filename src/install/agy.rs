use super::*;
use std::collections::BTreeSet;

pub(super) const LEGACY_MARK: &str = " # langspan-managed:antigravity:user:v1";

pub(super) fn implicit_legacy_user_hook(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .and_then(|s| s.strip_suffix(LEGACY_MARK))
        .is_some_and(|body| parse_implicit(hook, body).is_some())
}

fn parse_implicit(hook: &Value, body: &str) -> Option<(UserRegistration, String)> {
    let (exe, tail) = body.rsplit_once(" hook antigravity --event ")?;
    let (event, options) = tail.split_at(tail.find(' ').unwrap_or(tail.len()));
    let mut explicit = hook.clone();
    *explicit.get_mut("command")? =
        format!("{exe} hook antigravity --event {event} --state-dir ''{options}{LEGACY_MARK}")
            .into();
    Some((
        parse_user_hook(Vendor::Antigravity, &explicit)?,
        event.to_owned(),
    ))
}

fn looks_like_langspan(command: &str) -> bool {
    let mut previous = "";
    command.contains("langspan-managed")
        || command
            .split(|c: char| c.is_whitespace() || "'\";&|()`<>".contains(c))
            .filter(|s| !s.is_empty())
            .any(|word| {
                let matched = word.rsplit('/').next() == Some("langspan")
                    || previous == "hook" && word == "antigravity";
                previous = word;
                matched
            })
}

fn older_destination(
    entry: &Value,
    command: &str,
    event: &str,
    state: &Path,
    root: &Path,
) -> Option<PathBuf> {
    let vendor = Vendor::Antigravity;
    let body = command.strip_suffix(LEGACY_MARK).unwrap_or(command);
    let mut marked = entry.clone();
    *marked.get_mut("command")? = format!("{body}{LEGACY_MARK}").into();
    let (hook, dest) = if let Some(hook) = parse_user_hook(vendor, &marked) {
        if hook.command_body(vendor, Some(event)) != body || hook.state_dir.as_os_str().is_empty() {
            return None;
        }
        let dir = root.join(".agents").join(&hook.state_dir);
        (hook, resolve_state(&dir)?)
    } else {
        let (hook, parsed_event) = parse_implicit(entry, body)?;
        if parsed_event != event {
            return None;
        }
        (hook, state.to_owned())
    };
    (command.ends_with(LEGACY_MARK) || hook.executable.file_name()?.to_str()? == "langspan")
        .then_some(dest)
}

fn resolve_state(path: &Path) -> Option<PathBuf> {
    match fs::canonicalize(path) {
        Ok(dir) => dir.is_dir().then_some(dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(path).is_err() => {
            Some(resolve_state(path.parent()?)?.join(path.file_name()?))
        }
        _ => None,
    }
}

pub(crate) fn older_destinations<'a>(
    settings: &'a Value,
    state: &Path,
    root: &Path,
    project: &Value,
) -> Result<BTreeSet<(&'a str, PathBuf)>, (&'a str, &'a str)> {
    let vendor = Vendor::Antigravity;
    let mut older = BTreeSet::new();
    for (name, group) in settings.as_object().into_iter().flatten() {
        if group.get("enabled").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        for (event, rows) in group.as_object().into_iter().flatten() {
            for entry in rows.as_array().into_iter().flatten().flat_map(entries_of) {
                let Some(command) = entry
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|s| looks_like_langspan(s))
                else {
                    continue;
                };
                if parse_user_hook(vendor, entry).is_some_and(|hook| {
                    hook.command_for_event(vendor, Some(event)) == command
                        && covers(project, root, event, &hook.executable)
                }) {
                    continue;
                }
                let dest = older_destination(entry, command, event, state, root)
                    .ok_or((name.as_str(), event.as_str()))?;
                older.insert((name.as_str(), dest));
            }
        }
    }
    Ok(older)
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
