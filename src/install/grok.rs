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
    hook.get("command")
        .and_then(Value::as_str)
        .and_then(|command| command.strip_suffix(SUFFIX))
        .is_some_and(|body| {
            super::is_user_managed_for(
                CLAUDE,
                &json!({
                    "type": hook.get("type"), "command": CLAUDE.mark(body, true)
                }),
            )
        })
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
