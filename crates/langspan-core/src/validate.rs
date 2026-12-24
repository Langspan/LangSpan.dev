//! Input validation: the checks a command or an event passes before it
//! changes state. Pure, and shared by every domain.

use std::collections::BTreeSet;

use crate::{
    BRIEF_HORIZON_MS, BranchObservation, COVERAGE_PATHS, CheckoutChange, CheckoutRun, CoreError,
    DiskObservation, FileState, LeaseStatus, MAX_CHECKOUT_COMMAND_BYTES, MAX_INTENT_SUMMARY_BYTES,
    MAX_PROMPT_TARGETS, MIN_PRESENCE_WINDOW_MS, PRESENCE_PATHS, PresenceKind, PresenceSetting,
    ScanCoverage, Session, SessionLiveness, State, ToolIdentity, Workspace, validate_oid,
};

pub fn validate_request_id(id: &str) -> Result<(), CoreError> {
    validate_id(id, "request ID").map_err(|mut error| {
        error.code = "invalid_request_id".into();
        error
    })
}

/// The most operations one tool-batch record names.
pub const MAX_BATCH_OPERATIONS: usize = 64;

/// Conflicting files one landing attempt records, at most.
pub(crate) const MAX_CONFLICT_PATHS: usize = 64;

pub(crate) fn ensure(ok: bool, code: &str, message: &str) -> Result<(), CoreError> {
    if ok {
        Ok(())
    } else {
        Err(error(code, message))
    }
}

fn check_token(
    value: &str,
    max: usize,
    allowed: impl Fn(u8) -> bool,
    code: &str,
    message: &str,
) -> Result<(), CoreError> {
    ensure(
        !value.is_empty() && value.len() <= max && value.bytes().all(allowed),
        code,
        message,
    )
}

fn collect_unique(
    items: &[String],
    max: usize,
    too_many: (&str, &str),
    validate: impl Fn(&str) -> Result<(), CoreError>,
) -> Result<Vec<String>, CoreError> {
    let mut unique = BTreeSet::new();
    for item in items {
        validate(item)?;
        unique.insert(item.clone());
        ensure(unique.len() <= max, too_many.0, too_many.1)?;
    }
    Ok(unique.into_iter().collect())
}

fn is_branch_ref(reference: &str, allow_head: bool) -> bool {
    reference.len() <= 512
        && !reference.chars().any(char::is_control)
        && ((allow_head && reference == "HEAD")
            || reference
                .strip_prefix("refs/heads/")
                .is_some_and(|name| !name.is_empty()))
}

fn child_subpath<'a>(parent: &str, child: &'a str) -> Option<&'a str> {
    let rest = child.strip_prefix(parent)?;
    if parent.ends_with('/') {
        Some(rest)
    } else {
        rest.strip_prefix('/')
    }
}

/// A host's error type, such as Claude Code's `rate_limit`: 1 to 40
/// lower-case ASCII letters and underscores. Never free text.
pub(crate) fn validate_failure(failure: &str) -> Result<(), CoreError> {
    check_token(
        failure,
        40,
        |b| b.is_ascii_lowercase() || b == b'_',
        "invalid_failure",
        "A stop failure is the host's error type: 1 to 40 lower-case letters or underscores",
    )
}

pub(crate) fn validate_batch(operation_ids: &[String], calls: u32) -> Result<(), CoreError> {
    let distinct: BTreeSet<&String> = operation_ids.iter().collect();
    ensure(
        !operation_ids.is_empty()
            && operation_ids.len() <= MAX_BATCH_OPERATIONS
            && distinct.len() == operation_ids.len()
            && (calls as usize) >= operation_ids.len()
            && operation_ids
                .iter()
                .all(|id| validate_id(id, "operation ID").is_ok()),
        "invalid_batch",
        "A tool batch names 1 to 64 distinct operation IDs and at least as many calls",
    )
}

pub(crate) fn validate_id(id: &str, label: &str) -> Result<(), CoreError> {
    check_token(
        id,
        128,
        |b| b.is_ascii_alphanumeric() || b"._-".contains(&b),
        "invalid_id",
        &format!(
            "{label} must contain 1 to 128 ASCII letters, digits, dots, underscores or hyphens"
        ),
    )
}

pub(crate) fn validate_tool_identity(operation: &ToolIdentity) -> Result<(), CoreError> {
    validate_id(&operation.operation_id, "operation ID")?;
    validate_id(&operation.source, "observation source")?;
    validate_id(&operation.tool, "tool name")?;
    ensure(
        is_hex_digest(&operation.input_digest, 64),
        "invalid_input_digest",
        "Tool input digest must contain exactly 64 hexadecimal characters",
    )
}

