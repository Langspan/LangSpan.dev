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
    Hermes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hooks {
    Reliable,
    Native,
    PerProfile,
}

pub struct HostRow {
    vendor: Option<Vendor>,
    pub id: &'static str,
    pub display_name: &'static str,
    pub hooks: Hooks,
}

const fn row(
    vendor: Option<Vendor>,
    id: &'static str,
    display_name: &'static str,
    hooks: Hooks,
) -> HostRow {
    HostRow {
        vendor,
        id,
        display_name,
        hooks,
    }
}

/// Every tool LangSpan names: one row per `Vendor`, then Grok Build, whose
/// native hooks install with `--hosts claude-code` (#1505). Hermes hooks are
/// per profile (ADR 0053), so it stays out of `Vendor::ALL`.
pub const HOST_TABLE: [HostRow; 6] = [
    row(
        Some(Vendor::ClaudeCode),
        super::CLAUDE_CODE_SOURCE,
        "Claude Code",
        Hooks::Reliable,
    ),
    row(
        Some(Vendor::Codex),
        super::CODEX_SOURCE,
        "Codex",
        Hooks::Reliable,
    ),
    row(
        Some(Vendor::Cursor),
        super::CURSOR_SOURCE,
        "Cursor",
        Hooks::Native,
    ),
    row(
        Some(Vendor::Antigravity),
        super::ANTIGRAVITY_SOURCE,
        "Antigravity",
        Hooks::Native,
    ),
    row(
        Some(Vendor::Hermes),
        super::HERMES_SOURCE,
        "Hermes",
        Hooks::PerProfile,
    ),
    row(None, "grok", "Grok Build", Hooks::Native),
];

pub fn display_name(id: &str) -> Option<&'static str> {
    HOST_TABLE
        .iter()
        .find(|row| row.id == id)
        .map(|row| row.display_name)
}

pub(crate) const fn ids_with<const N: usize>(hooks: Hooks) -> [&'static str; N] {
    let mut out = [""; N];
    let (mut rows, mut slots): (&[HostRow], &mut [&str]) = (&HOST_TABLE, &mut out);
    while let [row, rest @ ..] = rows {
        if row.hooks as u8 == hooks as u8 {
            let taken = slots;
            let [slot, more @ ..] = taken else {
                panic!("more hosts than slots");
            };
            *slot = row.id;
            slots = more;
        }
        rows = rest;
    }
    assert!(slots.is_empty());
    out
}

impl Vendor {
    pub const EVERY: [Self; 5] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::Antigravity,
        Self::Hermes,
    ];

    /// The hosts help text, checks and the guide list, in table order.
    pub const ALL: [Self; 4] = {
        let mut out = [Self::ClaudeCode; 4];
        let (mut every, mut slots): (&[Self], &mut [Self]) = (&Self::EVERY, &mut out);
        while let [vendor, rest @ ..] = every {
            if !matches!(vendor.hooks(), Hooks::PerProfile) {
                let taken = slots;
                let [slot, more @ ..] = taken else {
                    panic!("more hosts than slots");
                };
                *slot = *vendor;
                slots = more;
            }
            every = rest;
        }
        assert!(slots.is_empty());
        out
    };

    const fn row(self) -> &'static HostRow {
        let mut rows: &[HostRow] = &HOST_TABLE;
        while let [row, rest @ ..] = rows {
            if matches!(row.vendor, Some(vendor) if vendor as u8 == self as u8) {
                return row;
            }
            rows = rest;
        }
        panic!("every vendor has a host table row");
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

    /// The host a command-line name stands for, refusing Gemini CLI's.
    pub fn named(name: &str) -> Result<Option<Self>, &'static str> {
        if is_gemini(name) {
            return Err(GEMINI_REMOVED);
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
