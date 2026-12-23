//! What is missing, and who can put it right: the one list that a terminal, a
//! program and Claude Code's start skill all read.
use super::codex_set::HookSet;
use crate::install;
use serde_json::{Value, json};
use std::{
    fmt,
    path::{Path, PathBuf},
};

/// How a requirement can be met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fix {
    /// This command puts it right after a yes.
    Run(String),
    /// The same, once the person has seen these hooks: the command approves
    /// exactly this set.
    Codex(HookSet),
    /// Only the person can do it, in this program, opened in this directory.
    Open(&'static str, PathBuf),
    /// Only the person can do it, outside LangSpan.
    Person,
}

/// One thing that is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Requirement {
    pub(crate) why: String,
    pub(crate) fix: Fix,
}

impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.why)?;
        match &self.fix {
            Fix::Run(command) => write!(f, " Run `{command}`."),
            Fix::Codex(set) => write!(f, "\n{}\n{}", set.describe(), set.how_to_approve()),
            Fix::Open(..) | Fix::Person => Ok(()),
        }
    }
}

impl std::error::Error for Requirement {}

impl Requirement {
    /// The requirement an error states. One that names no fix is the person's.
    pub(crate) fn of(error: crate::Error) -> Self {
        match error.downcast::<Self>() {
            Ok(requirement) => *requirement,
            Err(error) => Self {
                why: error.to_string(),
                fix: Fix::Person,
            },
        }
    }

    /// The requirement for a program: `command` runs as it stands after a yes,
    /// `open` takes the person to the place only they can act in.
    pub(crate) fn item(&self, tool: &str) -> Value {
        let why = &self.why;
        match &self.fix {
            Fix::Run(command) if command.starts_with("sudo ") => {
                let open = window(command, Path::new("/"));
                json!({"tool": tool, "missing": why, "after_yes": false, "command": command, "open": open})
            }
            Fix::Run(command) => {
                json!({"tool": tool, "missing": why, "after_yes": true, "command": command})
            }
            Fix::Codex(set) => {
                let (command, show) = (set.command(), set.describe());
                json!({"tool": tool, "missing": why, "after_yes": true, "command": command, "show": show})
            }
            Fix::Open(program, cwd) => {
                let (command, open) = (at(program, cwd), window(program, cwd));
                json!({"tool": tool, "missing": why, "after_yes": false, "command": command, "open": open})
            }
            Fix::Person => json!({"tool": tool, "missing": why, "after_yes": false}),
        }
    }
}

fn at(command: &str, cwd: &Path) -> String {
    format!("cd {} && {command}", install::quote(&cwd.to_string_lossy()))
}

/// The command that opens a terminal window with `command` running in `cwd`,
/// where LangSpan knows how to.
pub(crate) fn window(command: &str, cwd: &Path) -> Option<String> {
    let script = at(command, cwd).replace('\\', "\\\\").replace('"', "\\\"");
    let tell = format!("tell application \"Terminal\"\nactivate\ndo script \"{script}\"\nend tell");
    cfg!(target_os = "macos").then(|| format!("osascript -e {}", install::quote(&tell)))
}

/// Everything missing for a swarm, each with the tool that needs it.
#[derive(Debug)]
pub(crate) struct Unmet(pub(crate) Vec<(&'static str, Requirement)>);

impl fmt::Display for Unmet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (n, (_, requirement)) in self.0.iter().enumerate() {
            let gap = if n == 0 { "" } else { "\n\n" };
            write!(f, "{gap}{requirement}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Unmet {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swarm_names_everything_missing_at_once_and_keeps_each_fix() {
        let run = Requirement {
            why: "Claude Code has no hooks.".into(),
            fix: Fix::Run("langspan install --hosts claude-code --apply".into()),
        };
        let kept = Requirement::of(run.clone().into());
        assert_eq!(kept, run);
        let other = Requirement::of("agy is not on PATH.".into());
        assert_eq!(other.fix, Fix::Person);
        assert_eq!(
            other.item("antigravity"),
            json!({"tool": "antigravity", "missing": "agy is not on PATH.", "after_yes": false})
        );
        assert_eq!(
            Unmet(vec![("claude-code", kept), ("antigravity", other)]).to_string(),
            "Claude Code has no hooks. Run `langspan install --hosts claude-code --apply`.\n\nagy is not on PATH."
        );
    }

    #[test]
    fn a_yes_covers_only_what_needs_neither_a_password_nor_the_person() {
        let item = |fix, key: &str| {
            let why = "Missing.".into();
            let item = Requirement { why, fix }.item("tool");
            item.get(key).cloned().unwrap_or_default()
        };
        let open = || Fix::Open("codex", "/a \"b\" $(c)".into());
        for (fix, yes) in [
            (Fix::Run("brew install tmux".into()), true),
            (Fix::Run("sudo apt install tmux".into()), false),
            (open(), false),
        ] {
            assert_eq!(item(fix, "after_yes"), yes);
        }
        assert_eq!(item(open(), "command"), "cd '/a \"b\" $(c)' && codex");
        if cfg!(target_os = "macos") {
            let opens = item(open(), "open").to_string();
            assert!(
                opens.contains("$(c)") && opens.contains("do script"),
                "{opens}"
            );
        }
    }
}
