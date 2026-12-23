//! The hosts LangSpan installs hooks for, by name, and the shell quoting
//! their installed commands use.

/// What `hook gemini-cli` and `--hosts gemini-cli` say: Gemini CLI support
/// was removed (issue #246, ADR 0033), and with it the removal of what an
/// earlier install wrote.
pub const GEMINI_REMOVED: &str = "Gemini CLI support was removed (LangSpan supports its successor as `antigravity`); remove LangSpan's `langspan hook gemini-cli` hooks and `langspan` MCP server from ~/.gemini/settings.json and each project's .gemini/settings.json, and its section from ~/.gemini/GEMINI.md, by hand. Nothing was changed";

/// Whether `name` names Gemini CLI, whose support was removed.
pub fn is_gemini(name: &str) -> bool {
    matches!(name, "gemini-cli" | "gemini")
}

/// A host whose support was removed, which `uninstall` still cleans up after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retired {
    Cursor,
    Hermes,
}

impl Retired {
    pub const ALL: [Self; 2] = [Self::Cursor, Self::Hermes];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Cursor => langspan_core::CURSOR_HOST,
            Self::Hermes => langspan_core::HERMES_HOST,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|host| host.name() == name)
    }

    /// What naming the host for anything but removal says.
    pub const fn removed(self) -> &'static str {
        match self {
            Self::Cursor => {
                "Cursor support was removed; `langspan uninstall --hosts cursor --apply` takes LangSpan's old entries out of its settings."
            }
            Self::Hermes => {
                "Hermes support was removed; `langspan uninstall --hosts hermes --apply` takes LangSpan's old entries out of its settings."
            }
        }
    }

    /// What a hook an earlier version installed says when the host runs it.
    /// One from a project's settings names its `root`.
    pub fn old_hook(self, root: Option<&str>) -> String {
        match root {
            Some(root) if self == Self::Cursor => format!(
                "Cursor support was removed, so this project hook did nothing; `langspan hooks remove cursor --root {} --apply` takes it out.",
                quote(root)
            ),
            _ => self.removed().to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    ClaudeCode,
    Codex,
    Antigravity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hooks {
    Reliable,
    Native,
    PerProfile,
}

pub struct HostRow {
    pub id: &'static str,
    pub display_name: &'static str,
    pub hooks: Hooks,
}

const CLAUDE_CODE: HostRow = HostRow {
    id: super::CLAUDE_CODE_SOURCE,
    display_name: "Claude Code",
    hooks: Hooks::Reliable,
};
const CODEX: HostRow = HostRow {
    id: super::CODEX_SOURCE,
    display_name: "Codex",
    hooks: Hooks::Reliable,
};
const ANTIGRAVITY: HostRow = HostRow {
    id: super::ANTIGRAVITY_SOURCE,
    display_name: "Antigravity",
    hooks: Hooks::Native,
};
pub(crate) const GROK_BUILD: &str = "grok";

const GROK: HostRow = HostRow {
    id: GROK_BUILD,
    display_name: "Grok Build",
    hooks: Hooks::Native,
};

/// Every tool LangSpan names: one row per `Vendor`, then Grok Build, whose
/// native hooks install with `--hosts claude-code` (#1505).
pub const HOST_TABLE: [HostRow; 4] = [CLAUDE_CODE, CODEX, ANTIGRAVITY, GROK];

pub fn display_name(id: &str) -> Option<&'static str> {
    HOST_TABLE
        .iter()
        .find(|row| row.id == id)
        .map(|row| row.display_name)
}

pub(crate) const fn ids_with<const N: usize>(hooks: Hooks) -> [&'static str; N] {
    let mut out = [""; N];
    let mut matched = 0;
    let (mut rows, mut slots): (&[HostRow], &mut [&str]) = (&HOST_TABLE, &mut out);
    while let [row, rest @ ..] = rows {
        if row.hooks as u8 == hooks as u8 {
            matched += 1;
            slots = match slots {
                [slot, more @ ..] => {
                    *slot = row.id;
                    more
                }
                empty => empty,
            };
        }
        rows = rest;
    }
    assert!(matched == N && slots.is_empty());
    out
}

impl Vendor {
    pub const EVERY: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Antigravity];

    /// The hosts help text, checks and the guide list, in table order.
    pub const ALL: [Self; 3] = {
        let mut out = [Self::ClaudeCode; 3];
        let mut matched = 0;
        let (mut every, mut slots): (&[Self], &mut [Self]) = (&Self::EVERY, &mut out);
        while let [vendor, rest @ ..] = every {
            if !matches!(vendor.hooks(), Hooks::PerProfile) {
                matched += 1;
                slots = match slots {
                    [slot, more @ ..] => {
                        *slot = *vendor;
                        more
                    }
                    empty => empty,
                };
            }
            every = rest;
        }
        assert!(matched == 3 && slots.is_empty());
        out
    };

    const fn row(self) -> &'static HostRow {
        match self {
            Self::ClaudeCode => &CLAUDE_CODE,
            Self::Codex => &CODEX,
            Self::Antigravity => &ANTIGRAVITY,
        }
    }

    pub const fn name(self) -> &'static str {
        self.row().id
    }

    pub const fn display_name(self) -> &'static str {
        self.row().display_name
    }

    pub const fn hooks(self) -> Hooks {
        self.row().hooks
    }

    /// The host a command-line name stands for, refusing one whose support
    /// was removed.
    pub fn named(name: &str) -> Result<Option<Self>, &'static str> {
        if is_gemini(name) {
            return Err(GEMINI_REMOVED);
        }
        if let Some(retired) = Retired::from_name(name) {
            return Err(retired.removed());
        }
        Ok(Self::from_name(name))
    }

    /// The host a command-line name stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::EVERY.into_iter().find(|vendor| vendor.name() == name)
    }

    pub(crate) fn headless(self) -> bool {
        self == Self::ClaudeCode
            && std::env::var("CLAUDE_CODE_SESSION_ATTENDED").is_ok_and(|value| value == "0")
    }

    pub(crate) fn reports_resume(self, start: Option<&str>) -> bool {
        self == Self::ClaudeCode && start == Some("resume")
    }

    pub(crate) fn watcher_event(self) -> Option<&'static str> {
        (self == Self::ClaudeCode).then_some("UserPromptSubmit")
    }

    pub(crate) fn project_hooks_at_cwd_only(self) -> bool {
        self == Self::Antigravity
    }

    pub(crate) fn extra_project_root(self) -> Option<std::path::PathBuf> {
        (self == Self::ClaudeCode)
            .then(|| std::env::var_os("CLAUDE_PROJECT_DIR"))
            .flatten()
            .map(Into::into)
    }

    pub(crate) fn supports_swarm(self) -> bool {
        langspan_core::SWARM_HOSTS.contains(&self.name())
    }

    pub(crate) fn joins_swarm_at_first_prompt(self) -> bool {
        self == Self::Antigravity
    }

    pub(crate) fn joins_swarm_on_start(self) -> bool {
        self.supports_swarm() || self == Self::Antigravity
    }
}

pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}
