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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    ClaudeCode,
    Codex,
    Cursor,
    Antigravity,
    /// The Hermes agent (ADR 0053). Not in `ALL`: its hooks are per
    /// profile, in YAML. The guide offers its own profile choice, and
    /// scripted installs and uninstalls name it explicitly with `--hosts hermes`.
    Hermes,
}

impl Vendor {
    /// Every supported host, in the order help text and checks list them.
    pub const ALL: [Self; 4] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::Antigravity,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => super::CLAUDE_CODE_SOURCE,
            Self::Codex => super::CODEX_SOURCE,
            Self::Cursor => super::CURSOR_SOURCE,
            Self::Antigravity => super::ANTIGRAVITY_SOURCE,
            Self::Hermes => super::HERMES_SOURCE,
        }
    }

    /// The host a command-line name stands for, refusing Gemini CLI's.
    pub fn named(name: &str) -> Result<Option<Self>, &'static str> {
        if is_gemini(name) {
            return Err(GEMINI_REMOVED);
        }
        Ok(Self::from_name(name))
    }

    /// The host a command-line name stands for.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .chain([Self::Hermes])
            .find(|vendor| vendor.name() == name)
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
