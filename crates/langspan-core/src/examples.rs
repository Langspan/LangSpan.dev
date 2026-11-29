//! Worked examples (roadmap C11, issue #48): a finished task whose check
//! passed on a tree taken after its last write, kept so that a later prompt
//! about the same code can be told which files and helpers it used. An
//! example holds names, paths and signatures, never a body.
//!
//! These are the rules alone: what qualifies, what one example keeps, how a
//! workspace's examples are bounded, and when one is offered. Every input is
//! given by the caller; nothing here reads a clock, the index or a file. At
//! a passing check the daemon looks up `example_sessions` in its index and
//! sends the check as `RecordCheckPrepared`, whose decision records the
//! examples beside the check.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    CheckRecord, CheckResult, Command, CoreError, Decision, Event, Outcome, SessionId, State,
    WorkspaceId, error, validate_known_workspace,
};

/// Examples kept per workspace; the one offered least recently goes first.
pub const MAX_EXAMPLES: usize = 32;
/// Files one example keeps.
pub(crate) const EXAMPLE_FILES: usize = 8;
/// Definitions one example keeps in each of `added` and `used`.
pub const EXAMPLE_DEFINITIONS: usize = 8;
/// An example neither recorded nor offered for this long is not offered.
pub const EXAMPLE_EXPIRY_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// The most bytes of the briefing line that offers an example.
pub const EXAMPLE_LINE_BYTES: usize = 400;

/// A definition by its name, file and signature, as the index gave them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct ExampleDefinition {
    pub name: String,
    pub path: String,
    /// The declaration up to its body, on one line. Repository text: data.
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub example_id: String,
    pub workspace_id: String,
    pub session_id: String,
    /// The session's task line: its prompt summary.
    pub task: String,
    /// The check that passed after its last write.
    pub check_name: String,
    /// Files the session changed, sorted, at most `EXAMPLE_FILES`.
    pub files: Vec<String>,
    /// Definitions it added or whose signature it changed, outside test
    /// files, sorted, at most `EXAMPLE_DEFINITIONS`.
    pub added: Vec<ExampleDefinition>,
    /// Definitions those call that it did not add, sorted, at most
    /// `EXAMPLE_DEFINITIONS`.
    pub used: Vec<ExampleDefinition>,
    /// Wall clock, for the age shown to people and for expiry.
    pub recorded_wall_ms: u64,
    /// Wall clock of its last offer, or of its recording before one.
    pub offered_wall_ms: u64,
}

/// One session's finished work, as the caller found it.
#[derive(Debug, Clone, Copy)]
pub struct FinishedTask<'a> {
    pub session_id: &'a str,
    pub workspace_id: &'a str,
    /// The daemon generation of `last_write_ms`'s clock.
    pub generation: u64,
    /// Its prompt summary; `None` when it has none, as with
    /// `--prompt-summary off`.
    pub task: Option<&'a str>,
    /// When its last write was recorded, on the daemon's clock.
    pub last_write_ms: u64,
    /// The files it wrote.
    pub files: &'a [String],
}

/// What the index found for a finished task's files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundDefinitions {
    pub added: Vec<ExampleDefinition>,
    pub used: Vec<ExampleDefinition>,
}

/// Sessions looked up at one passing check, at most: the latest writers.
pub(crate) const EXAMPLE_SESSIONS: usize = 8;

/// A session a passing check may leave an example of, with what the daemon
/// looks up in its index for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleSession {
    pub session_id: String,
    /// The files it wrote.
    pub files: Vec<String>,
    /// For each file whose writes were placed in definitions, their names.
    /// No entry means any of that file's definitions may be its writes.
    pub wrote: BTreeMap<String, BTreeSet<String>>,
}

/// What the index found for one session at a check, under the example ID
/// the daemon gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleFound {
    pub session_id: String,
    pub example_id: String,
    pub found: FoundDefinitions,
}

