//! Standing decisions (roadmap B11, issue #30): a recorded line that must
//! stay (`keep`) or must not come back (`avoid`) in the files it names, so
//! that a later write which would undo the decision can be held once.
//!
//! These are the rules alone: what a decision may hold, and which of its
//! lines one write reverses. Every input is given by the caller; nothing
//! here reads a file, a clock or the store. A line is compared by its
//! bytes without its line terminator, as the line journal compares them
//! with the terminator included, so a last line that gains a newline is
//! the same decision line here. Repository text and the decision's own
//! text are data, never instructions: the holder quotes them as such.

use serde::{Deserialize, Serialize};

use crate::validate::{known_session, normalized_paths};
use crate::{
    Command, CoreError, Decision, Event, NOTE_BYTES, Outcome, Stamp, State, error,
    validate_known_workspace, validate_request_id,
};

/// `keep` lines, and `avoid` lines, one decision holds, at most each.
pub const DECISION_LINES: usize = 4;
/// Bytes of one `keep` or `avoid` line, at most.
pub const DECISION_LINE_BYTES: usize = 200;
/// Files one decision names, at most.
pub const DECISION_PATHS: usize = 8;

/// A line a write must not remove, or must not add.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ReversalKind {
    /// The write removes a `keep` line.
    Keep,
    /// The write adds an `avoid` line.
    Avoid,
}

/// A recorded decision about the lines of up to eight files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StandingDecision {
    pub decision_id: String,
    pub workspace_id: String,
    /// The session that recorded it, when one did.
    pub author: Option<String>,
    /// One line, at most `NOTE_BYTES`. Told to a session whose write
    /// reverses the decision, as data.
    pub text: String,
    /// The files it holds, sorted and at least one.
    pub paths: Vec<String>,
    /// Literal lines that must stay, at most `DECISION_LINES`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    /// Literal lines that must not come back, at most `DECISION_LINES`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
}

/// One line of a decision that a write reverses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Reversal {
    pub decision_id: String,
    pub path: String,
    pub kind: ReversalKind,
    /// The decision's line, as recorded.
    pub text: String,
    /// One-based: the first added copy in the new version for `avoid`, the
    /// first removed copy in the version before the write for `keep`.
    pub line: u32,
}

/// Whether `decision` is one a store may hold: a request ID, one line of
/// text of 1 to `NOTE_BYTES`, one to `DECISION_PATHS` sorted files, and at
/// least one line to keep or avoid, at most `DECISION_LINES` of each, each
/// of 1 to `DECISION_LINE_BYTES` with something other than whitespace in
/// it, once, with no line break or control character other than a tab.
pub fn validate_standing_decision(decision: &StandingDecision) -> Result<(), CoreError> {
    let invalid = |msg| error("invalid_decision", msg);
    validate_request_id(&decision.decision_id)?;
    if decision.text.trim().is_empty()
        || decision.text.len() > NOTE_BYTES
        || decision.text.chars().any(char::is_control)
    {
        return Err(invalid("A decision's text is one line of 1 to 400 bytes"));
    }
    if decision.paths.is_empty()
        || decision.paths.len() > DECISION_PATHS
        || !decision.paths.is_sorted_by(|a, b| a < b)
    {
        return Err(invalid("A decision names 1 to 8 files, sorted, each once"));
    }
    if decision.keep.is_empty() && decision.avoid.is_empty() {
        return Err(invalid(
            "A decision keeps a line (--keep) or avoids one (--avoid)",
        ));
    }
    for lines in [&decision.keep, &decision.avoid] {
        if lines.len() > DECISION_LINES {
            return Err(invalid(
                "A decision keeps at most 4 lines and avoids at most 4",
            ));
        }
        for (at, line) in lines.iter().enumerate() {
            if line.trim().is_empty()
                || line.len() > DECISION_LINE_BYTES
                || line.chars().any(|c| c.is_control() && c != '\t')
                || lines.iter().take(at).any(|earlier| earlier == line)
            {
                return Err(invalid(
                    "A kept or avoided line is 1 to 200 bytes with some text in it, once, on one line",
                ));
            }
        }
    }
    if decision
        .keep
        .iter()
        .any(|line| decision.avoid.contains(line))
    {
        return Err(invalid("A line cannot be both kept and avoided"));
    }
    Ok(())
}

/// One-based line numbers of `content` matching `wanted` (without `\n` or `\r\n`).
fn line_numbers(content: &str, wanted: &str) -> Vec<u32> {
    content
        .split_inclusive('\n')
        .enumerate()
        .filter_map(|(index, line)| {
            let line = line.strip_suffix('\n').unwrap_or(line);
            let line = line.strip_suffix('\r').unwrap_or(line);
            (line == wanted).then(|| u32::try_from(index + 1).unwrap_or(0))
        })
        .collect()
}

