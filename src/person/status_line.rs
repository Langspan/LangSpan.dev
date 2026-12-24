//! `langspan statusline`: one line for the person (roadmap H2), run by
//! Claude Code's `statusLine` setting after each message, or by a shell
//! prompt or terminal multiplexer with `--root DIR`.
//!
//! It asks the running coordinator within its deadline and prints the
//! answer. It never starts the coordinator, never touches the network, and
//! writes nothing: when the coordinator is not running, or runs but does not
//! answer in time, it prints a line that says which and exits 0. Nothing it
//! prints reaches the model, and it shows counts, never paths.

use crate::protocol::{Request, Response};
use langspan_core::{Command, Outcome, StateSummary, StatusLine};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The default time the whole command may take.
pub const DEFAULT_DEADLINE_MS: u64 = 200;
/// The deadline's allowed range, as for other coordinator calls.
pub const DEADLINE_RANGE_MS: std::ops::RangeInclusive<u64> = 100..=5000;
/// The most status-line input read from the host.
const MAX_INPUT_BYTES: usize = 64 * 1024;
/// What is printed when the coordinator cannot answer.
const UNAVAILABLE: &str = "◆ langspan  paused · run langspan to restart";

const BUSY: &str = "◆ langspan  starting or busy · wait a moment";

/// The answer: the line, or that the coordinator could not give one.
pub enum Answer {
    Summary(StateSummary, Option<StatusLine>),
    NoCounts(&'static str),
    Busy,
    Unavailable,
}

pub fn summary_text(summary: &StateSummary, width: Option<usize>) -> String {
    let attention = match (summary.needs_human, summary.waiting) {
        (0, 0) => "all clear".into(),
        (0, n) => format!("{n} waiting"),
        (1, _) => "1 needs you".into(),
        (n, _) => format!("{n} need you"),
    };
    let base = format!("◆ langspan  {} working · {attention}", summary.active);
    let full = match summary.refusals_today {
        0 => return base,
        1 => format!("{base} · 1 refusal today"),
        n => format!("{base} · {n} refusals today"),
    };
    if width.is_none_or(|w| full.chars().count() <= w) {
        full
    } else {
        base
    }
}

impl Answer {
    pub fn text(&self) -> String {
        self.text_at(None)
    }

    pub fn text_at(&self, width: Option<usize>) -> String {
        match self {
            Self::Summary(summary, _) => summary_text(summary, width),
            Self::NoCounts(message) => (*message).into(),
            Self::Busy => BUSY.into(),
            Self::Unavailable => UNAVAILABLE.into(),
        }
    }

    pub fn json(&self) -> Value {
        let (line, summary) = match self {
            Self::Summary(summary, line) => (line.as_ref(), Some(summary)),
            Self::NoCounts(_) | Self::Busy | Self::Unavailable => (None, None),
        };
        json!({
            "workspace_id": line.and_then(|l|l.workspace_id.as_ref()),
            "sessions_here": line.map(|l|l.sessions_here),
            "refusals_today": line.map(|l|l.refusals_today),
            "coordinator": match self {
                Self::Unavailable => "unavailable",
                Self::Busy => "busy",
                _ => "running",
            },
            "summary": summary,
        })
    }
}

/// The directory the line is for: `--root`, else the host's `cwd` from its
/// status-line input on stdin (Claude Code sends `workspace.current_dir`
/// and `cwd`), else the current directory. Stdin is read only when it is not
/// a terminal and `--root` is absent, and never past the deadline.
pub fn directory(root: Option<PathBuf>, deadline: Instant) -> Option<PathBuf> {
    if let Some(root) = root {
        return Some(root);
    }
    let stdin = std::io::stdin();
    if !stdin.is_terminal()
        && let Ok(bytes) = crate::fs::input::read_stdin_until(deadline)
        && bytes.len() <= MAX_INPUT_BYTES
        && let Some(cwd) = input_directory(&bytes)
    {
        return Some(cwd);
    }
    std::env::current_dir().ok()
}

/// The working directory named in a host's status-line input, if any.
pub fn input_directory(bytes: &[u8]) -> Option<PathBuf> {
    let input: Value = serde_json::from_slice(bytes).ok()?;
    let named = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty() && text.len() <= 4096)
            .map(PathBuf::from)
    };
    named(input.pointer("/workspace/current_dir")).or_else(|| named(input.get("cwd")))
}

/// Ask the coordinator for the line of `dir`, counting refusals from
/// `from_ms` (wall clock).
pub fn ask(state_dir: &Path, dir: &Path, from_ms: u64, deadline: Instant) -> Answer {
    ask_for_output(state_dir, dir, from_ms, deadline, true)
}

