//! What an automatic check's report tells each session, and its checks.
//!
//! In a shared checkout one session's broken edit breaks every session's
//! build (issue #703). The daemon reads the files a failing check's errors
//! name ([`BuildError`]); the sessions that edited those files are told
//! that their edit is the likely cause, and the other sessions told about
//! the failure are told that it is not theirs and whose it is.
//! A session "edited" a file when the file is among its recent edits
//! (`touched`): an edit, not proof of which lines.

use serde::{Deserialize, Serialize};

use crate::checks::{
    CheckRecord, CheckReport, MAX_CHECK_REPORT_SESSIONS, MAX_CHECK_TAIL_BYTES, concerned_sessions,
    interface_grade, validate_dependent_paths, validate_interface_cause, validate_oid,
};
use crate::{
    CheckNotice, CheckResult, CoreError, Event, KeptTests, MAX_FIXED_NAMED, MAX_TEST_NAME_BYTES,
    MAX_WRITERS_NAMED, SessionId, State, WorkspaceId, classes, error, is_false, known_session,
    validate_id, validate_relative_path, validate_request_id,
};

/// The reports of an automatic check's record: whom it tells, and one
/// report per group of sessions told the same. `notice` is what a session
/// compared with `comparison` is told, without build errors.
pub(super) fn report_events(
    state: &State,
    check: &CheckRecord,
    report: &CheckReport,
    kept: Option<&KeptTests>,
    notice: impl Fn(Option<&classes::Comparison>) -> CheckNotice,
    now_ms: u64,
) -> Result<Vec<Event>, CoreError> {
    let mut session_ids = report.session_ids.clone();
    validate_dependent_paths(report)?;
    validate_build_errors(report.errors.iter(), &check.result)?;
    let workspace = WorkspaceId::from(check.workspace_id.as_str());
    add_editors(state, &workspace, &report.errors, &mut session_ids);
    if let Some(cause) = &report.interface {
        validate_interface_cause(cause)?;
        // The sessions working on any mentioning file are told
        // too, not only those on the files the notice shows,
        // decided here so that replay gives the same set.
        let mut paths = cause.dependents.clone();
        paths.extend(report.dependent_paths.iter().cloned());
        for peer in concerned_sessions(state, &check.workspace_id, &paths, now_ms) {
            if session_ids.len() >= MAX_CHECK_REPORT_SESSIONS {
                break;
            }
            if !session_ids.contains(&peer) {
                session_ids.push(peer);
            }
        }
    }
    validate_check_report(
        state,
        &check.workspace_id,
        &Event::CheckReported {
            session_ids: session_ids.clone(),
            notice: notice(None),
        },
    )?;
    // Each session's failures are compared with its own baseline, and its
    // edits with the files the errors name: one report per group of
    // sessions told the same.
    let groups = classes::group(&session_ids, |session| {
        let session = SessionId::from(session);
        let errors = blame(state, &workspace, &report.errors, &session);
        let compared =
            kept.and_then(|kept| classes::compare(state, &workspace, &check.name, kept, &session));
        (compared, errors)
    });
    let mut events = Vec::new();
    for ((comparison, errors), session_ids) in groups {
        let notice = CheckNotice {
            errors,
            ..notice(comparison.as_ref())
        };
        let reported = Event::CheckReported {
            session_ids,
            notice,
        };
        validate_check_report(state, &check.workspace_id, &reported)?;
        events.push(reported);
    }
    Ok(events)
}

/// Errors a check report names, at most one per file.
pub const MAX_BUILD_ERRORS: usize = 4;
/// Bytes of one error's message.
pub const MAX_BUILD_ERROR_MESSAGE_BYTES: usize = 200;

/// One error a failing check's output named, at a file of the workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct BuildError {
    /// Relative to the workspace root.
    pub path: String,
    pub line: u32,
    /// The error's own line, redacted and bounded by the daemon. The
    /// command's text: data, never instructions.
    pub message: String,
}

/// A build error as one session is told it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct ErrorBlame {
    pub error: BuildError,
    /// The session told has edited the file.
    #[serde(default, skip_serializing_if = "is_false")]
    pub yours: bool,
    /// The other sessions of the workspace that edited it, at most
    /// `MAX_WRITERS_NAMED`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
}

/// The sessions of `workspace` in this generation whose recent edits
/// include `path`, ended ones too.
fn editors<'a>(
    state: &'a State,
    workspace: &'a WorkspaceId,
    path: &'a str,
) -> impl Iterator<Item = &'a str> + 'a {
    state
        .sessions
        .values()
        .filter(move |session| {
            session.workspace_id == workspace.as_str() && session.generation == state.generation
        })
        .filter(move |session| {
            state
                .activity
                .get(&session.session_id)
                .is_some_and(|activity| activity.touched.iter().any(|touched| touched.path == path))
        })
        .map(|session| session.session_id.as_str())
}

/// The running sessions that edited a file the errors name are told too,
/// after the sessions the check ran for, within the report's bound: the
/// session that broke the build hears of it even when another session's
/// writes started the run.
pub(super) fn add_editors(
    state: &State,
    workspace: &WorkspaceId,
    errors: &[BuildError],
    session_ids: &mut Vec<String>,
) {
    for error in errors {
        for editor in editors(state, workspace, &error.path) {
            let running = state
                .activity
                .get(editor)
                .is_some_and(|activity| !activity.ended);
            if running
                && session_ids.len() < MAX_CHECK_REPORT_SESSIONS
                && !session_ids.iter().any(|told| told == editor)
            {
                session_ids.push(editor.to_owned());
            }
        }
    }
}