/// The sessions of `workspace_id` that a passing check may leave an example
/// of: in this generation, with a task line and a write outside test files,
/// the latest writers first, at most `EXAMPLE_SESSIONS`.
pub fn example_sessions(state: &State, workspace_id: &WorkspaceId) -> Vec<ExampleSession> {
    let mut found: Vec<(u64, ExampleSession)> = state
        .activity
        .values()
        .filter(|activity| {
            activity.generation == state.generation
                && activity
                    .summary
                    .as_deref()
                    .is_some_and(|line| !line.trim().is_empty())
                && activity.touched.iter().any(|t| !is_test_path(&t.path))
                && state
                    .sessions
                    .get(activity.session_id.as_str())
                    .is_some_and(|session| session.workspace_id == workspace_id.as_str())
        })
        .map(|activity| {
            let last = activity.touched.iter().map(|t| t.at_ms).max();
            let session = ExampleSession {
                session_id: activity.session_id.clone(),
                files: activity.touched.iter().map(|t| t.path.clone()).collect(),
                wrote: activity.wrote_symbols.clone(),
            };
            (last.unwrap_or(0), session)
        })
        .collect();
    found.sort_by(|(one, _), (other, _)| other.cmp(one));
    found
        .into_iter()
        .take(EXAMPLE_SESSIONS)
        .map(|(_, session)| session)
        .collect()
}

/// The worked-example commands the core decides: `RecordCheckPrepared`,
/// its check as the core decides it and the examples that check leaves
/// beside it; `RetireExample`; and `ShowExample`.
pub(crate) fn decide(
    state: &State,
    command: &Command,
    request_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let (check, examples, wall_ms) = match command {
        Command::RecordCheckPrepared {
            check,
            examples,
            wall_ms,
        } => (check, examples, wall_ms),
        Command::RetireExample {
            workspace_id,
            example_id,
        } => return decide_retire(state, &workspace_id.as_str().into(), example_id),
        Command::ShowExample {
            session_id,
            example_id,
        } => return decide_show(state, &session_id.as_str().into(), example_id, now_ms),
        _ => return Err(error("invalid_command", "Not a worked-example command")),
    };
    if !matches!(check.as_ref(), Command::RecordCheck { .. }) {
        return Err(error(
            "invalid_command",
            "A prepared check holds a check record",
        ));
    }
    let mut decision = crate::decide_checked(state, check, request_id, now_ms)?;
    if let Outcome::CheckRecorded { check } = &decision.outcome {
        let found = examples_at_check(state, check, examples, *wall_ms);
        decision.events.extend(found);
    }
    Ok(decision)
}

/// The longest example ID a command may name.
const EXAMPLE_ID_BYTES: usize = 128;

fn validate_example_id(example_id: &str) -> Result<(), CoreError> {
    if example_id.is_empty()
        || example_id.len() > EXAMPLE_ID_BYTES
        || example_id
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(error(
            "invalid_example_id",
            "An example ID is 1 to 128 bytes without spaces, as `langspan example list` shows it",
        ));
    }
    Ok(())
}

fn decide_retire(
    state: &State,
    workspace_id: &WorkspaceId,
    example_id: &str,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id.as_str())?;
    validate_example_id(example_id)?;
    let kept = state
        .examples(workspace_id)
        .iter()
        .any(|held| held.example_id == example_id);
    let events = kept.then(|| Event::ExampleRetired {
        workspace_id: workspace_id.to_string(),
        example_id: example_id.into(),
    });
    Ok(Decision {
        events: events.into_iter().collect(),
        outcome: Outcome::ExampleRetired {
            workspace_id: workspace_id.to_string(),
            example_id: example_id.into(),
            retired: kept,
        },
    })
}

