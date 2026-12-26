use serde::{Deserialize, Serialize};

use crate::validate::{known_session, normalized_paths};
use crate::{
    Command, CoreError, Decision, Event, NOTE_BYTES, Outcome, Stamp, State, error,
    validate_known_workspace, validate_request_id,
};

pub const DECISION_LINES: usize = 4;
pub const DECISION_LINE_BYTES: usize = 200;
pub const DECISION_PATHS: usize = 8;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ReversalKind {
    Keep,
    Avoid,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StandingDecision {
    pub decision_id: String,
    pub workspace_id: String,
    pub author: Option<String>,
    pub text: String,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Reversal {
    pub decision_id: String,
    pub path: String,
    pub kind: ReversalKind,
    pub text: String,
    pub line: u32,
}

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedDecision {
    #[serde(flatten)]
    pub decision: StandingDecision,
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

#[allow(clippy::ptr_arg)]
pub(crate) fn forget_decision(state: &mut State, workspace_id: &String, id: &String) -> bool {
    state.decisions.get_mut(workspace_id).is_some_and(|held| {
        let before = held.len();
        held.retain(|kept| kept.decision.decision_id != *id);
        held.len() != before
    })
}
