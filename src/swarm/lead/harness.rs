use std::{ffi::OsString, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Harness {
    ClaudeCode,
    Codex,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Resume {
    Session(String),
    Latest,
}

const NOT_OFFERED: [(&[&str], &str); 3] = [
    (&["grok", "grok-build"], "Grok Build"),
    (&["antigravity", "agy"], "Antigravity"),
    (&["cursor", "cursor-agent"], "Cursor"),
];

const API_KEYS: [&str; 3] = ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "CODEX_API_KEY"];

impl Harness {
    pub(crate) const OFFERED: [Self; 2] = [Self::ClaudeCode, Self::Codex];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
        }
    }

    pub(crate) const fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    fn named(name: &str) -> Result<Self, Refusal> {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err(Refusal::Unnamed);
        }
        if let Some(harness) = Self::OFFERED
            .into_iter()
            .find(|h| name == h.id() || h.id().strip_suffix("-code") == Some(name.as_str()))
        {
            return Ok(harness);
        }
        match NOT_OFFERED
            .iter()
            .find(|(names, _)| names.contains(&name.as_str()))
        {
            Some((_, display)) => Err(Refusal::NotOffered(display)),
            None => Err(Refusal::Unknown(name)),
        }
    }

    pub(crate) const fn prompt_on_stdin(self) -> bool {
        matches!(self, Self::ClaudeCode)
    }

    pub(crate) fn args(self, prompt: &str, resume: Option<&Resume>) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        match self {
            Self::ClaudeCode => {
                args.extend(
                    ["-p", "--output-format", "stream-json", "--verbose"].map(OsString::from),
                );
                match resume {
                    Some(Resume::Session(id)) => args.extend(["--resume".into(), id.into()]),
                    Some(Resume::Latest) => args.push("--continue".into()),
                    None => {}
                }
            }
            Self::Codex => {
                args.extend(["exec", "--json"].map(OsString::from));
                match resume {
                    Some(Resume::Session(id)) => args.extend(["resume".into(), id.into()]),
                    Some(Resume::Latest) => args.extend(["resume", "--last"].map(OsString::from)),
                    None => {}
                }
                args.extend(["--".into(), prompt.into()]);
            }
        }
        args
    }
}

pub(crate) fn clean_env(command: &mut std::process::Command) {
    for key in API_KEYS {
        command.env_remove(key);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    Unnamed,
    Unknown(String),
    NotOffered(&'static str),
    NotConnected(Harness),
    NoneConnected,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unnamed => f.write_str("Name the tool: /lead claude-code or /lead codex."),
            Self::Unknown(name) => write!(
                f,
                "No tool is called {name:?}. The lead runs on claude-code or codex."
            ),
            Self::NotOffered(display) => write!(
                f,
                "{display} can't run the lead yet: LangSpan runs it headless only on Claude Code or Codex."
            ),
            Self::NotConnected(harness) => write!(
                f,
                "{} isn't connected. Connect it with `langspan install --hosts {}`, then try again.",
                harness.display_name(),
                harness.id()
            ),
            Self::NoneConnected => f.write_str(
                "Connect Claude Code or Codex to run the lead: `langspan install --hosts claude-code`.",
            ),
        }
    }
}

impl std::error::Error for Refusal {}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Input<'a> {
    Lead(&'a str),
    Switch(&'a str),
    Command,
}

pub(crate) fn route(line: &str) -> Input<'_> {
    let line = line.trim();
    if line.is_empty() {
        return Input::Command;
    }
    let Some(command) = line.strip_prefix('/') else {
        return Input::Lead(line);
    };
    match command.strip_prefix("lead") {
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => {
            Input::Switch(rest.trim())
        }
        _ => Input::Command,
    }
}

#[derive(Debug, Default)]
pub(crate) struct Lead {
    harness: Option<Harness>,
    session: Option<String>,
}

impl Lead {
    pub(crate) fn new(connected: &[&str]) -> Self {
        Self {
            harness: connected
                .iter()
                .find_map(|id| Harness::OFFERED.into_iter().find(|h| h.id() == *id)),
            session: None,
        }
    }

    pub(crate) fn harness(&self) -> Option<Harness> {
        self.harness
    }

    pub(crate) fn start(&self) -> Result<(Harness, Option<Resume>), Refusal> {
        let harness = self.harness.ok_or(Refusal::NoneConnected)?;
        Ok((harness, self.resume()))
    }

    pub(crate) fn resume(&self) -> Option<Resume> {
        self.session.clone().map(Resume::Session)
    }

    pub(crate) fn record(&mut self, session: Option<String>) {
        if session.is_some() {
            self.session = session;
        }
    }

    pub(crate) fn switch(&mut self, name: &str, connected: &[&str]) -> Result<Harness, Refusal> {
        let harness = Harness::named(name)?;
        if !connected.contains(&harness.id()) {
            return Err(Refusal::NotConnected(harness));
        }
        if self.harness != Some(harness) {
            self.harness = Some(harness);
            self.session = None;
        }
        Ok(harness)
    }
}
