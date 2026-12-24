//! Checks, landing and push turns. Their record types and rules, and the
//! `decide_checked` and `apply` arms of their commands and events, which
//! call these functions.

// The arm functions take what the arm's pattern bound, as bound (`&String`,
// `&Vec<_>`), so that each body moved out of the match unchanged.
#![allow(clippy::ptr_arg)]

use serde::{Deserialize, Serialize};

use crate::{
    Arity, CoreError, Decision, Event, MAX_ARITY, Outcome, State, error, is_false, is_hex_digest,
    validate_id, validate_known_workspace, validate_request_id,
};

mod turn_queue;

pub(crate) use crate::checks::turn_queue::{line, still_waiting, waiting_for};
use crate::checks::turn_queue::{queue_for_turn, turn_key};

/// What a check command reported, bound to the inputs it ran on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckResult {
    Passed {},
    Failed {
        exit_code: i32,
    },
    /// The inputs changed while the command ran, or it did not finish. It
    /// says nothing about any tree.
    Inconclusive {},
}

/// Evidence that one command gave one result on one exact tree. `tree_oid`
/// is the Git tree of everything the command could read. With `inputs`
/// empty that is a working tree as it stood; otherwise it is the merge of
/// the listed commits, which no working tree may ever have held.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckRecord {
    pub check_id: String,
    pub workspace_id: String,
    pub name: String,
    pub command: String,
    pub tree_oid: String,
    pub head_oid: Option<String>,
    pub inputs: Vec<String>,
    pub result: CheckResult,
    pub duration_ms: u64,
    pub recorded_ms: u64,
    pub generation: u64,
    /// A file in the workspace was observed to change after this record.
    /// Set only for working-tree checks; never cleared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_since: bool,
    /// For a combined check asked for them: definitions the combined
    /// branches changed in ways that disagree. Advisory; they never change
    /// `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol_findings: Option<Box<SymbolFindings>>,
}

/// The most definition findings one combined check keeps.
pub const MAX_SYMBOL_FINDINGS: usize = 32;
/// The most bytes of a finding's name, branch, path or signature.
pub const MAX_SYMBOL_FINDING_TEXT: usize = 256;
/// The longest note on why findings are missing or incomplete.
pub const MAX_SYMBOL_FINDINGS_NOTE: usize = 512;

/// What comparing the combined branches' definitions found (ADR 0020, D9):
/// name matches across the files each branch changed, never a resolved
/// reference. Repository text, data only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SymbolFindings {
    /// At most `MAX_SYMBOL_FINDINGS`, in branch, path and line order.
    pub findings: Vec<SymbolFinding>,
    /// Findings found beyond those kept.
    pub more: u32,
    /// Changed files in a supported language that were indexed.
    pub files_indexed: u32,
    /// Changed files in a supported language that were not: larger than
    /// the parser's bound, or not text.
    pub files_skipped: u32,
    /// Why findings were skipped, when they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SymbolFindingKind {
    /// Two branches changed one definition's signature differently.
    BothChanged,
    /// One branch changed a signature; another added a call whose argument
    /// count fits the old signature and not the new one.
    ChangedAndCalled,
    /// One branch removed or renamed an exported definition; another added
    /// a line that mentions its name.
    RemovedAndUsed,
}

/// One disagreement between two combined branches. `branch`, `path` and
/// `line` are where the first branch has the definition (where it was, for
/// a removal); `other_*` where the second branch changed it, calls it or
/// mentions it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SymbolFinding {
    pub finding: SymbolFindingKind,
    pub name: String,
    pub branch: String,
    pub path: String,
    pub line: u32,
    /// The signature where the branches started.
    pub before: String,
    /// The first branch's signature; unset for a removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// For a rename, the new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,
    pub other_branch: String,
    pub other_path: String,
    pub other_line: u32,
    /// For `both_changed`, the second branch's signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_after: Option<String>,
    /// For `changed_and_called`, the call's argument count, and how many
    /// the first branch's signature takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takes: Option<Arity>,
}