/// Recorded once per session and example: one gone, or offered to the
/// session before, records nothing. Its time is the wall time of the
/// daemon's clock, or the example's last offer when no anchor is kept.
fn decide_show(
    state: &State,
    session_id: &SessionId,
    example_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_example_id(example_id)?;
    let session = state.sessions.get(session_id.as_str()).ok_or_else(|| {
        error(
            "unknown_session",
            "Register the session before it is offered an example",
        )
    })?;
    let workspace_id = WorkspaceId::from(session.workspace_id.as_str());
    let example = state
        .examples(&workspace_id)
        .iter()
        .find(|held| held.example_id == example_id);
    let offered = state.examples_offered(&workspace_id, session_id);
    let event = example
        .filter(|_| !offered.contains(example_id))
        .map(|example| Event::ExampleShown {
            workspace_id: session.workspace_id.clone(),
            example_id: example_id.into(),
            session_id: session_id.to_string(),
            wall_ms: state
                .clock_anchor()
                .filter(|anchor| anchor.generation == state.generation)
                .map_or(example.offered_wall_ms, |anchor| anchor.wall(now_ms)),
        });
    Ok(Decision {
        outcome: Outcome::ExampleShown {
            session_id: session_id.to_string(),
            example_id: example_id.into(),
            shown: event.is_some(),
        },
        events: event.into_iter().collect(),
    })
}

/// One kept example as `langspan example list` and `langspan_examples`
/// show it. A reply only: never stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListedExample {
    pub example: Example,
    /// Every helper it used is indexed now with the signature it had;
    /// absent when the index could not say. A stale example is not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<bool>,
    /// Neither recorded nor offered for `EXAMPLE_EXPIRY_MS`: not offered.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub expired: bool,
    /// Already offered to the session that asked.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub offered: bool,
    /// A live session other than the one that asked edited one of its files
    /// within `BRIEF_HORIZON_MS`: that session's line is told, not this.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub peer_editing: bool,
}

/// The workspace's examples, newest first, each marked by `fresh` (what the
/// index says of its helpers), its expiry at `wall_ms`, whether
/// `session_id` was offered it, and whether another live session edited
/// one of its files within the briefing horizon of `now_ms`.
pub fn listed_examples(
    state: &State,
    workspace_id: &WorkspaceId,
    session_id: Option<&SessionId>,
    (wall_ms, now_ms): (u64, u64),
    fresh: impl Fn(&Example) -> Option<bool>,
) -> Result<Vec<ListedExample>, CoreError> {
    validate_known_workspace(state, workspace_id.as_str())?;
    let offered = session_id
        .map(|session| state.examples_offered(workspace_id, session))
        .unwrap_or_default();
    // Files a live peer edited recently, in this generation.
    let editing: BTreeSet<&str> = state
        .activity
        .values()
        .filter(|activity| {
            activity.generation == state.generation
                && session_id.is_none_or(|asking| activity.session_id != asking.as_str())
                && crate::notices::live_session(state, &activity.session_id)
                && state
                    .sessions
                    .get(activity.session_id.as_str())
                    .is_some_and(|session| session.workspace_id == workspace_id.as_str())
        })
        .flat_map(|activity| &activity.touched)
        .filter(|touched| now_ms.saturating_sub(touched.at_ms) <= crate::BRIEF_HORIZON_MS)
        .map(|touched| touched.path.as_str())
        .collect();
    let mut listed: Vec<ListedExample> = state
        .examples(workspace_id)
        .iter()
        .map(|example| ListedExample {
            fresh: fresh(example),
            expired: wall_ms.saturating_sub(example.offered_wall_ms) >= EXAMPLE_EXPIRY_MS,
            offered: offered.contains(&example.example_id),
            peer_editing: example
                .files
                .iter()
                .any(|path| editing.contains(path.as_str())),
            example: example.clone(),
        })
        .collect();
    listed.sort_by_key(|listed| u64::MAX - listed.example.recorded_wall_ms);
    Ok(listed)
}