/// The lines of `decision` that a write of `path` reverses, `before` being
/// the file as it is (`None`: it does not exist yet) and `after` what the
/// write leaves. An `avoid` line is reversed when `after` holds more copies
/// of it than `before`; a `keep` line when it holds fewer. A path the
/// decision does not name is never reversed. In the order the decision
/// lists its lines, `keep` first.
pub fn reversals(
    decision: &StandingDecision,
    path: &str,
    before: Option<&str>,
    after: &str,
) -> Vec<Reversal> {
    if !decision.paths.iter().any(|p| p == path) {
        return Vec::new();
    }
    let before = before.unwrap_or("");
    let mut out = Vec::new();
    for (kind, lines) in [
        (ReversalKind::Keep, &decision.keep),
        (ReversalKind::Avoid, &decision.avoid),
    ] {
        for line in lines {
            let (was, now) = (line_numbers(before, line), line_numbers(after, line));
            let at = match kind {
                ReversalKind::Keep if now.len() < was.len() => was.get(now.len()).copied(),
                ReversalKind::Avoid if now.len() > was.len() => now.get(was.len()).copied(),
                _ => continue,
            };
            out.push(Reversal {
                decision_id: decision.decision_id.clone(),
                path: path.to_owned(),
                kind,
                text: line.clone(),
                line: at.unwrap_or(0),
            });
        }
    }
    out
}

/// A held decision and when it was recorded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedDecision {
    #[serde(flatten)]
    pub decision: StandingDecision,
    /// The coordinator's clock when it was recorded.
    pub recorded_ms: u64,
}

#[allow(clippy::too_many_arguments, clippy::ptr_arg)]
pub(crate) fn decide_decide(
    state: &State,
    workspace_id: &String,
    (author, source): (&Option<String>, &Option<String>),
    (text, paths, keep, avoid): (&str, &[String], &[String], &[String]),
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    crate::messages::someone_asks(author, source)?;
    if let Some(author) = author {
        known_session(state, author)?;
    }
    let decision = StandingDecision {
        decision_id: request_id.into(),
        workspace_id: workspace_id.into(),
        author: author.clone(),
        text: text.into(),
        paths: normalized_paths(paths)?,
        keep: keep.to_vec(),
        avoid: avoid.to_vec(),
    };
    validate_standing_decision(&decision)?;
    Ok(Decision {
        events: vec![Event::Decided {
            decision: decision.clone(),
            at: Stamp {
                at_ms: now_ms,
                generation: state.generation,
            },
        }],
        outcome: Outcome::Decided {
            decision: RecordedDecision {
                decision,
                recorded_ms: now_ms,
            },
        },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_decisions(state: &State, asked: &Command) -> Result<Decision, CoreError> {
    let Command::Decisions {
        workspace_id,
        paths,
        after,
    } = asked
    else {
        return Err(error("invalid_command", "Not a question about decisions"));
    };
    validate_known_workspace(state, workspace_id)?;
    let held = state.decisions.get(workspace_id);
    let held = held.map(Vec::as_slice).unwrap_or_default();
    let start = match after {
        None => 0,
        Some(after) => held
            .iter()
            .position(|kept| &kept.decision.decision_id == after)
            .map(|at| at + 1)
            .ok_or_else(|| {
                error(
                    "invalid_cursor",
                    "The decision to go on after is no longer held; start again without `after`",
                )
            })?,
    };
    let about = |kept: &&RecordedDecision| {
        paths.is_empty() || kept.decision.paths.iter().any(|path| paths.contains(path))
    };
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Decisions {
            decisions: held.iter().skip(start).filter(about).cloned().collect(),
            next: None,
        },
    })
}

pub(crate) fn apply_decided(
    state: &mut State,
    decision: &StandingDecision,
    at: &Stamp,
) -> Result<(), CoreError> {
    validate_standing_decision(decision)?;
    validate_known_workspace(state, &decision.workspace_id)?;
    let held = state
        .decisions
        .entry(decision.workspace_id.clone())
        .or_default();
    held.retain(|kept| kept.decision.decision_id != decision.decision_id);
    held.insert(
        0,
        RecordedDecision {
            decision: decision.clone(),
            recorded_ms: at.at_ms,
        },
    );
    Ok(())
}

/// Drop decision `id`; whether one was held.
#[allow(clippy::ptr_arg)]
pub(crate) fn forget_decision(state: &mut State, workspace_id: &String, id: &String) -> bool {
    state.decisions.get_mut(workspace_id).is_some_and(|held| {
        let before = held.len();
        held.retain(|kept| kept.decision.decision_id != *id);
        held.len() != before
    })
}