fn validate_symbol_findings(check: &CheckRecord) -> Result<(), CoreError> {
    let Some(found) = &check.symbol_findings else {
        return Ok(());
    };
    let text = |value: &str| {
        !value.is_empty()
            && value.len() <= MAX_SYMBOL_FINDING_TEXT
            && !value.chars().any(char::is_control)
    };
    let valid = !check.inputs.is_empty()
        && found.findings.len() <= MAX_SYMBOL_FINDINGS
        && found.note.as_ref().is_none_or(|note| {
            note.len() <= MAX_SYMBOL_FINDINGS_NOTE && !note.chars().any(char::is_control)
        })
        && found.findings.iter().all(|finding| {
            [
                &finding.name,
                &finding.branch,
                &finding.path,
                &finding.before,
                &finding.other_branch,
                &finding.other_path,
            ]
            .into_iter()
            .chain(&finding.after)
            .chain(&finding.renamed_to)
            .chain(&finding.other_after)
            .all(|value| text(value))
                && finding.line > 0
                && finding.other_line > 0
                && finding.args.is_none_or(|args| args <= MAX_ARITY)
        });
    if valid {
        Ok(())
    } else {
        Err(error(
            "invalid_check",
            &format!(
                "Definition findings belong to a combined check: at most {MAX_SYMBOL_FINDINGS}, each with one-line texts of 1 to {MAX_SYMBOL_FINDING_TEXT} bytes and lines from 1"
            ),
        ))
    }
}

/// Whether a record says anything about the tree being asked about.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Applicability {
    /// The record's tree is the tree asked about.
    Current,
    /// The tree asked about differs, or the workspace changed since.
    Stale,
    /// No tree was supplied and no change was observed: not compared.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckView {
    pub record: CheckRecord,
    pub applicability: Applicability,
}

/// Bytes in a check record's one-line command.
pub const MAX_CHECK_COMMAND_BYTES: usize = 512;

/// A push of an integrated result that LangSpan made at the owner's command.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Landing {
    pub landing_id: String,
    pub workspace_id: String,
    pub onto: String,
    pub commit_oid: String,
    pub tree_oid: String,
    pub inputs: Vec<String>,
    /// The passing check on exactly `tree_oid` that the landing relied on.
    pub check_id: String,
    /// With a rebase landing: each branch commit and the commit that
    /// replays it onto the target, oldest first (roadmap F5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rebased: Vec<Rewritten>,
    /// With `--adapt-renames`: the commits LangSpan added on top of a
    /// branch to use the target's new names (roadmap F5).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adapted: Vec<String>,
}

/// A branch commit and the commit a rebase landing made from it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rewritten {
    pub from: String,
    pub to: String,
}

/// The right to push to one target branch of one workspace's remote. One
/// landing holds it at a time; it ends when released, at its deadline in the
/// daemon's clock, or when the daemon restarts.
/// A landing waiting for a target's push turn, first come first served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurnWaiter {
    /// The landing's request ID; it becomes the turn's ID when it is taken.
    pub ticket: String,
    pub workspace_id: String,
    pub onto: String,
    pub session_id: Option<String>,
    pub joined_ms: u64,
    /// It leaves the queue, timed out, at this time.
    pub deadline_ms: u64,
    /// It leaves the queue, stopped, unless it asks again before this time.
    pub seen_until_ms: u64,
    pub generation: u64,
}

/// A landing in line for the push turn, as reported to callers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueuedLanding {
    pub ticket: String,
    pub session_id: Option<String>,
    /// 1 is next.
    pub position: u32,
    pub waited_ms: u64,
    /// Until it gives up, at most.
    pub wait_left_ms: u64,
}