/// The examples the recorded `check` leaves: one for each session in
/// `found` whose finished task qualifies (`record_example`) and for which
/// this is the first passing check of the working tree after its last
/// write. `state` is the state before the check is applied.
fn examples_at_check(
    state: &State,
    check: &CheckRecord,
    found: &[ExampleFound],
    wall_ms: u64,
) -> Vec<Event> {
    let earlier = state
        .checks
        .get(&check.workspace_id)
        .map_or(&[][..], Vec::as_slice);
    found
        .iter()
        .filter_map(|entry| {
            let activity = state.activity.get(&entry.session_id)?;
            let session = state.sessions.get(entry.session_id.as_str())?;
            let last_write_ms = activity.touched.iter().map(|t| t.at_ms).max()?;
            let passed_after = |older: &&CheckRecord| {
                older.generation == activity.generation
                    && matches!(older.result, CheckResult::Passed {})
                    && older.inputs.is_empty()
                    && older.recorded_ms.saturating_sub(older.duration_ms) >= last_write_ms
            };
            if earlier.iter().any(|older| passed_after(&older)) {
                return None;
            }
            let files: Vec<String> = activity.touched.iter().map(|t| t.path.clone()).collect();
            let task = FinishedTask {
                session_id: &entry.session_id,
                workspace_id: &session.workspace_id,
                generation: activity.generation,
                task: activity.summary.as_deref(),
                last_write_ms,
                files: &files,
            };
            let id = entry.example_id.clone();
            record_example(&task, check, entry.found.clone(), id, wall_ms).ok()
        })
        .map(|example| Event::ExampleRecorded { example })
        .collect()
}

/// Why a finished task left no example.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoExample {
    /// The check is of another workspace.
    OtherWorkspace,
    /// The check failed or was inconclusive.
    NotPassed,
    /// The check ran on named inputs, not the working tree.
    NotWorkingTree,
    /// The check's tree was taken before the session's last write, in an
    /// earlier generation, or a file changed after it.
    NotAfterLastWrite,
    /// No task line is kept for the session.
    NoTask,
    /// The session changed test files only.
    OnlyTests,
    /// The index found no definition it added or changed outside tests.
    NothingAdded,
}

/// The example `task` leaves by `check`, or why it leaves none.
pub fn record_example(
    task: &FinishedTask,
    check: &CheckRecord,
    found: FoundDefinitions,
    example_id: String,
    wall_ms: u64,
) -> Result<Example, NoExample> {
    if check.workspace_id != task.workspace_id {
        return Err(NoExample::OtherWorkspace);
    }
    if !matches!(check.result, CheckResult::Passed {}) {
        return Err(NoExample::NotPassed);
    }
    if !check.inputs.is_empty() {
        return Err(NoExample::NotWorkingTree);
    }
    // The tree is taken as the command starts.
    let started_ms = check.recorded_ms.saturating_sub(check.duration_ms);
    if check.generation != task.generation || task.last_write_ms > started_ms || check.changed_since
    {
        return Err(NoExample::NotAfterLastWrite);
    }
    let task_line = task
        .task
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .ok_or(NoExample::NoTask)?;
    if task.files.iter().all(|path| is_test_path(path)) {
        return Err(NoExample::OnlyTests);
    }
    let added = bounded(found.added.into_iter().filter(|d| !is_test_path(&d.path)));
    if added.is_empty() {
        return Err(NoExample::NothingAdded);
    }
    let names: BTreeSet<&str> = added.iter().map(|d| d.name.as_str()).collect();
    let used = bounded(
        found
            .used
            .into_iter()
            .filter(|d| !names.contains(d.name.as_str())),
    );
    let files: BTreeSet<String> = task.files.iter().cloned().collect();
    Ok(Example {
        example_id,
        workspace_id: task.workspace_id.into(),
        session_id: task.session_id.into(),
        task: task_line.into(),
        check_name: check.name.clone(),
        files: files.into_iter().take(EXAMPLE_FILES).collect(),
        added,
        used,
        recorded_wall_ms: wall_ms,
        offered_wall_ms: wall_ms,
    })
}

