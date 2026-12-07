//! The hosts LangSpan installs hooks for, by name, and the shell quoting
//! their installed commands use.

/// What a refused Gemini CLI install says.
pub(crate) const GEMINI_REMOVED: &str = "Gemini CLI support was removed: Google replaced Gemini CLI with the Antigravity CLI, which LangSpan supports as `antigravity`. `langspan uninstall --hosts gemini-cli --apply` and `langspan hooks remove gemini-cli --root DIR --apply` remove an earlier install. Nothing was changed";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    ClaudeCode,
    Codex,
    Cursor,
    /// Gemini CLI, no longer supported (issue #246, ADR 0033). For one
    /// release LangSpan still recognizes what an earlier install wrote, so
    /// `uninstall`, `hooks remove` and `doctor` can deal with it; nothing
    /// installs it, and `langspan hook gemini-cli` does nothing.
    Gemini,
    Antigravity,
    /// The Hermes agent (ADR 0053). Not in `ALL`: its hooks are per
    /// profile, in YAML. The guide offers its own profile choice, and
    /// scripted installs and uninstalls name it explicitly with `--hosts hermes`.
    Hermes,
}

impl Vendor {
    /// Every supported host, in the order help text and checks list them.
    /// Gemini CLI is not one of them: see `Vendor::Gemini`.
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
            Self::Gemini => "gemini-cli",
            Self::Antigravity => super::ANTIGRAVITY_SOURCE,
            Self::Hermes => super::HERMES_SOURCE,
        }
    }

    /// The host a command-line name stands for, Gemini CLI's included so
    /// that removing it works; `gemini` also names it.
    pub fn from_name(name: &str) -> Option<Self> {
        if name == "gemini" {
            return Some(Self::Gemini);
        }
        Self::ALL
            .into_iter()
            .chain([Self::Gemini, Self::Hermes])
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

    /// Whether the host is no longer supported: only removal works for it.
    pub fn removed(self) -> bool {
        self == Self::Gemini
    }
}

pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}