/// Why a landing stopped waiting for the push turn without taking it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LeftQueue {
    /// Someone asked for it to stop waiting.
    Cancelled,
    /// Its wait limit ran out.
    TimedOut,
    /// It did not ask again within `TURN_WAITER_SILENCE_MS`.
    Stopped,
}

/// Wait for the push turn instead of being told it is busy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurnQueueing {
    /// The landing's request ID, the same on every ask.
    pub ticket: String,
    /// How long it waits at most, 1 ms to `MAX_TURN_WAIT_MS`.
    pub wait_ms: u64,
    /// True once it has been told it is waiting: if it is no longer in the
    /// queue, it was canceled or dropped, and does not join again.
    pub joined: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    /// The request that took it.
    pub turn_id: String,
    pub workspace_id: String,
    pub onto: String,
    /// The agent session landing, if it said; none for the owner's terminal.
    pub session_id: Option<String>,
    pub taken_ms: u64,
    pub expires_at_ms: u64,
    pub generation: u64,
}

/// How one try at pushing a combined result ended.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AttemptResult {
    Landed {},
    /// The remote refused the push because the target moved.
    Moved {},
    /// The remote refused the push and the target had not moved: a hook,
    /// a permission or a protection rule.
    Refused {},
    /// No passing check exists for exactly this combined tree.
    NotReady {},
    /// The check ran on this attempt's tree and did not pass.
    CheckFailed {},
    /// `paths`: the files that conflicted (`collisions.rs` bounds them).
    NotCombinable {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
    },
    NothingToLand {},
    /// Git or the coordinator failed; nothing was pushed in this attempt.
    Error {},
    /// The push did not finish (it timed out or could not be waited for):
    /// whether the remote branch changed is not known.
    PushUnknown {},
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LandingAttempt {
    /// The target's tip as fetched for this attempt.
    pub target_oid: Option<String>,
    /// The combined commit it would push.
    pub commit_oid: Option<String>,
    pub result: AttemptResult,
}

pub const MAX_CHECKS: usize = 64;
/// The CI verdict earlier versions' `promote` recorded. Nothing reads it now,
/// but dropping records must stay as it was, so a stored log replays alike:
/// the newest one in a workspace is never the one `MAX_CHECKS` drops.
pub const PROMOTION_CHECK: &str = "promotion";
pub const MAX_LANDINGS: usize = 32;
/// The longest a push turn may be held without being released.
pub const MAX_TURN_TTL_MS: u64 = 4 * 60 * 60 * 1000;
/// Tries at landing within one turn, when the target keeps moving.
pub const MAX_LANDING_ATTEMPTS: usize = 3;
/// Commits one landing may rebase, and adapt, at most (roadmap F5).
pub const MAX_REWRITTEN: usize = 64;
/// Landings waiting for one target's push turn, at most.
pub const MAX_TURN_QUEUE: usize = 8;
/// The longest a landing may wait for the push turn.
pub const MAX_TURN_WAIT_MS: u64 = 60 * 60 * 1000;
/// A waiting landing that has not asked again for this long has stopped
/// waiting, and leaves the queue.
pub const TURN_WAITER_SILENCE_MS: u64 = 15_000;

pub(crate) fn validate_oid(oid: &str) -> Result<(), CoreError> {
    if !is_hex_digest(oid, 40) && !is_hex_digest(oid, 64) {
        return Err(error(
            "invalid_git_oid",
            "A Git object ID is 40 or 64 hexadecimal characters",
        ));
    }
    Ok(())
}

fn validate_inputs(inputs: &[String]) -> Result<(), CoreError> {
    if inputs.len() > 16 {
        return Err(error(
            "too_many_inputs",
            "A check or landing combines at most 16 commits",
        ));
    }
    inputs.iter().try_for_each(|oid| validate_oid(oid))
}