pub(crate) fn is_hex_digest(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn validate_relative_path(path: &str) -> Result<(), CoreError> {
    ensure(
        !path.is_empty()
            && path.len() <= 512
            && !path.contains(['\\', '\0'])
            && !path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == ".."),
        "invalid_path",
        "Each file key must be a relative path of at most 512 bytes without empty, dot or parent components, backslashes or NUL",
    )
}

/// The files a landing attempt that did not combine names: file keys, at
/// most `MAX_CONFLICT_PATHS` of them.
pub(crate) fn validate_conflict_paths(paths: &[String]) -> Result<(), CoreError> {
    ensure(
        paths.len() <= MAX_CONFLICT_PATHS,
        "too_many_paths",
        "A landing attempt records at most 64 conflicting paths; record the first 64",
    )?;
    paths
        .iter()
        .try_for_each(|path| validate_relative_path(path))
}

pub(crate) fn normalized_paths(paths: &[String]) -> Result<Vec<String>, CoreError> {
    ensure(
        !paths.is_empty(),
        "invalid_path",
        "Specify at least one normalized relative file path",
    )?;
    collect_unique(
        paths,
        64,
        (
            "too_many_paths",
            "A command can name at most 64 unique file paths; split independent work into separate operations",
        ),
        validate_relative_path,
    )
}

/// Prompt target paths, sorted and without repeats: 1 to
/// `MAX_PROMPT_TARGETS` normalized relative paths.
pub(crate) fn prompt_target_paths(paths: &[String]) -> Result<Vec<String>, CoreError> {
    let paths = normalized_paths(paths)?;
    ensure(
        paths.len() <= MAX_PROMPT_TARGETS,
        "too_many_paths",
        &format!("A prompt names at most {MAX_PROMPT_TARGETS} target paths"),
    )?;
    Ok(paths)
}

/// Presence paths, sorted and without repeats: 1 to `PRESENCE_PATHS`
/// normalized relative paths, for a search or a shell command.
pub(crate) fn presence_paths(
    kind: PresenceKind,
    paths: &[String],
) -> Result<Vec<String>, CoreError> {
    ensure(
        kind != PresenceKind::Read,
        "invalid_presence",
        "A read is recorded as an observed source version, not as presence",
    )?;
    let paths = normalized_paths(paths)?;
    ensure(
        paths.len() <= PRESENCE_PATHS,
        "too_many_paths",
        &format!("A presence record names at most {PRESENCE_PATHS} paths"),
    )?;
    Ok(paths)
}

pub(crate) fn validate_presence_setting(setting: &PresenceSetting) -> Result<(), CoreError> {
    ensure(
        (MIN_PRESENCE_WINDOW_MS..=BRIEF_HORIZON_MS).contains(&setting.window_ms),
        "invalid_limit",
        "A presence window is between 1 and 30 minutes",
    )
}

pub(crate) fn normalized_related_ids(ids: &[String]) -> Result<Vec<String>, CoreError> {
    collect_unique(
        ids,
        64,
        (
            "too_many_related_operations",
            "A disk observation may correlate at most 64 distinct operations",
        ),
        |id| validate_id(id, "related operation ID"),
    )
}

pub(crate) fn validate_fact_header(
    state: &State,
    observation_id: &str,
    workspace_id: &str,
    generation: u64,
) -> Result<(), CoreError> {
    validate_request_id(observation_id)?;
    validate_id(workspace_id, "workspace ID")?;
    ensure(
        state.workspaces.contains_key(workspace_id),
        "workspace_not_found",
        "Observation workspace is not registered; register it before recording facts",
    )?;
    ensure(
        generation == state.generation,
        "invalid_event",
        "Observation must belong to the current daemon generation",
    )
}

fn validate_file_state(state: &FileState) -> Result<(), CoreError> {
    match state {
        FileState::Present { digest, .. } => ensure(
            is_hex_digest(digest, 64),
            "invalid_content_digest",
            "Observed file content digest must contain exactly 64 hexadecimal characters",
        ),
        FileState::Missing => Ok(()),
    }
}

/// Validate a prepared workspace-relative file key and its observed version.
/// Full snapshot projections use the same rules even for clean or unchanged
/// files, so an accepted baseline cannot become impossible to update later.
pub fn validate_observed_file(path: &str, version: &FileState) -> Result<(), CoreError> {
    validate_relative_path(path)?;
    validate_file_state(version)
}

