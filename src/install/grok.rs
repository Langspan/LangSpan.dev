use super::{UserRegistration, Vendor};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const CLAUDE: Vendor = Vendor::ClaudeCode;
const SUFFIX: &str = " --caller grok # langspan-managed:grok:v1";

pub(crate) fn home(home: &Path, grok_home: Option<PathBuf>) -> Option<PathBuf> {
    let dir = grok_home.unwrap_or_else(|| home.join(".grok"));
    dir.is_dir().then_some(dir)
}

pub(crate) fn detected_home(user: &super::user_install::detect::UserHome) -> Option<PathBuf> {
    let dir = user
        .env_path("GROK_HOME")
        .unwrap_or_else(|| user.home.join(".grok"));
    if dir.is_dir() {
        return Some(dir);
    }
    let name = format!("grok{}", std::env::consts::EXE_SUFFIX);
    let has_grok = |bin: &Path| {
        std::fs::metadata(bin.join(&name)).is_ok_and(|meta| crate::fs::local::is_executable(&meta))
    };
    let present = has_grok(&user.home.join(".local/bin"))
        || user.env_path("PATH").is_some_and(|path| {
            std::env::split_paths(&path)
                .filter(|bin| bin.is_absolute())
                .any(|bin| has_grok(&bin))
        });
    present.then_some(dir)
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

pub(crate) fn status_block(command: &str) -> String {
    format!(
        "{STATUS_HEADER}\n{STATUS_TYPE}\ncommand = {}\n",
        Value::from(command)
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

fn ours(text: &str, owned: &dyn Fn(&str) -> bool) -> Option<(String, String)> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    (0..lines.len().saturating_sub(2)).find_map(|start| {
        let &[header, kind, line] = lines.get(start..start + 3)? else {
            return None;
        };
        let command = (header.trim_end() == STATUS_HEADER && kind.trim_end() == STATUS_TYPE)
            .then(|| status_command(line, owned))??;
        let blank = start > 0 && lines.get(start - 1).is_some_and(|l| l.trim().is_empty());
        let without =
            lines.get(..start - usize::from(blank))?.concat() + &lines.get(start + 3..)?.concat();
        adds(&without, text, &command).then_some((without, command))
    })
}

fn status_command(line: &str, owned: &dyn Fn(&str) -> bool) -> Option<String> {
    let value = line.trim_end().strip_prefix("command = ")?;
    let table: toml::Table = toml::from_str(&format!("command = {value}")).ok()?;
    let command = table.get("command")?.as_str()?.to_owned();
    owned(&command).then_some(command)
}

pub(crate) fn plan_status_line(
    existing: Option<&str>,
    wanted: Option<&str>,
    owned: &dyn Fn(&str) -> bool,
) -> Result<(String, Option<String>), String> {
    let text = existing.unwrap_or_default();
    let table: toml::Table = toml::from_str(text)
        .map_err(|_| "config.toml is not valid TOML; nothing was changed".to_owned())?;
    let present = table
        .get("ui")
        .and_then(|ui| ui.get("status_line"))
        .is_some();
    let ours = ours(text, owned);
    let without = ours.as_ref().map_or(text, |(without, _)| without.as_str());
    let Some(command) = wanted else {
        return Ok((without.to_owned(), None));
    };
    if present && ours.is_none() {
        return Ok((
            text.to_owned(),
            Some("Grok Build already has a status line (`[ui.status_line]` in its config.toml); it was left as it is. To add LangSpan's counts to it, call `langspan statusline` from that command.".to_owned()),
        ));
    }
    if ours.as_ref().is_some_and(|(_, current)| current == command) {
        return Ok((text.to_owned(), None));
    }
    let mut out = without.to_owned();
    if !out.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str(&status_block(command));
    if !adds(without, &out, command) {
        return Ok((text.to_owned(), Some("Grok Build's config.toml sets `ui` in a form LangSpan cannot add a `[ui.status_line]` table to; it was left as it is. To show LangSpan's counts, set `ui.status_line` to a command that runs `langspan statusline`.".to_owned())));
    }
    Ok((out, None))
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
    use super::imports;

    const COMMAND: &str = "/opt/langspan statusline # langspan-managed:claude-code:statusline:v1";

    fn plan(config: &str, wanted: Option<&str>) -> (String, Option<String>) {
        let owned = |command: &str| command == COMMAND;
        super::plan_status_line(Some(config), wanted, &owned).unwrap()
    }

    #[test]
    fn an_inline_ui_table_is_left_as_it_is_with_a_note() {
        for config in ["ui = {}\n", "ui = { theme = \"dark\" }\n"] {
            let (planned, note) = plan(config, Some(COMMAND));
            assert_eq!(planned, config);
            assert!(note.is_some_and(|note| note.contains("Grok Build")));
            assert!(toml::from_str::<toml::Table>(&planned).is_ok());
        }
    }

    #[test]
    fn a_copy_of_the_block_inside_a_string_is_never_removed() {
        let config = format!(
            "note = \"\"\"\n[ui.status_line]\ntype = \"command\"\ncommand = \"{COMMAND}\"\n[x]\n\"\"\"\n"
        );
        assert_eq!(plan(&config, None).0, config);
        let (planned, _) = plan(&config, Some(COMMAND));
        assert_eq!(plan(&planned, None).0, config);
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