fn bounded(definitions: impl Iterator<Item = ExampleDefinition>) -> Vec<ExampleDefinition> {
    let sorted: BTreeSet<ExampleDefinition> = definitions.collect();
    sorted.into_iter().take(EXAMPLE_DEFINITIONS).collect()
}

/// Keep `example` in `kept`: it replaces the same session's earlier one, and
/// past `MAX_EXAMPLES` the one offered least recently goes.
pub fn keep_example(kept: &mut Vec<Example>, example: Example) {
    kept.retain(|held| held.session_id != example.session_id);
    kept.push(example);
    while kept.len() > MAX_EXAMPLES {
        let oldest = kept
            .iter()
            .enumerate()
            .min_by_key(|(_, held)| held.offered_wall_ms)
            .map(|(at, _)| at);
        match oldest {
            Some(at) => kept.remove(at),
            None => break,
        };
    }
}

/// Sessions remembered per example as offered it; past this the earliest
/// may be offered it again.
pub(crate) const OFFERED_SESSIONS: usize = 64;

/// Apply one of the worked-example events; any other event changes nothing.
pub(crate) fn apply_example_event(state: &mut State, event: &Event) -> Result<(), CoreError> {
    match event {
        Event::ExampleRecorded { example } => apply_example_recorded(state, example)?,
        Event::ExampleShown {
            workspace_id,
            example_id,
            session_id,
            wall_ms,
        } => apply_example_shown(
            state,
            &WorkspaceId::from(workspace_id.as_str()),
            example_id,
            &SessionId::from(session_id.as_str()),
            *wall_ms,
        ),
        Event::ExampleRetired {
            workspace_id,
            example_id,
        } => apply_example_retired(state, &WorkspaceId::from(workspace_id.as_str()), example_id),
        _ => {}
    }
    Ok(())
}

fn apply_example_recorded(state: &mut State, example: &Example) -> Result<(), CoreError> {
    validate_known_workspace(state, &example.workspace_id)?;
    if example.example_id.is_empty()
        || example.files.len() > EXAMPLE_FILES
        || example.added.is_empty()
        || example.added.len() > EXAMPLE_DEFINITIONS
        || example.used.len() > EXAMPLE_DEFINITIONS
    {
        return Err(error(
            "invalid_event",
            "A worked example has an ID, at most 8 files, 1 to 8 added definitions and at most 8 used",
        ));
    }
    let workspace = &example.workspace_id;
    let kept = state.examples.entry(workspace.clone()).or_default();
    if kept
        .iter()
        .any(|held| held.example_id == example.example_id && held.session_id != example.session_id)
    {
        return Err(error(
            "invalid_event",
            "A worked example's ID names another session's example",
        ));
    }
    keep_example(kept, example.clone());
    let ids: BTreeSet<&str> = kept.iter().map(|held| held.example_id.as_str()).collect();
    if let Some(offers) = state.example_offers.get_mut(workspace) {
        offers.retain(|id, _| ids.contains(id.as_str()));
        // A session's new example starts unoffered.
        offers.remove(&example.example_id);
    }
    Ok(())
}

fn apply_example_shown(
    state: &mut State,
    workspace_id: &WorkspaceId,
    example_id: &str,
    session_id: &SessionId,
    wall_ms: u64,
) {
    // One retired or dropped since is left alone.
    let Some(example) = state
        .examples
        .get_mut(workspace_id.as_str())
        .and_then(|kept| kept.iter_mut().find(|held| held.example_id == example_id))
    else {
        return;
    };
    example.offered_wall_ms = example.offered_wall_ms.max(wall_ms);
    let sessions = state
        .example_offers
        .entry(workspace_id.to_string())
        .or_default()
        .entry(example_id.into())
        .or_default();
    if !sessions.iter().any(|held| held == session_id.as_str()) {
        sessions.push(session_id.to_string());
    }
    if sessions.len() > OFFERED_SESSIONS {
        sessions.remove(0);
    }
}