pub(crate) fn validate_disk_observation(
    state: &State,
    observation: &DiskObservation,
) -> Result<(), CoreError> {
    validate_fact_header(
        state,
        &observation.observation_id,
        &observation.workspace_id,
        observation.generation,
    )?;
    validate_observed_file(&observation.path, &observation.after)?;
    if let Some(before) = &observation.before {
        validate_file_state(before)?;
    }
    ensure(
        normalized_related_ids(&observation.related_operation_ids)?
            == observation.related_operation_ids,
        "invalid_event",
        "Related operation IDs in an event must already be sorted and unique",
    )
}

pub(crate) fn validate_branch_observation(
    state: &State,
    observation: &BranchObservation,
) -> Result<(), CoreError> {
    validate_fact_header(
        state,
        &observation.observation_id,
        &observation.workspace_id,
        observation.generation,
    )?;
    ensure(
        is_branch_ref(&observation.branch_ref, true),
        "invalid_branch_ref",
        "Branch reference must be HEAD or a nonempty refs/heads/ name, at most 512 bytes without control characters",
    )?;
    let tip = observation.tip()?;
    for oid in tip.iter().flat_map(|tip| [tip.head_oid, tip.tree_oid]) {
        ensure(
            is_hex_digest(oid, 40) || is_hex_digest(oid, 64),
            "invalid_git_oid",
            "Observed Git object IDs must contain 40 or 64 hexadecimal characters",
        )?;
    }
    Ok(())
}

/// A host's command-line name: lower-case letters and hyphens, as the
/// adapters name them (`claude-code`, `antigravity`).
pub(crate) fn validate_host_name(host: &str) -> Result<(), CoreError> {
    check_token(
        host,
        32,
        |b| b.is_ascii_lowercase() || b == b'-',
        "invalid_hosts",
        "a host name is 1 to 32 lower-case letters and hyphens",
    )
}

pub(crate) fn validate_coverage(coverage: &ScanCoverage) -> Result<(), CoreError> {
    for (paths, count) in [
        (&coverage.too_large_paths, coverage.too_large),
        (&coverage.submodule_paths, coverage.submodules),
        (&coverage.unreadable_paths, coverage.unreadable),
    ] {
        ensure(
            paths.len() <= COVERAGE_PATHS && (paths.len() as u64) <= count,
            "invalid_coverage",
            "A coverage record names at most 8 paths per reason, and no more than it counts",
        )?;
        paths
            .iter()
            .try_for_each(|path| validate_relative_path(path))?;
    }
    Ok(())
}

pub(crate) fn validate_checkout(state: &State, change: &CheckoutChange) -> Result<(), CoreError> {
    validate_fact_header(
        state,
        &change.change_id,
        &change.workspace_id,
        change.generation,
    )?;
    validate_checkout_state(
        [&change.from_branch, &change.to_branch],
        [&change.from_head, &change.to_head],
    )?;
    ensure(
        change.from_branch != change.to_branch
            || change.from_head != change.to_head
            || change.files != 0,
        "invalid_checkout",
        "A checkout change needs a different branch or HEAD, or changed files",
    )
}

pub(crate) fn validate_checkout_run(state: &State, run: &CheckoutRun) -> Result<(), CoreError> {
    validate_fact_header(state, &run.run_id, &run.workspace_id, run.generation)?;
    ensure(
        state
            .sessions
            .get(&run.session_id)
            .is_some_and(|session| session.workspace_id == run.workspace_id),
        "unknown_session",
        "A checkout run names a session registered in its workspace",
    )?;
    validate_checkout_state([&run.to_branch], [&run.to_head])?;
    ensure(
        run.command.as_ref().is_none_or(|command| {
            command.len() <= MAX_CHECKOUT_COMMAND_BYTES && !command.chars().any(char::is_control)
        }),
        "invalid_command",
        "A checkout run's command is at most 256 bytes without control characters",
    )?;
    ensure(
        run.started_ms <= run.finished_ms,
        "invalid_event",
        "A checkout run cannot start after it finished",
    )
}

/// Branches are nonempty `refs/heads/` names; heads are Git object IDs.
fn validate_checkout_state<const B: usize, const H: usize>(
    branches: [&Option<String>; B],
    heads: [&Option<String>; H],
) -> Result<(), CoreError> {
    for reference in branches.into_iter().flatten() {
        ensure(
            is_branch_ref(reference, false),
            "invalid_branch_ref",
            "A checkout branch is a nonempty refs/heads/ name, at most 512 bytes without control characters",
        )?;
    }
    heads
        .into_iter()
        .flatten()
        .try_for_each(|oid| validate_oid(oid))
}

