//! Token counts a hook read from its host's transcript (issue #92,
//! [ADR 0019](../../../docs/adr/0019-person-facing-surfaces-and-usage-accounting.md)):
//! `record_usage` records one turn's as `usage_recorded`. Counts and a model
//! name only; no text of the transcript reaches the core.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    ClockAnchor, Command, CoreError, Decision, Event, Outcome, Recap, RecordedEvent, State, error,
    host_kind, known_session, today::Placement,
};

/// The most rows `langspan usage` answers with; the rest are counted.
pub const USAGE_ROWS: usize = 200;
/// The most `usage_recorded` events one answer reads, newest first.
pub const USAGE_EVENTS: usize = 100_000;

/// The longest model name kept, in bytes.
const MAX_MODEL_BYTES: usize = 100;

/// One turn's token counts, summed over its assistant messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenCounts {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
}

impl TokenCounts {
    /// The sum of both, each count saturating.
    pub fn plus(self, other: Self) -> Self {
        Self {
            input: self.input.saturating_add(other.input),
            output: self.output.saturating_add(other.output),
            cache_write: self.cache_write.saturating_add(other.cache_write),
            cache_read: self.cache_read.saturating_add(other.cache_read),
        }
    }
}

/// A model name as a host writes it (`claude-opus-5-5`): 1 to
/// `MAX_MODEL_BYTES` ASCII letters, digits and `.-_:/@[]`.
pub fn validate_model(model: &str) -> Result<(), CoreError> {
    if model.is_empty()
        || model.len() > MAX_MODEL_BYTES
        || !model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_:/@[]".contains(&byte))
    {
        return Err(error(
            "invalid_model",
            "A model name is 1 to 100 ASCII letters, digits or .-_:/@[]; send none when the transcript names no usable one",
        ));
    }
    Ok(())
}

pub(crate) fn decide_record_usage(
    state: &State,
    command: &Command,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let Command::RecordUsage {
        session_id,
        model,
        tokens,
    } = command
    else {
        return Err(error("internal", "record_usage was routed another command"));
    };
    let (model, tokens) = (model.as_deref(), *tokens);
    let session = known_session(state, session_id)?;
    if let Some(model) = model {
        validate_model(model)?;
    }
    Ok(Decision {
        events: vec![Event::UsageRecorded {
            session_id: session_id.clone(),
            workspace_id: session.workspace_id.clone(),
            model: model.map(str::to_owned),
            tokens,
            at_ms: now_ms,
            generation: state.generation,
        }],
        outcome: Outcome::UsageRecorded {
            session_id: session_id.clone(),
        },
    })
}

/// One session's tokens with one model, summed over its recorded turns.
/// Only a response carries it, so it ignores a field it does not know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRow {
    pub session_id: String,
    /// The host kind the session ID names (`claude-code`, or `other`).
    pub host: String,
    pub model: Option<String>,
    pub tokens: TokenCounts,
    pub turns: u64,
}

/// What `langspan usage` answers: rows by session and model, in session
/// order, at most `USAGE_ROWS` of them, and the sum of every row. Only a
/// response carries it, so it ignores a field it does not know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub rows: Vec<UsageRow>,
    /// Rows past `USAGE_ROWS`, left out of `rows` but in `tokens`.
    pub omitted_rows: u64,
    pub tokens: TokenCounts,
    pub turns: u64,
    /// Turns left out because their time is unknown (a build before the
    /// clock anchor) while a start was asked for.
    pub undated_turns: u64,
    /// Older turns exist that the bounded read did not reach.
    pub older_unread: bool,
}

/// One session's recorded tokens as a recap shows them: the sum over its
/// models, and the model that answered most turns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUsage {
    pub model: Option<String>,
    pub tokens: TokenCounts,
    pub turns: u64,
}

impl Recap {
    /// Give each session of the recap its row of `totals`; a session with
    /// none keeps `usage` absent.
    pub fn attach_usage(&mut self, totals: &UsageTotals) {
        for session in &mut self.sessions {
            let mut found: Option<SessionUsage> = None;
            let mut best = 0;
            let own = totals
                .rows
                .iter()
                .filter(|row| row.session_id == session.session_id);
            for row in own {
                let usage = found.get_or_insert(SessionUsage {
                    model: None,
                    tokens: TokenCounts::default(),
                    turns: 0,
                });
                usage.tokens = usage.tokens.plus(row.tokens);
                usage.turns += row.turns;
                if row.turns > best {
                    best = row.turns;
                    usage.model = row.model.clone();
                }
            }
            session.usage = found;
        }
    }
}

/// The events `usage_totals` reads: the newest `usage_recorded` events and
/// the generation markers among them, oldest first, with the anchor of the
/// first one's generation.
pub struct UsageQuery<'a> {
    pub workspace_id: Option<&'a str>,
    /// Wall clock, Unix milliseconds: turns recorded before it are left out.
    pub from_ms: Option<u64>,
    pub events: &'a [RecordedEvent],
    pub anchor: Option<ClockAnchor>,
    pub older_unread: bool,
}

/// Sum the recorded turns of `query` per session and model.
pub fn usage_totals(query: &UsageQuery<'_>) -> UsageTotals {
    let mut placement = Placement::new(query.anchor);
    let mut totals = UsageTotals {
        older_unread: query.older_unread,
        ..UsageTotals::default()
    };
    let mut rows: BTreeMap<(&str, Option<&str>), (TokenCounts, u64)> = BTreeMap::new();
    for recorded in query.events {
        placement.place(&recorded.event);
        let Event::UsageRecorded {
            session_id,
            workspace_id,
            model,
            tokens,
            at_ms,
            generation,
            ..
        } = &recorded.event
        else {
            continue;
        };
        if query.workspace_id.is_some_and(|id| id != workspace_id) {
            continue;
        }
        if let Some(from_ms) = query.from_ms {
            match placement.wall_of(*at_ms, *generation) {
                Some(wall) if wall >= from_ms => {}
                Some(_) => continue,
                None => {
                    totals.undated_turns += 1;
                    continue;
                }
            }
        }
        let row = rows
            .entry((session_id.as_str(), model.as_deref()))
            .or_default();
        *row = (row.0.plus(*tokens), row.1 + 1);
        totals.tokens = totals.tokens.plus(*tokens);
        totals.turns += 1;
    }
    totals.omitted_rows = rows.len().saturating_sub(USAGE_ROWS) as u64;
    totals.rows = rows
        .into_iter()
        .take(USAGE_ROWS)
        .map(|((session_id, model), (tokens, turns))| UsageRow {
            session_id: session_id.into(),
            host: host_kind(session_id).into(),
            model: model.map(str::to_owned),
            tokens,
            turns,
        })
        .collect();
    totals
}

/// A recorded `usage_recorded` changes no state; its fields are checked as
/// they were when it was decided.
pub(crate) fn apply_usage_recorded(model: Option<&str>) -> Result<(), CoreError> {
    model.map_or(Ok(()), validate_model)
}
