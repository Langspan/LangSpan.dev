use super::{UserRegistration, Vendor};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const CLAUDE: Vendor = Vendor::ClaudeCode;
const SUFFIX: &str = " --caller grok # langspan-managed:grok:v1";

pub(crate) fn home(home: &Path, grok_home: Option<PathBuf>) -> Option<PathBuf> {
    let dir = grok_home.unwrap_or_else(|| home.join(".grok"));
    dir.is_dir().then_some(dir)
}

pub(crate) fn hooks_path(dir: &Path) -> PathBuf {
    dir.join("hooks/langspan.json")
}

pub(crate) fn supports_event(event: &str) -> bool {
    matches!(
        event,
        "SessionStart"
            | "UserPromptSubmit"
            | "PreToolUse"
            | "PostToolUse"
            | "PostToolUseFailure"
            | "PermissionDenied"
            | "Stop"
            | "StopFailure"
            | "StopCancelled"
            | "Notification"
            | "SubagentStart"
            | "SubagentStop"
            | "PreCompact"
            | "PostCompact"
            | "SessionEnd"
    )
}

pub(crate) fn managed(hook: &Value) -> bool {
    registration(hook).is_some()
}

pub(crate) fn registration(hook: &Value) -> Option<UserRegistration> {
    let body = hook.get("command")?.as_str()?.strip_suffix(SUFFIX)?;
    super::parse_user_hook(
        CLAUDE,
        &json!({
            "type": hook.get("type"), "command": CLAUDE.mark(body, true)
        }),
    )
}

pub(crate) fn plan(
    existing: Option<Value>,
    registration: Option<&UserRegistration>,
) -> Result<Value, crate::Error> {
    let command = registration
        .map(|r| move |event: &str| format!("{}{SUFFIX}", r.command_body(CLAUDE, Some(event))));
    super::plan::plan_hooks(
        CLAUDE,
        existing,
        command.as_ref().map(|c| c as &dyn Fn(&str) -> String),
        &managed,
        super::plan::HookFile::Grok,
        registration.is_some_and(|r| r.outline_reads),
    )
    .map_err(Into::into)
}

const STATUS_HEADER: &str = "[ui.status_line]";
const STATUS_TYPE: &str = "type = \"command\"";

fn status_block(command: &str) -> String {
    format!(
        "{STATUS_HEADER}\n{STATUS_TYPE}\ncommand = {}\n",
        super::user_install::toml_string(command)
    )
}

fn with_status(mut table: toml::Table, command: &str) -> Option<toml::Table> {
    let ui = table
        .entry("ui")
        .or_insert_with(|| toml::Table::new().into())
        .as_table_mut()?;
    let mut line = toml::Table::new();
    line.insert("type".into(), "command".into());
    line.insert("command".into(), command.into());
    ui.insert("status_line".into(), line.into());
    Some(table)
}

fn adds(before: &str, after: &str, command: &str) -> bool {
    let after = toml::from_str::<toml::Table>(after).ok();
    after.is_some()
        && toml::from_str(before)
            .ok()
            .and_then(|table| with_status(table, command))
            == after
}

fn ours(text: &str) -> Option<(String, String)> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    (0..lines.len().saturating_sub(2)).find_map(|start| {
        let command = (lines[start].trim_end() == STATUS_HEADER
            && lines[start + 1].trim_end() == STATUS_TYPE)
            .then(|| status_command(lines[start + 2]))??;
        let blank = start > 0 && lines[start - 1].trim().is_empty();
        let without = lines[..start - usize::from(blank)].concat() + &lines[start + 3..].concat();
        adds(&without, text, &command).then_some((without, command))
    })
}

fn status_command(line: &str) -> Option<String> {
    let value = line.trim_end().strip_prefix("command = ")?;
    let table: toml::Table = toml::from_str(&format!("command = {value}")).ok()?;
    let command = table.get("command")?.as_str()?.to_owned();
    super::user_install::is_langspan_status_line(&json!({"type": "command", "command": command}))
        .then_some(command)
}

pub(crate) fn plan_status_line(
    existing: Option<&str>,
    choice: &super::user_install::StatusLineChoice,
) -> Result<(String, Option<String>), String> {
    use super::user_install::StatusLineChoice;
    let text = existing.unwrap_or_default();
    if *choice == StatusLineChoice::Unchanged {
        return Ok((text.to_owned(), None));
    }
    let table: toml::Table = toml::from_str(text)
        .map_err(|_| "config.toml is not valid TOML; nothing was changed".to_owned())?;
    let present = table
        .get("ui")
        .and_then(|ui| ui.get("status_line"))
        .is_some();
    let ours = ours(text);
    let without = ours.as_ref().map_or(text, |(without, _)| without.as_str());
    match choice {
        StatusLineChoice::Unchanged | StatusLineChoice::Off => Ok((without.to_owned(), None)),
        StatusLineChoice::On { .. } if present && ours.is_none() => Ok((
            text.to_owned(),
            Some("Grok Build already has a status line (`[ui.status_line]` in its config.toml); it was left as it is. To add LangSpan's counts to it, call `langspan statusline` from that command.".to_owned()),
        )),
        StatusLineChoice::On {
            executable,
            state_dir,
        } => {
            let command = super::user_install::status_line_command(executable, state_dir);
            if ours.as_ref().is_some_and(|(_, current)| *current == command) {
                return Ok((text.to_owned(), None));
            }
            let mut out = without.to_owned();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(&status_block(&command));
            if !adds(without, &out, &command) {
                return Ok((text.to_owned(), Some("Grok Build's config.toml sets `ui` in a form LangSpan cannot add a `[ui.status_line]` table to; it was left as it is. To show LangSpan's counts, set `ui.status_line` to a command that runs `langspan statusline`.".to_owned())));
            }
            Ok((out, None))
        }
    }
}