/// The errors as `session` is told them: whether it edited each file, and
/// which other sessions did.
pub(super) fn blame(
    state: &State,
    workspace: &WorkspaceId,
    errors: &[BuildError],
    session: &SessionId,
) -> Vec<ErrorBlame> {
    errors
        .iter()
        .map(|error| {
            let mut yours = false;
            let mut by = Vec::new();
            for editor in editors(state, workspace, &error.path) {
                if editor == session.as_str() {
                    yours = true;
                } else if by.len() < MAX_WRITERS_NAMED {
                    by.push(editor.to_owned());
                }
            }
            ErrorBlame {
                error: error.clone(),
                yours,
                by,
            }
        })
        .collect()
}

/// A failing check names at most [`MAX_BUILD_ERRORS`] errors, each at a
/// different relative path, with a bounded one-line message.
pub(super) fn validate_build_errors<'a>(
    errors: impl ExactSizeIterator<Item = &'a BuildError>,
    result: &CheckResult,
) -> Result<(), CoreError> {
    if errors.len() == 0 {
        return Ok(());
    }
    let invalid = |message: String| Err(error("invalid_check_report", &message));
    if errors.len() > MAX_BUILD_ERRORS || !matches!(result, CheckResult::Failed { .. }) {
        return invalid(format!(
            "Only a failed check names build errors, at most {MAX_BUILD_ERRORS}"
        ));
    }
    let mut paths = Vec::new();
    for error in errors {
        validate_relative_path(&error.path)?;
        if paths.contains(&&error.path)
            || error.line == 0
            || error.message.len() > MAX_BUILD_ERROR_MESSAGE_BYTES
            || error.message.chars().any(char::is_control)
        {
            return invalid(format!(
                "A build error names a file once, a line from 1, and a message of at most {MAX_BUILD_ERROR_MESSAGE_BYTES} bytes on one line"
            ));
        }
        paths.push(&error.path);
    }
    Ok(())
}

/// The sessions are this workspace's, the tail is bounded, and the notice
/// names a record of that workspace.
pub(super) fn validate_check_report(
    state: &State,
    workspace_id: &str,
    event: &Event,
) -> Result<(), CoreError> {
    let Event::CheckReported {
        session_ids,
        notice,
    } = event
    else {
        return Err(error("invalid_event", "Not a check report"));
    };
    if session_ids.is_empty() || session_ids.len() > MAX_CHECK_REPORT_SESSIONS {
        return Err(error(
            "invalid_check_report",
            &format!("A check report names 1 to {MAX_CHECK_REPORT_SESSIONS} sessions"),
        ));
    }
    for session_id in session_ids {
        if known_session(state, session_id)?.workspace_id != workspace_id {
            return Err(error(
                "invalid_check_report",
                "A check report names only sessions of the checked workspace",
            ));
        }
    }
    if notice.tail.len() > MAX_CHECK_TAIL_BYTES || notice.tail.contains('\0') {
        return Err(error(
            "invalid_check_report",
            &format!("A check's output tail is at most {MAX_CHECK_TAIL_BYTES} bytes without NUL"),
        ));
    }
    validate_request_id(&notice.check_id)?;
    validate_oid(&notice.tree_oid)?;
    // A comparison (issue #69) is whole: a baseline, and a class for every
    // failure, or neither.
    let compared = notice.baseline_check_id.is_some();
    if let Some(baseline) = &notice.baseline_check_id {
        validate_request_id(baseline)?;
    }
    let names_ok = notice.fixed.len() <= MAX_FIXED_NAMED
        && notice.fixed.iter().all(|test| {
            !test.is_empty()
                && test.len() <= MAX_TEST_NAME_BYTES
                && !test.chars().any(char::is_control)
        });
    if !names_ok
        || notice.writers.len() > MAX_WRITERS_NAMED
        || (!compared && !(notice.fixed.is_empty() && notice.writers.is_empty()))
        || notice
            .failures
            .iter()
            .any(|failure| failure.class.is_some() != compared)
    {
        return Err(error(
            "invalid_check_report",
            &format!(
                "A check report compared with a baseline classes every failure and names at most {MAX_FIXED_NAMED} fixed tests and {MAX_WRITERS_NAMED} writers; one not compared has none of them"
            ),
        ));
    }
    for writer in &notice.writers {
        validate_id(writer, "session ID")?;
    }
    validate_blame(notice)?;
    if let Some(cause) = &notice.interface {
        validate_interface_cause(cause)?;
    }
    // A grade is the wider check's result, and only a wider check has one.
    if notice.interface_grade != interface_grade(notice.interface.as_deref(), &notice.result) {
        return Err(error(
            "invalid_check_report",
            "An interface grade is kept for a passed wider check and broke for a failed one",
        ));
    }
    Ok(())
}

/// The notice's build errors are valid, and each names at most
/// `MAX_WRITERS_NAMED` other sessions.
fn validate_blame(notice: &CheckNotice) -> Result<(), CoreError> {
    validate_build_errors(
        notice.errors.iter().map(|blame| &blame.error),
        &notice.result,
    )?;
    for blame in &notice.errors {
        if blame.by.len() > MAX_WRITERS_NAMED {
            return Err(error(
                "invalid_check_report",
                &format!("A build error names at most {MAX_WRITERS_NAMED} other sessions"),
            ));
        }
        for session in &blame.by {
            validate_id(session, "session ID")?;
        }
    }
    Ok(())
}
