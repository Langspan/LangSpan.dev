//! The entries an earlier version left in the settings of the two hosts
//! LangSpan no longer supports, recognised so that `uninstall` still takes
//! them out.

use super::{SERVER_NAME, is_langspan_status_line, parse_claude_entry};
use crate::install::{self, Vendor, parse_project_hook, parse_user_hook};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(crate) const CURSOR_HOOKS: &str = "hooks.json";
pub(crate) const CURSOR_MCP: &str = "mcp.json";
pub(crate) const CURSOR_STATUS_LINE: &str = "cli-config.json";
pub(crate) const HERMES_CONFIG: &str = "config.yaml";

const CURSOR_MARKS: [&str; 2] = [
    "LANGSPAN_MANAGED=cursor:v1 ",
    "LANGSPAN_MANAGED=cursor:user:v1 ",
];

/// The state directory of a hook entry LangSpan wrote for Cursor. The
/// command is Claude Code's but for the host's name and the mark, which is a
/// leading assignment, so Claude Code's exact parsers read it: an edited
/// command is the person's and stays.
fn cursor_state_dir(entry: &Value) -> Option<PathBuf> {
    let command = entry.get("command")?.as_str()?;
    let body = CURSOR_MARKS
        .iter()
        .find_map(|mark| command.strip_prefix(mark))?;
    let (executable, options) = body.split_once(" hook cursor")?;
    let marked = |level: &str| {
        json!({
            "type": entry.get("type"),
            "command": format!("{executable} hook claude-code{options} # langspan-managed:claude-code{level}:v1"),
        })
    };
    parse_user_hook(Vendor::ClaudeCode, &marked(":user"))
        .map(|hook| hook.state_dir)
        .or_else(|| parse_project_hook(Vendor::ClaudeCode, &marked("")).map(|hook| hook.state_dir))
}

/// Cursor's `hooks.json` without LangSpan's entries: `{}` when they were all
/// it held besides the `version` an install put there.
pub(crate) fn without_cursor_hooks(mut settings: Value) -> Value {
    let Some(events) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return settings;
    };
    let mut removed = false;
    events.retain(|_, entries| {
        let Some(entries) = entries.as_array_mut() else {
            return true;
        };
        let before = entries.len();
        entries.retain(|entry| cursor_state_dir(entry).is_none());
        let changed = entries.len() < before;
        removed |= changed;
        !changed || !entries.is_empty()
    });
    if removed && events.is_empty() {
        if let Some(settings) = settings.as_object_mut() {
            settings.shift_remove("hooks");
        }
        if settings == json!({"version": 1}) {
            return json!({});
        }
    }
    settings
}

const HERMES_BEGIN: &str = "# langspan:begin";
const HERMES_END: &str = "# langspan:end";

/// LangSpan's block in a Hermes profile's `config.yaml`, and the owner's
/// text around it, byte for byte.
fn hermes_block(text: &str) -> Result<Option<(&str, String)>, crate::Error> {
    let (mut pos, mut begin, mut end, mut broken) = (0, None, None, false);
    for line in text.split_inclusive('\n') {
        let next = pos + line.len();
        if line.starts_with(HERMES_BEGIN) {
            broken |= begin.is_some() || end.is_some();
            begin = Some(pos);
        } else if line.starts_with(HERMES_END) {
            broken |= begin.is_none() || end.is_some();
            end = Some(next);
        }
        pos = next;
    }
    match (broken, begin, end) {
        (false, None, None) => Ok(None),
        (false, Some(begin), Some(end)) => Ok(text
            .get(begin..end)
            .zip(text.get(..begin).zip(text.get(end..)))
            .map(|(block, (before, after))| (block, format!("{before}{after}")))),
        _ => Err(format!(
            "it holds a broken or repeated LangSpan block (lines starting {HERMES_BEGIN} or {HERMES_END}); fix or remove them by hand"
        )
        .into()),
    }
}

/// A Hermes profile's `config.yaml` without LangSpan's block.
pub(crate) fn without_hermes_block(text: &str) -> Result<String, crate::Error> {
    Ok(hermes_block(text)?.map_or_else(|| text.to_owned(), |(_, owner)| owner))
}

/// Whether LangSpan's entries in the settings file `path` name another state
/// directory: another coordinator's install, which an `uninstall` that does
/// not name the host leaves alone.
pub(crate) fn elsewhere(path: &Path, state_dir: &Path) -> Result<bool, crate::Error> {
    let name = path.file_name().and_then(|name| name.to_str());
    if name == Some(HERMES_CONFIG) {
        let text = install::read_text(path)?.unwrap_or_default();
        let Some((block, _)) = hermes_block(&text)? else {
            return Ok(false);
        };
        let ours = block
            .lines()
            .filter_map(|line| line.trim_start().strip_prefix("command: "))
            .filter_map(|command| serde_json::from_str::<String>(command).ok())
            .any(|command| {
                state_dir_of(&command).is_some_and(|dir| install::same_directory(&dir, state_dir))
            });
        return Ok(!ours);
    }
    let settings = install::read(path)?.unwrap_or_default();
    let named: Vec<PathBuf> = match name {
        Some(CURSOR_HOOKS) => install::managed_hooks(&settings, |_| true)
            .iter()
            .filter_map(cursor_state_dir)
            .collect(),
        Some(CURSOR_MCP) => settings
            .get("mcpServers")
            .and_then(|servers| servers.get(SERVER_NAME))
            .and_then(parse_claude_entry)
            .map(|server| server.state_dir)
            .into_iter()
            .collect(),
        _ => settings
            .get("statusLine")
            .filter(|line| is_langspan_status_line(line))
            .and_then(|line| line.get("command")?.as_str()?.split_once(" statusline"))
            .and_then(|(command, _)| state_dir_of(command).or_else(install::unnamed_state_dir))
            .into_iter()
            .collect(),
    };
    Ok(named
        .iter()
        .any(|named| !install::same_directory(named, state_dir)))
}

/// The state directory an installed command names.
fn state_dir_of(command: &str) -> Option<PathBuf> {
    let mut words = install::words(command)?.into_iter();
    words.find(|word| word == "--state-dir")?;
    words.next().map(PathBuf::from)
}
