use crate::protocol::{Request, Response};
use langspan_core::{Command, ErrorCode, Outcome, StateSummary};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const DEFAULT_DEADLINE_MS: u64 = 200;
pub const DEADLINE_RANGE_MS: std::ops::RangeInclusive<u64> = 100..=5000;
const MAX_INPUT_BYTES: usize = 64 * 1024;
const UNAVAILABLE: &str = "◆ langspan  paused · run langspan to restart";

const BUSY: &str = "◆ langspan  starting or busy · wait a moment";

const NOT_HERE: &str = "◆ langspan  not active here";

pub enum Answer {
    Summary(StateSummary),
    NoCounts,
    NotHere,
    Busy,
    Unavailable,
}

pub fn summary_text(summary: &StateSummary, width: Option<usize>) -> String {
    let attention = match summary.waiting {
        0 => "all clear".into(),
        n => format!("{n} waiting"),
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
            Self::Summary(summary) => summary_text(summary, width),
            Self::NoCounts => "langspan · status unavailable".into(),
            Self::NotHere => NOT_HERE.into(),
            Self::Busy => BUSY.into(),
            Self::Unavailable => UNAVAILABLE.into(),
        }
    }

    pub fn json(&self) -> Value {
        let summary = match self {
            Self::Summary(summary) => Some(summary),
            Self::NoCounts | Self::NotHere | Self::Busy | Self::Unavailable => None,
        };
        json!({
            "coordinator": match self {
                Self::Unavailable => "unavailable",
                Self::Busy => "busy",
                _ => "running",
            },
            "summary": summary,
        })
    }
}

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

pub fn ask(state_dir: &Path, dir: &Path, from_ms: u64, deadline: Instant) -> Answer {
    let command = Command::StateSummary {
        root: Some(resolved_root(&dir.to_string_lossy())),
        from_ms,
    };
    let request = Request::new("read", command);
    let answer = crate::ipc::client::call_until(state_dir, &request, deadline);
    match answer.map(|response| response.outcome) {
        Ok(Outcome::StateSummary { summary, .. }) => Answer::Summary(summary),
        Ok(Outcome::Error { code, .. }) if code == ErrorCode::UnknownWorkspace.as_str() => {
            Answer::NotHere
        }
        Ok(_) | Err(crate::ipc::client::ClientError::Refused(_)) => Answer::NoCounts,
        Err(_) if matches!(crate::ipc::client::running(state_dir), Ok(true)) => Answer::Busy,
        Err(_) => Answer::Unavailable,
    }
}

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

pub(crate) fn resolved_root(root: &str) -> String {
    let given = Path::new(root);
    let path = (root.len() <= 4096)
        .then(|| std::fs::canonicalize(given).or_else(|_| std::path::absolute(given)))
        .and_then(Result::ok);
    path.map_or_else(|| root.to_owned(), |path| path.to_string_lossy().into())
}

pub fn run(state_dir: &Path, root: Option<PathBuf>, budget: Duration, started: Instant) -> Answer {
    let deadline = started + budget;
    let Some(dir) = directory(root, deadline) else {
        return Answer::Unavailable;
    };
    let now = crate::store::wall_now_ms();
    let from_ms = crate::store::midnight_now_ms(now);
    ask(state_dir, &dir, from_ms, deadline)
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
        assert!(answer.json()["summary"].is_null());
    }
}