pub(crate) fn ask_for_output(
    state_dir: &Path,
    dir: &Path,
    from_ms: u64,
    deadline: Instant,
    legacy_counts: bool,
) -> Answer {
    let root = resolved_root(&dir.to_string_lossy());
    let call = |command| {
        crate::ipc::client::call_until(state_dir, &Request::new("read", command), deadline)
            .map(|r| r.outcome)
    };
    let without_counts = |outcome| match outcome {
        Outcome::Error { code, .. } if code == "unknown_workspace" => {
            Answer::NoCounts("langspan · not set up here")
        }
        _ => Answer::NoCounts("langspan · status unavailable"),
    };
    let summary = match call(Command::StateSummary {
        root: Some(root.clone()),
        from_ms,
    }) {
        Ok(Outcome::StateSummary { summary, .. }) => summary,
        Ok(other) => return without_counts(other),
        Err(crate::ipc::client::ClientError::Refused(_)) => {
            return Answer::NoCounts("langspan · status unavailable");
        }
        Err(_) if matches!(crate::ipc::client::running(state_dir), Ok(true)) => {
            return Answer::Busy;
        }
        Err(_) => return Answer::Unavailable,
    };
    let line = legacy_counts.then(|| call(Command::StatusLine { root, from_ms }));
    match line {
        Some(Ok(Outcome::StatusLine { line })) => Answer::Summary(summary, Some(line)),
        _ => Answer::Summary(summary, None),
    }
}

/// A `status --json` answer with the counts of every workspace.
pub fn status_json(state: &Path, response: &Response) -> Result<String, crate::Error> {
    #[derive(Serialize)]
    struct Status<'a> {
        #[serde(flatten)]
        response: &'a Response,
        summary: StateSummary,
    }
    let asked = Command::StateSummary {
        root: None,
        from_ms: crate::store::midnight_now_ms(crate::store::wall_now_ms()),
    };
    match crate::ipc::client::call(state, &Request::new("read", asked))?.outcome {
        Outcome::StateSummary { summary, .. } => {
            Ok(serde_json::to_string(&Status { response, summary })?)
        }
        other => Err(format!("state summary request failed: {other:?}").into()),
    }
}

/// The status-line query for `root` resolved as workspace roots are stored
/// (links followed), so a folder reached through a link still matches. A
/// root that cannot be resolved (gone, or over 4096 bytes) is made absolute
/// or kept as given. The daemon applies it to every client's query.
pub(crate) fn resolved(root: &str, from_ms: u64) -> Command {
    Command::StatusLine {
        root: resolved_root(root),
        from_ms,
    }
}

pub(crate) fn resolved_root(root: &str) -> String {
    let given = Path::new(root);
    let path = (root.len() <= 4096)
        .then(|| std::fs::canonicalize(given).or_else(|_| std::path::absolute(given)))
        .and_then(Result::ok);
    path.map_or_else(|| root.to_owned(), |path| path.to_string_lossy().into())
}

/// The whole command: the answer within `budget` of `started`.
pub fn run(state_dir: &Path, root: Option<PathBuf>, budget: Duration, started: Instant) -> Answer {
    run_for_output(state_dir, root, budget, started, true)
}

pub fn run_for_output(
    state_dir: &Path,
    root: Option<PathBuf>,
    budget: Duration,
    started: Instant,
    legacy_counts: bool,
) -> Answer {
    let deadline = started + budget;
    let Some(dir) = directory(root, deadline) else {
        return Answer::Unavailable;
    };
    let now = crate::store::wall_now_ms();
    let from_ms = crate::store::midnight_now_ms(now);
    ask_for_output(state_dir, &dir, from_ms, deadline, legacy_counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_input_directory_prefers_the_workspace_then_cwd() {
        let both = br#"{"cwd":"/a","workspace":{"current_dir":"/b"}}"#;
        assert_eq!(input_directory(both), Some(PathBuf::from("/b")));
        assert_eq!(
            input_directory(br#"{"cwd":"/a"}"#),
            Some(PathBuf::from("/a"))
        );
        for none in [&b"{}"[..], b"not json", br#"{"cwd":""}"#, br#"{"cwd":7}"#] {
            assert_eq!(input_directory(none), None);
        }
    }

    #[test]
    fn the_unavailable_answer_has_no_counts() {
        let answer = Answer::Unavailable;
        assert_eq!(answer.text(), UNAVAILABLE);
        assert_eq!(answer.json()["coordinator"], "unavailable");
        assert!(answer.json()["sessions_here"].is_null());
    }
}