pub(crate) fn validate_canonical_paths(paths: &[String]) -> Result<(), CoreError> {
    ensure(
        normalized_paths(paths)? == paths,
        "invalid_event",
        "Event file keys must already be sorted and unique",
    )
}

pub(crate) fn validate_summary(summary: &str) -> Result<(), CoreError> {
    ensure(
        summary.len() <= MAX_INTENT_SUMMARY_BYTES,
        "invalid_summary",
        &format!(
            "Intent summary exceeds {MAX_INTENT_SUMMARY_BYTES} UTF-8 bytes; shorten the summary"
        ),
    )
}

pub(crate) fn validate_workspace(state: &State, workspace: &Workspace) -> Result<(), CoreError> {
    validate_id(&workspace.workspace_id, "workspace ID")?;
    ensure(
        !workspace.root.is_empty() && !workspace.root.contains('\0'),
        "invalid_root",
        "Workspace root must be a nonempty canonical path without NUL",
    )?;
    ensure(
        normalized_workspace_links(&workspace.verified_overlaps)? == workspace.verified_overlaps,
        "invalid_event",
        "Verified workspace overlaps must already be sorted and unique",
    )?;
    validate_workspace_link_targets(
        state,
        &workspace.workspace_id,
        &workspace.root,
        &workspace.verified_overlaps,
    )?;
    if let Some(existing) = state.workspaces.get(&workspace.workspace_id) {
        ensure(
            existing.root == workspace.root
                && existing.verified_overlaps == workspace.verified_overlaps,
            "workspace_conflict",
            "Workspace ID is already bound to a different canonical root or verification record; use its existing registration",
        )?;
    }
    let unverified_overlap = state.workspaces.values().any(|existing| {
        existing.workspace_id != workspace.workspace_id
            && roots_overlap(&existing.root, &workspace.root)
            && (existing.root == workspace.root
                || (workspace
                    .verified_overlaps
                    .binary_search(&existing.workspace_id)
                    .is_err()
                    && existing
                        .verified_overlaps
                        .binary_search(&workspace.workspace_id)
                        .is_err()))
    });
    ensure(
        !unverified_overlap,
        "workspace_conflict",
        "This root overlaps another workspace without a verified distinct worktree boundary; reuse its registered ID",
    )?;
    if !state.workspaces.contains_key(&workspace.workspace_id) {
        validate_no_parent_claims(state, workspace)?;
    }
    Ok(())
}

fn validate_no_parent_claims(state: &State, workspace: &Workspace) -> Result<(), CoreError> {
    for lease in state.leases.values() {
        if lease.status != LeaseStatus::Active || lease.generation != state.generation {
            continue;
        }
        let Some(parent) = state.workspaces.get(&lease.workspace_id) else {
            continue;
        };
        ensure(
            roots_overlap(&parent.root, &workspace.root)
                || workspace
                    .verified_overlaps
                    .binary_search(&parent.workspace_id)
                    .is_err(),
            "workspace_in_use",
            "A current admission in a workspace this root overlaps through a link may cover it; complete it or wait for expiry, then start a new registration attempt with a new request ID",
        )?;
        let Some(child_key) = child_subpath(&parent.root, &workspace.root)
            .map(|rest| rest.trim_end_matches('/'))
            .filter(|key| !key.is_empty())
        else {
            continue;
        };
        ensure(
            !lease
                .paths
                .iter()
                .any(|path| path == child_key || child_subpath(child_key, path).is_some()),
            "workspace_in_use",
            "A current parent-workspace admission covers this subtree; complete it or wait for expiry, then start a new registration attempt with a new request ID",
        )?;
    }
    Ok(())
}

pub(crate) fn normalized_workspace_links(ids: &[String]) -> Result<Vec<String>, CoreError> {
    collect_unique(
        ids,
        64,
        (
            "too_many_verified_overlaps",
            "A workspace registration can verify at most 64 distinct overlapping workspaces",
        ),
        |id| validate_id(id, "verified workspace ID"),
    )
}

pub(crate) fn validate_workspace_link_targets(
    state: &State,
    workspace_id: &str,
    root: &str,
    ids: &[String],
) -> Result<(), CoreError> {
    for id in ids {
        let other = state.workspaces.get(id).ok_or_else(|| {
            error(
                "invalid_workspace_verification",
                "A verified overlap must name an already registered workspace",
            )
        })?;
        ensure(
            id != workspace_id && other.root != root,
            "invalid_workspace_verification",
            "Verified overlaps must name distinct physical roots; identical roots must share one workspace ID",
        )?;
    }
    Ok(())
}