fn validate_check(state: &State, check: &CheckRecord) -> Result<(), CoreError> {
    validate_request_id(&check.check_id)?;
    validate_known_workspace(state, &check.workspace_id)?;
    validate_id(&check.name, "check name")?;
    if check.name.len() > 64
        || check.command.is_empty()
        || check.command.len() > MAX_CHECK_COMMAND_BYTES
        || check.command.chars().any(char::is_control)
    {
        return Err(error(
            "invalid_check",
            &format!(
                "A check has a name of at most 64 characters and a one-line command of 1 to {MAX_CHECK_COMMAND_BYTES} bytes"
            ),
        ));
    }
    validate_oid(&check.tree_oid)?;
    if let Some(head) = &check.head_oid {
        validate_oid(head)?;
    }
    validate_inputs(&check.inputs)?;
    validate_symbol_findings(check)?;
    if check.generation != state.generation {
        return Err(error(
            "invalid_event",
            "A check record belongs to the current daemon generation",
        ));
    }
    Ok(())
}

/// The newest record named `name` for exactly `tree_oid` decides. A pass
/// on any other tree is not evidence about this one.
fn readiness(
    state: &State,
    workspace_id: &str,
    name: &str,
    tree_oid: &str,
) -> (bool, String, Option<CheckRecord>) {
    let records = state
        .checks
        .get(workspace_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    match records
        .iter()
        .find(|record| record.name == name && record.tree_oid == tree_oid)
    {
        Some(record) => match &record.result {
            CheckResult::Passed {} => (
                true,
                "a passing check exists for exactly this tree".into(),
                Some(record.clone()),
            ),
            CheckResult::Failed { exit_code } => (
                false,
                format!("the check failed on exactly this tree (exit {exit_code})"),
                Some(record.clone()),
            ),
            CheckResult::Inconclusive {} => (
                false,
                "the check on this tree was inconclusive; run it again".into(),
                Some(record.clone()),
            ),
        },
        None if records.iter().any(|record| record.name == name) => (
            false,
            "the check has only run on other trees; its results do not apply to this one".into(),
            None,
        ),
        None => (
            false,
            "no check of that name has been recorded".into(),
            None,
        ),
    }
}

fn validate_landing(state: &State, landing: &Landing) -> Result<(), CoreError> {
    validate_request_id(&landing.landing_id)?;
    validate_known_workspace(state, &landing.workspace_id)?;
    validate_oid(&landing.commit_oid)?;
    validate_oid(&landing.tree_oid)?;
    validate_inputs(&landing.inputs)?;
    if landing.rebased.len() > MAX_REWRITTEN || landing.adapted.len() > MAX_REWRITTEN {
        return Err(error(
            "invalid_landing",
            "A landing records at most 64 rebased and 64 adapted commits",
        ));
    }
    for oid in landing
        .rebased
        .iter()
        .flat_map(|rewritten| [&rewritten.from, &rewritten.to])
        .chain(&landing.adapted)
    {
        validate_oid(oid)?;
    }
    validate_request_id(&landing.check_id)?;
    validate_branch_name(&landing.onto)?;
    let evidence = state.checks.get(&landing.workspace_id).and_then(|records| {
        records
            .iter()
            .find(|record| record.check_id == landing.check_id)
    });
    match evidence {
        Some(record)
            if record.tree_oid == landing.tree_oid && record.result == (CheckResult::Passed {}) =>
        {
            Ok(())
        }
        _ => Err(error(
            "no_current_evidence",
            "A landing must name a passing check recorded for exactly the landed tree",
        )),
    }
}

fn validate_branch_name(onto: &str) -> Result<(), CoreError> {
    if onto.is_empty() || onto.len() > 255 || onto.chars().any(|c| c.is_control() || c == ' ') {
        return Err(error(
            "invalid_branch_ref",
            "A landing names its target branch",
        ));
    }
    Ok(())
}

fn validate_attempts(attempts: &[LandingAttempt]) -> Result<(), CoreError> {
    if attempts.len() > MAX_LANDING_ATTEMPTS {
        return Err(error(
            "too_many_attempts",
            "A turn records at most 3 landing attempts",
        ));
    }
    attempts
        .iter()
        .try_for_each(|attempt| match &attempt.result {
            AttemptResult::NotCombinable { paths } => {
                crate::validate::validate_conflict_paths(paths)
            }
            _ => Ok(()),
        })?;
    attempts
        .iter()
        .flat_map(|attempt| [&attempt.target_oid, &attempt.commit_oid])
        .flatten()
        .try_for_each(|oid| validate_oid(oid))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_record_check(
    state: &State,
    request_id: &str,
    workspace_id: &String,
    name: &String,
    command: &String,
    tree_oid: &String,
    head_oid: &Option<String>,
    inputs: &Vec<String>,
    result: &CheckResult,
    duration_ms: &u64,
    symbol_findings: &Option<Box<SymbolFindings>>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let check = CheckRecord {
        check_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        name: name.clone(),
        command: command.clone(),
        tree_oid: tree_oid.clone(),
        head_oid: head_oid.clone(),
        inputs: inputs.clone(),
        result: result.clone(),
        duration_ms: *duration_ms,
        recorded_ms: now_ms,
        generation: state.generation,
        changed_since: false,
        symbol_findings: symbol_findings.clone(),
    };
    validate_check(state, &check)?;
    Ok(Decision {
        events: vec![Event::CheckRecorded {
            check: check.clone(),
        }],
        outcome: Outcome::CheckRecorded { check },
    })
}

pub(crate) fn decide_check_status(
    state: &State,
    workspace_id: &String,
    tree_oid: &Option<String>,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    if let Some(tree) = tree_oid {
        validate_oid(tree)?;
    }
    let checks = state
        .checks
        .get(workspace_id)
        .map(|records| {
            records
                .iter()
                .map(|record| CheckView {
                    applicability: match tree_oid {
                        Some(tree) if *tree == record.tree_oid => Applicability::Current,
                        Some(_) => Applicability::Stale,
                        None if record.changed_since => Applicability::Stale,
                        None => Applicability::Unknown,
                    },
                    record: record.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Checks { checks },
    })
}

pub(crate) fn decide_landing_readiness(
    state: &State,
    workspace_id: &String,
    name: &String,
    tree_oid: &String,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_id(name, "check name")?;
    validate_oid(tree_oid)?;
    let (ready, reason, check) = readiness(state, workspace_id, name, tree_oid);
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::Readiness {
            ready,
            reason,
            check,
        },
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_record_landing(
    state: &State,
    request_id: &str,
    workspace_id: &String,
    onto: &String,
    commit_oid: &String,
    tree_oid: &String,
    inputs: &Vec<String>,
    check_id: &String,
    rebased: &Vec<Rewritten>,
    adapted: &Vec<String>,
) -> Result<Decision, CoreError> {
    let landing = Landing {
        landing_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        onto: onto.clone(),
        commit_oid: commit_oid.clone(),
        tree_oid: tree_oid.clone(),
        inputs: inputs.clone(),
        check_id: check_id.clone(),
        rebased: rebased.clone(),
        adapted: adapted.clone(),
    };
    validate_landing(state, &landing)?;
    Ok(Decision {
        events: vec![Event::Landed {
            landing: landing.clone(),
        }],
        outcome: Outcome::Landed { landing },
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decide_take_turn(
    state: &State,
    request_id: &str,
    workspace_id: &String,
    onto: &String,
    session_id: &Option<String>,
    ttl_ms: &u64,
    turn_id: &Option<String>,
    queue: &Option<TurnQueueing>,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_branch_name(onto)?;
    if let Some(session) = session_id {
        validate_id(session, "session ID")?;
    }
    if !(1..=MAX_TURN_TTL_MS).contains(ttl_ms) {
        return Err(error(
            "invalid_ttl",
            "A push turn lasts 1 ms to 4 hours; a landing that needs longer must be split",
        ));
    }
    let key = turn_key(workspace_id, onto);
    let expires_at_ms = now_ms
        .checked_add(*ttl_ms)
        .ok_or_else(|| error("invalid_ttl", "The turn's deadline is beyond the clock"))?;
    let live = state
        .turns
        .get(&key)
        .filter(|held| held.expires_at_ms > now_ms);
    if let Some(queueing) = queue {
        if turn_id.is_some() {
            return Err(error(
                "invalid_turn",
                "A landing renews the turn it holds or waits for one, not both",
            ));
        }
        return queue_for_turn(
            state,
            workspace_id,
            onto,
            session_id,
            expires_at_ms,
            queueing,
            now_ms,
        );
    }
    if let Some(renewing) = turn_id {
        validate_request_id(renewing)?;
        let Some(held) = live.filter(|held| held.turn_id == *renewing) else {
            return Err(error(
                "turn_lost",
                "This landing's push turn has ended (it expired or the daemon restarted); nothing more may be pushed under it. Start the landing again",
            ));
        };
        let mut turn = held.clone();
        turn.expires_at_ms = turn.expires_at_ms.max(expires_at_ms);
        return Ok(Decision {
            events: vec![Event::TurnRenewed {
                workspace_id: workspace_id.clone(),
                onto: onto.clone(),
                turn_id: renewing.clone(),
                expires_at_ms: turn.expires_at_ms,
            }],
            outcome: Outcome::Turn { turn },
        });
    }
    let mut events = Vec::new();
    if live.is_none() {
        let waiting = waiting_for(state, &key, now_ms);
        if !waiting.is_empty() {
            return Ok(Decision {
                events,
                outcome: Outcome::TurnUnavailable {
                    holder: None,
                    held_ms: None,
                    waiting: line(&waiting, now_ms),
                    queue_full: false,
                },
            });
        }
    }
    if let Some(held) = state.turns.get(&key) {
        if held.expires_at_ms > now_ms {
            return Ok(Decision {
                events,
                outcome: if held.turn_id == request_id {
                    Outcome::Turn { turn: held.clone() }
                } else {
                    Outcome::TurnBusy {
                        holder: held.clone(),
                        held_ms: now_ms.saturating_sub(held.taken_ms),
                    }
                },
            });
        }
        events.push(Event::TurnExpired {
            workspace_id: workspace_id.clone(),
            onto: onto.clone(),
            turn_id: held.turn_id.clone(),
        });
    }
    let turn = Turn {
        turn_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        onto: onto.clone(),
        session_id: session_id.clone(),
        taken_ms: now_ms,
        expires_at_ms,
        generation: state.generation,
    };
    events.push(Event::TurnTaken { turn: turn.clone() });
    Ok(Decision {
        events,
        outcome: Outcome::Turn { turn },
    })
}

pub(crate) fn decide_leave_turn_queue(
    state: &State,
    workspace_id: &String,
    onto: &String,
    ticket: &String,
    reason: &LeftQueue,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_branch_name(onto)?;
    validate_request_id(ticket)?;
    if *reason == LeftQueue::Stopped {
        return Err(error(
            "invalid_reason",
            "A landing is taken out of the queue as canceled or timed out; the coordinator decides when one has stopped",
        ));
    }
    let left = state
        .turn_queues
        .get(&turn_key(workspace_id, onto))
        .is_some_and(|queue| queue.iter().any(|waiter| waiter.ticket == *ticket));
    Ok(Decision {
        events: if left {
            vec![Event::TurnQueueLeft {
                workspace_id: workspace_id.clone(),
                onto: onto.clone(),
                ticket: ticket.clone(),
                reason: *reason,
            }]
        } else {
            Vec::new()
        },
        outcome: Outcome::TurnQueueLeft {
            ticket: ticket.clone(),
            left,
        },
    })
}

pub(crate) fn decide_turn_queue(
    state: &State,
    workspace_id: &String,
    onto: &String,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_branch_name(onto)?;
    let key = turn_key(workspace_id, onto);
    let holder = state
        .turns
        .get(&key)
        .filter(|held| held.expires_at_ms > now_ms)
        .cloned();
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::TurnQueue {
            held_ms: holder
                .as_ref()
                .map(|held| now_ms.saturating_sub(held.taken_ms)),
            holder,
            waiting: line(&waiting_for(state, &key, now_ms), now_ms),
        },
    })
}

pub(crate) fn decide_release_turn(
    state: &State,
    workspace_id: &String,
    onto: &String,
    turn_id: &String,
    attempts: &Vec<LandingAttempt>,
) -> Result<Decision, CoreError> {
    validate_known_workspace(state, workspace_id)?;
    validate_branch_name(onto)?;
    validate_request_id(turn_id)?;
    validate_attempts(attempts)?;
    let released = state
        .turns
        .get(&turn_key(workspace_id, onto))
        .is_some_and(|held| held.turn_id == *turn_id);
    Ok(Decision {
        events: vec![Event::TurnReleased {
            workspace_id: workspace_id.clone(),
            onto: onto.clone(),
            turn_id: turn_id.clone(),
            attempts: attempts.clone(),
        }],
        outcome: Outcome::TurnReleased {
            turn_id: turn_id.clone(),
            released,
        },
    })
}

pub(crate) fn apply_check_recorded(
    state: &mut State,
    check: &CheckRecord,
) -> Result<(), CoreError> {
    validate_check(state, check)?;
    let records = state.checks.entry(check.workspace_id.clone()).or_default();
    records.retain(|record| !(record.name == check.name && record.tree_oid == check.tree_oid));
    records.insert(0, check.clone());
    let promotion = records
        .iter()
        .position(|record| record.name == PROMOTION_CHECK)
        .filter(|at| *at >= MAX_CHECKS)
        .map(|at| records.remove(at));
    records.truncate(MAX_CHECKS - usize::from(promotion.is_some()));
    records.extend(promotion);
    Ok(())
}

pub(crate) fn apply_landed(state: &mut State, landing: &Landing) -> Result<(), CoreError> {
    validate_request_id(&landing.landing_id)?;
    validate_known_workspace(state, &landing.workspace_id)?;
    let landings = state
        .landings
        .entry(landing.workspace_id.clone())
        .or_default();
    landings.insert(0, landing.clone());
    landings.truncate(MAX_LANDINGS);
    Ok(())
}

pub(crate) fn apply_turn_taken(state: &mut State, turn: &Turn) -> Result<(), CoreError> {
    validate_request_id(&turn.turn_id)?;
    validate_known_workspace(state, &turn.workspace_id)?;
    validate_branch_name(&turn.onto)?;
    let key = turn_key(&turn.workspace_id, &turn.onto);
    if turn.generation != state.generation
        || turn.expires_at_ms <= turn.taken_ms
        || state.turns.contains_key(&key)
    {
        return Err(error(
            "invalid_event",
            "A turn is taken in the current generation, with a later deadline, for a target nobody holds",
        ));
    }
    if let Some(queue) = state.turn_queues.get_mut(&key) {
        queue.retain(|waiter| waiter.ticket != turn.turn_id);
        if queue.is_empty() {
            state.turn_queues.remove(&key);
        }
    }
    state.turns.insert(key, turn.clone());
    Ok(())
}

pub(crate) fn apply_turn_queue_joined(
    state: &mut State,
    waiter: &TurnWaiter,
) -> Result<(), CoreError> {
    validate_request_id(&waiter.ticket)?;
    validate_known_workspace(state, &waiter.workspace_id)?;
    validate_branch_name(&waiter.onto)?;
    if let Some(session) = &waiter.session_id {
        validate_id(session, "session ID")?;
    }
    let key = turn_key(&waiter.workspace_id, &waiter.onto);
    // Checked before the line is created: a refused event changes nothing.
    let queue: &[TurnWaiter] = state.turn_queues.get(&key).map_or(&[], Vec::as_slice);
    if waiter.generation != state.generation
        || waiter.deadline_ms <= waiter.joined_ms
        || waiter.seen_until_ms <= waiter.joined_ms
        || queue.len() >= MAX_TURN_QUEUE
        || queue.iter().any(|queued| queued.ticket == waiter.ticket)
    {
        return Err(error(
            "invalid_event",
            "A landing joins the line once, in the current generation, with later deadlines, while there is room",
        ));
    }
    let line = state.turn_queues.entry(key).or_default();
    line.push(waiter.clone());
    Ok(())
}

pub(crate) fn apply_turn_queue_seen(
    state: &mut State,
    workspace_id: &String,
    onto: &String,
    ticket: &String,
    seen_until_ms: &u64,
) -> Result<(), CoreError> {
    let Some(waiter) = state
        .turn_queues
        .get_mut(&turn_key(workspace_id, onto))
        .and_then(|queue| queue.iter_mut().find(|waiter| waiter.ticket == *ticket))
        .filter(|waiter| waiter.seen_until_ms <= *seen_until_ms)
    else {
        return Err(error(
            "invalid_event",
            "Only a waiting landing is seen again, and never to an earlier time",
        ));
    };
    waiter.seen_until_ms = *seen_until_ms;
    Ok(())
}

pub(crate) fn apply_turn_queue_left(
    state: &mut State,
    workspace_id: &String,
    onto: &String,
    ticket: &String,
) -> Result<(), CoreError> {
    let key = turn_key(workspace_id, onto);
    let Some(queue) = state
        .turn_queues
        .get_mut(&key)
        .filter(|queue| queue.iter().any(|waiter| waiter.ticket == *ticket))
    else {
        return Err(error(
            "invalid_event",
            "Only a waiting landing can leave the line",
        ));
    };
    queue.retain(|waiter| waiter.ticket != *ticket);
    if queue.is_empty() {
        state.turn_queues.remove(&key);
    }
    Ok(())
}

pub(crate) fn apply_turn_released(
    state: &mut State,
    workspace_id: &String,
    onto: &String,
    turn_id: &String,
    attempts: &Vec<LandingAttempt>,
) -> Result<(), CoreError> {
    validate_attempts(attempts)?;
    let key = turn_key(workspace_id, onto);
    if state
        .turns
        .get(&key)
        .is_some_and(|held| held.turn_id == *turn_id)
    {
        state.turns.remove(&key);
    }
    Ok(())
}

pub(crate) fn apply_turn_renewed(
    state: &mut State,
    workspace_id: &String,
    onto: &String,
    turn_id: &String,
    expires_at_ms: &u64,
) -> Result<(), CoreError> {
    let Some(held) = state
        .turns
        .get_mut(&turn_key(workspace_id, onto))
        .filter(|held| held.turn_id == *turn_id && held.expires_at_ms <= *expires_at_ms)
    else {
        return Err(error(
            "invalid_event",
            "Only a held turn can be renewed, and never to an earlier deadline",
        ));
    };
    held.expires_at_ms = *expires_at_ms;
    Ok(())
}

pub(crate) fn apply_turn_expired(
    state: &mut State,
    workspace_id: &String,
    onto: &String,
    turn_id: &String,
) -> Result<(), CoreError> {
    let key = turn_key(workspace_id, onto);
    if !state
        .turns
        .get(&key)
        .is_some_and(|held| held.turn_id == *turn_id)
    {
        return Err(error(
            "invalid_event",
            "Only a turn that is held can expire",
        ));
    }
    state.turns.remove(&key);
    Ok(())
}