fn imports(config: &str, env: Option<&str>) -> bool {
    if let Some(value) = env.filter(|value| !value.is_empty()) {
        return !matches!(value, "0" | "false");
    }
    let mut table = Some("");
    for line in config.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            table = line
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .map(str::trim);
        } else if let Some((key, value)) = line.split_once('=')
            && value.trim() == "false"
            && let Some(table) = table
            && table
                .split('.')
                .filter(|_| !table.is_empty())
                .chain(key.split('.'))
                .map(str::trim)
                .eq(["compat", "claude", "hooks"])
        {
            return false;
        }
    }
    true
}

pub(crate) fn import_finding(
    settings: &Path,
    dir: &Path,
    env: Option<&std::ffi::OsStr>,
) -> Option<(bool, String)> {
    if !settings.is_file() {
        return None;
    }
    let config = dir.join("config.toml");
    let text = super::read_text(&config).ok().flatten().unwrap_or_default();
    if !imports(&text, env.map(|s| s.to_string_lossy()).as_deref()) {
        return Some((true, "grok: Claude Code hook import is off".into()));
    }
    Some((
        false,
        format!(
            "grok: Grok also runs the Claude Code hooks from {}. LangSpan's imported hooks do nothing inside Grok. Other hooks configured in both places run twice, and Grok shows unsupported-field notices. To turn off import, add these lines to {}:\n[compat.claude]\nhooks = false",
            settings.display(),
            config.display()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::user_install::{StatusLineChoice, status_line_command, toml_string};
    use super::imports;
    use std::path::PathBuf;

    fn on() -> (StatusLineChoice, String) {
        let (executable, state_dir) = (PathBuf::from("/opt/langspan"), PathBuf::from("/s"));
        let command = status_line_command(&executable, &state_dir);
        let choice = StatusLineChoice::On {
            executable,
            state_dir,
        };
        (choice, command)
    }

    #[test]
    fn an_inline_ui_table_is_left_as_it_is_with_a_note() {
        let (choice, _) = on();
        for config in ["ui = {}\n", "ui = { theme = \"dark\" }\n"] {
            let (planned, note) = super::plan_status_line(Some(config), &choice).unwrap();
            assert_eq!(planned, config);
            assert!(note.is_some_and(|note| note.contains("Grok Build")));
            assert!(toml::from_str::<toml::Table>(&planned).is_ok());
        }
    }

    #[test]
    fn a_copy_of_the_block_inside_a_string_is_never_removed() {
        let (on, command) = on();
        let config = format!(
            "note = \"\"\"\n[ui.status_line]\ntype = \"command\"\ncommand = {}\n[x]\n\"\"\"\n",
            toml_string(&command)
        );
        let (off, _) = super::plan_status_line(Some(&config), &StatusLineChoice::Off).unwrap();
        assert_eq!(off, config);
        let (planned, _) = super::plan_status_line(Some(&config), &on).unwrap();
        let (removed, _) = super::plan_status_line(Some(&planned), &StatusLineChoice::Off).unwrap();
        assert_eq!(removed, config);
    }

    #[test]
    fn empty_grok_claude_hooks_enabled_is_unset_per_config_reference_line_134() {
        assert!(!imports("[compat.claude]\nhooks = false", Some("")));
    }

    #[test]
    fn only_an_unquoted_false_in_the_claude_hook_setting_disables_import() {
        for config in [
            "  [compat.claude] # comment\r\n hooks = false # comment\r\n",
            "compat.claude.hooks=false",
            "[ compat . claude ]\n hooks = false",
            "[compat]\nclaude.hooks = false",
        ] {
            assert!(!imports(config, None));
            for value in ["1", "true", "other"] {
                assert!(imports(config, Some(value)));
            }
        }
        for config in [
            "# compat.claude.hooks=false",
            "[compat.claude]\nhooks='false'",
            "[compat.claude]\nhooks=\"false\"",
            "[compat.cursor]\nhooks=false",
            "[other]\ncompat.claude.hooks=false",
        ] {
            assert!(imports(config, None));
            for value in ["0", "false"] {
                assert!(!imports(config, Some(value)));
            }
        }
    }
}