// The adapter supplies physical canonical roots. This lexical slash-component
// check is an additional guard; platform-specific alias checks belong there.
fn roots_overlap(a: &str, b: &str) -> bool {
    a == b || child_subpath(a, b).is_some() || child_subpath(b, a).is_some()
}

pub(crate) fn validate_session_registration(
    state: &State,
    session: &Session,
) -> Result<(), CoreError> {
    validate_id(&session.session_id, "session ID")?;
    validate_id(&session.workspace_id, "workspace ID")?;
    ensure(
        state.workspaces.contains_key(&session.workspace_id),
        "workspace_not_found",
        "Workspace is not registered; register it before attaching a session",
    )?;
    ensure(
        session.generation == state.generation,
        "invalid_event",
        "Session registration must use the current daemon generation",
    )?;
    if let Some(parent) = &session.parent {
        validate_id(parent, "parent session ID")?;
        ensure(
            *parent != session.session_id,
            "invalid_session",
            "A session cannot be its own parent; leave the parent out for a top-level session",
        )?;
    }
    if let Some(existing) = state.sessions.get(&session.session_id) {
        ensure(
            existing.workspace_id == session.workspace_id,
            "session_conflict",
            "Session ID is already bound to a different workspace; use a new session ID",
        )?;
    }
    Ok(())
}

pub(crate) fn validate_session_liveness(
    state: &State,
    liveness: &SessionLiveness,
    exited: Option<&crate::ProcessIdentity>,
) -> Result<(), CoreError> {
    known_session(state, &liveness.session_id)?;
    ensure(
        liveness.process.pid != 0,
        "invalid_process_identity",
        "Process identity requires a positive PID and an OS boot/start token",
    )?;
    validate_id(&liveness.process.start_token, "process start token")?;
    ensure(
        liveness.generation == state.generation,
        "invalid_event",
        "Liveness observations must use the current daemon generation",
    )?;
    let current = state
        .session_liveness
        .get(&liveness.session_id)
        .filter(|current| current.generation == state.generation);
    if let Some(exited) = exited {
        current_session(state, &liveness.session_id)?;
        ensure(
            current.is_some()
                && *exited != liveness.process
                && liveness.status == crate::LivenessStatus::Alive,
            crate::ErrorCode::InvalidEvent.as_str(),
            "A resume must replace a bound process with a different live process",
        )?;
    }
    if let Some(current) = current {
        let replaces_exited = exited.is_none()
            && current.status == crate::LivenessStatus::Exited
            && liveness.status == crate::LivenessStatus::Alive;
        ensure(
            replaces_exited || &current.process == exited.unwrap_or(&liveness.process),
            "process_identity_mismatch",
            "This session already names a different process incarnation in this generation; do not reuse its process identity",
        )?;
        ensure(
            liveness.observed_at_ms >= current.observed_at_ms,
            "stale_liveness_observation",
            "A liveness observation cannot replace newer evidence in the same generation",
        )?;
    }
    Ok(())
}

pub(crate) fn known_session<'a>(
    state: &'a State,
    session_id: &str,
) -> Result<&'a Session, CoreError> {
    validate_id(session_id, "session ID")?;
    state.sessions.get(session_id).ok_or_else(|| {
        error(
            "session_not_found",
            "Session is not registered; attach it to a workspace first",
        )
    })
}

pub(crate) fn current_session<'a>(
    state: &'a State,
    session_id: &str,
) -> Result<&'a Session, CoreError> {
    let session = known_session(state, session_id)?;
    ensure(
        session.generation == state.generation,
        "stale_session",
        "Session belongs to a previous daemon generation; register it again to reattach",
    )?;
    Ok(session)
}

pub(crate) fn error(code: &str, message: &str) -> CoreError {
    CoreError {
        code: code.into(),
        message: message.into(),
    }
}

impl crate::AttemptResult {
    /// Sorted, deduplicated valid conflict paths, capped at `MAX_CONFLICT_PATHS`.
    pub fn not_combinable(paths: &[String]) -> Self {
        let mut paths: Vec<String> = paths
            .iter()
            .filter(|p| validate_relative_path(p).is_ok())
            .cloned()
            .collect();
        paths.sort();
        paths.dedup();
        paths.truncate(MAX_CONFLICT_PATHS);
        Self::NotCombinable { paths }
    }
}
