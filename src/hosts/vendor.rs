pub(crate) const FOLDERS: &str = "folders";
pub(crate) const CODEX_FOLDERS: &str = "codex-folders";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    ClaudeCode,
    Codex,
    Antigravity,
}

pub struct HostRow {
    pub id: &'static str,
    pub display_name: &'static str,
}

const CLAUDE_CODE: HostRow = HostRow {
    id: super::CLAUDE_CODE_SOURCE,
    display_name: "Claude Code",
};
const CODEX: HostRow = HostRow {
    id: super::CODEX_SOURCE,
    display_name: "Codex",
};
const ANTIGRAVITY: HostRow = HostRow {
    id: super::ANTIGRAVITY_SOURCE,
    display_name: "Antigravity",
};
pub(crate) const GROK_BUILD: &str = "grok";

const GROK: HostRow = HostRow {
    id: GROK_BUILD,
    display_name: "Grok Build",
};

pub const HOST_TABLE: [HostRow; 4] = [CLAUDE_CODE, CODEX, ANTIGRAVITY, GROK];

pub fn display_name(id: &str) -> Option<&'static str> {
    HOST_TABLE
        .iter()
        .find(|row| row.id == id)
        .map(|row| row.display_name)
}

impl Vendor {
    pub const ALL: [Self; 3] = [Self::ClaudeCode, Self::Codex, Self::Antigravity];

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

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|vendor| vendor.name() == name)
    }

    pub(crate) fn of_source(source: &str) -> Option<Self> {
        match source {
            GROK_BUILD => Some(Self::ClaudeCode),
            name => Self::from_name(name),
        }
    }

    pub(crate) fn headless(self) -> bool {
        self == Self::ClaudeCode
            && std::env::var("CLAUDE_CODE_SESSION_ATTENDED").is_ok_and(|value| value == "0")
    }

    pub(crate) fn reports_resume(self, start: Option<&str>) -> bool {
        self == Self::ClaudeCode && start == Some("resume")
    }

    pub(crate) fn announces_folder(self) -> bool {
        self == Self::ClaudeCode
    }
}

pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

pub(crate) fn word(word: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c);
    match !word.is_empty() && !word.starts_with('=') && word.chars().all(is_plain) {
        true => word.to_owned(),
        false => quote(word),
    }
}

#[test]
fn a_leading_equals_is_quoted_for_zsh() {
    assert_eq!(word("=notes.txt"), "'=notes.txt'");
    assert_eq!(word("=ls"), "'=ls'");
    assert_eq!(word("a=b"), "a=b");
}
