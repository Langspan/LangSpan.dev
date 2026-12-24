//! Checks. Their record types and rules, and the
//! `decide_checked` and `apply` arms of their commands and events, which
//! call these functions.

// The arm functions take what the arm's pattern bound, as bound (`&String`,
// `&Vec<_>`), so that each body moved out of the match unchanged.
#![allow(clippy::ptr_arg)]

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, Decision, Event, Outcome, State, error, is_false, is_hex_digest, validate_id,
    validate_known_workspace, validate_request_id,
};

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
/// is the Git tree of everything the command could read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckRecord {
    pub check_id: String,
    pub workspace_id: String,
    pub name: String,
    pub command: String,
    pub tree_oid: String,
    pub head_oid: Option<String>,
    pub result: CheckResult,
    pub duration_ms: u64,
    pub recorded_ms: u64,
    pub generation: u64,
    /// A file in the workspace was observed to change after this record.
    /// Never cleared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_since: bool,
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

pub const MAX_CHECKS: usize = 64;
pub(crate) fn validate_oid(oid: &str) -> Result<(), CoreError> {
    if !is_hex_digest(oid, 40) && !is_hex_digest(oid, 64) {
        return Err(error(
            "invalid_git_oid",
            "A Git object ID is 40 or 64 hexadecimal characters",
        ));
    }
    Ok(())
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
    if check.generation != state.generation {
        return Err(error(
            "invalid_event",
            "A check record belongs to the current daemon generation",
        ));
    }
    Ok(())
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
    result: &CheckResult,
    duration_ms: &u64,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let check = CheckRecord {
        check_id: request_id.into(),
        workspace_id: workspace_id.clone(),
        name: name.clone(),
        command: command.clone(),
        tree_oid: tree_oid.clone(),
        head_oid: head_oid.clone(),
        result: result.clone(),
        duration_ms: *duration_ms,
        recorded_ms: now_ms,
        generation: state.generation,
        changed_since: false,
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

pub(crate) fn apply_check_recorded(
    state: &mut State,
    check: &CheckRecord,
) -> Result<(), CoreError> {
    validate_check(state, check)?;
    let records = state.checks.entry(check.workspace_id.clone()).or_default();
    records.retain(|record| !(record.name == check.name && record.tree_oid == check.tree_oid));
    records.insert(0, check.clone());
    records.truncate(MAX_CHECKS);
    Ok(())
}