fn apply_example_retired(state: &mut State, workspace_id: &WorkspaceId, example_id: &str) {
    if let Some(kept) = state.examples.get_mut(workspace_id.as_str()) {
        kept.retain(|held| held.example_id != example_id);
        if kept.is_empty() {
            state.examples.remove(workspace_id.as_str());
        }
    }
    if let Some(offers) = state.example_offers.get_mut(workspace_id.as_str()) {
        offers.remove(example_id);
        if offers.is_empty() {
            state.example_offers.remove(workspace_id.as_str());
        }
    }
}

impl State {
    /// The workspace's worked examples, in the order they were kept.
    pub fn examples(&self, workspace_id: &WorkspaceId) -> &[Example] {
        self.examples
            .get(workspace_id.as_str())
            .map_or(&[], Vec::as_slice)
    }

    /// The IDs of the workspace's examples already offered to `session_id`.
    pub fn examples_offered(
        &self,
        workspace_id: &WorkspaceId,
        session_id: &SessionId,
    ) -> BTreeSet<String> {
        self.example_offers
            .get(workspace_id.as_str())
            .into_iter()
            .flatten()
            .filter(|(_, sessions)| sessions.iter().any(|held| held == session_id.as_str()))
            .map(|(id, _)| id.clone())
            .collect()
    }
}

/// A prompt asking whether an example fits it.
#[derive(Debug, Clone, Copy)]
pub struct Asking<'a> {
    pub session_id: &'a str,
    /// Names the prompt gave and the definitions its code briefing found.
    pub names: &'a BTreeSet<String>,
    /// Those definitions' files and the paths the prompt named.
    pub files: &'a BTreeSet<String>,
    /// Files a live peer is editing: its line is told instead.
    pub peer_editing: &'a BTreeSet<String>,
    /// Examples already offered to this session.
    pub offered: &'a BTreeSet<String>,
    pub wall_ms: u64,
}

/// The example to offer `asking`, the most recently recorded that fits:
/// another session's, unexpired and not yet offered to it, sharing a name
/// it added or used with the prompt and a directory with the prompt's
/// files, with no file a live peer is editing, and with every helper it used
/// still `fresh` (the index holds a definition of that name with the same
/// signature).
pub fn offer_example<'a>(
    examples: &'a [Example],
    asking: &Asking,
    fresh: impl Fn(&ExampleDefinition) -> bool,
) -> Option<&'a Example> {
    let directories: BTreeSet<&str> = asking.files.iter().map(|p| directory(p)).collect();
    examples
        .iter()
        .filter(|example| {
            example.session_id != asking.session_id
                && asking.wall_ms.saturating_sub(example.offered_wall_ms) < EXAMPLE_EXPIRY_MS
                && !asking.offered.contains(&example.example_id)
                && example
                    .added
                    .iter()
                    .chain(&example.used)
                    .any(|d| asking.names.contains(&d.name))
                && example
                    .files
                    .iter()
                    .any(|path| directories.contains(directory(path)))
                && !example
                    .files
                    .iter()
                    .chain(asking.files)
                    .any(|path| asking.peer_editing.contains(path))
                && example.used.iter().all(&fresh)
        })
        .max_by_key(|example| example.recorded_wall_ms)
}

/// The directory of a relative path: "" for a file at the root.
fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// A test file, by its path alone: under a `tests`, `test`, `__tests__` or
/// `spec` directory, or named as one by its language's convention
/// (`_test.go`, `test_x.py`, `x_test.py`, `x.test.ts`, `x.spec.js`,
/// `XTest.java`, `XTests.cs`).
pub fn is_test_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    if parts
        .iter()
        .any(|part| matches!(*part, "tests" | "test" | "__tests__" | "spec"))
    {
        return true;
    }
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
        || name.contains(".test.")
        || name.contains(".spec.")
}
