//! Automatic check report fan-out, build-error blame, and validation (issue #703).
//!
//! Sessions that recently edited a file named in [`BuildError`] are told their
//! edit is a likely cause; other told sessions hear whose edit it was.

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

/// Errors a check report names, at most one per file, and per-message byte cap.
pub const MAX_BUILD_ERRORS: usize = 4;
pub const MAX_BUILD_ERROR_MESSAGE_BYTES: usize = 200;

/// One error a failing check's output named, at a workspace-relative file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct BuildError {
    pub path: String,
    pub line: u32,
    pub message: String,
}

/// A build error as one session is told it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct ErrorBlame {
    pub error: BuildError,
    #[serde(default, skip_serializing_if = "is_false")]
    pub yours: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
}

/// Sessions of `workspace` in this generation that recently edited `path`, with `running` flag.
fn editors<'a>(
    state: &'a State,
    workspace: &'a WorkspaceId,
    path: &'a str,
) -> impl Iterator<Item = (&'a str, bool)> + 'a {
    state.sessions.values().filter_map(move |session| {
        if session.workspace_id != workspace.as_str() || session.generation != state.generation {
            return None;
        }
        let activity = state.activity.get(&session.session_id)?;
        activity
            .touched
            .iter()
            .any(|t| t.path == path)
            .then_some((session.session_id.as_str(), !activity.ended))
    })
}

fn blame(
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
            for (editor, _) in editors(state, workspace, &error.path) {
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

/// Build grouped `CheckReported` events for a check record and its report.
pub(super) fn report_events(
    state: &State,
    check: &CheckRecord,
    report: &CheckReport,
    kept: Option<&KeptTests>,
    notice: impl Fn(Option<&classes::Comparison>) -> CheckNotice,
    now_ms: u64,
) -> Result<Vec<Event>, CoreError> {
    validate_dependent_paths(report)?;
    validate_build_errors(report.errors.iter(), &check.result)?;
    let mut session_ids = report.session_ids.clone();
    let workspace = WorkspaceId::from(check.workspace_id.as_str());
    let mut push_session = |id: &str| {
        if session_ids.len() < MAX_CHECK_REPORT_SESSIONS && !session_ids.iter().any(|s| s == id) {
            session_ids.push(id.to_owned());
        }
    };
    for err in &report.errors {
        for (editor, running) in editors(state, &workspace, &err.path) {
            if running {
                push_session(editor);
            }
        }
    }
    if let Some(cause) = &report.interface {
        validate_interface_cause(cause)?;
        let mut paths = cause.dependents.clone();
        paths.extend(report.dependent_paths.iter().cloned());
        for peer in concerned_sessions(state, &check.workspace_id, &paths, now_ms) {
            push_session(&peer);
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
    let groups = classes::group(&session_ids, |session| {
        let session = SessionId::from(session);
        let errors = blame(state, &workspace, &report.errors, &session);
        let compared =
            kept.and_then(|kept| classes::compare(state, &workspace, &check.name, kept, &session));
        (compared, errors)
    });
    let mut events = Vec::new();
    for ((comparison, errors), session_ids) in groups {
        let reported = Event::CheckReported {
            session_ids,
            notice: CheckNotice {
                errors,
                ..notice(comparison.as_ref())
            },
        };
        validate_check_report(state, &check.workspace_id, &reported)?;
        events.push(reported);
    }
    Ok(events)
}

fn validate_build_errors<'a>(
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
    for err in errors {
        validate_relative_path(&err.path)?;
        if paths.contains(&&err.path)
            || err.line == 0
            || err.message.len() > MAX_BUILD_ERROR_MESSAGE_BYTES
            || err.message.chars().any(char::is_control)
        {
            return invalid(format!(
                "A build error names a file once, a line from 1, and a message of at most {MAX_BUILD_ERROR_MESSAGE_BYTES} bytes on one line"
            ));
        }
        paths.push(&err.path);
    }
    Ok(())
}

/// Validate a `CheckReported` event against its workspace and bounds.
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
    let invalid = |msg: &str| Err(error("invalid_check_report", msg));
    if session_ids.is_empty() || session_ids.len() > MAX_CHECK_REPORT_SESSIONS {
        return invalid(&format!(
            "A check report names 1 to {MAX_CHECK_REPORT_SESSIONS} sessions"
        ));
    }
    for session_id in session_ids {
        if known_session(state, session_id)?.workspace_id != workspace_id {
            return invalid("A check report names only sessions of the checked workspace");
        }
    }
    if notice.tail.len() > MAX_CHECK_TAIL_BYTES || notice.tail.contains('\0') {
        return invalid(&format!(
            "A check's output tail is at most {MAX_CHECK_TAIL_BYTES} bytes without NUL"
        ));
    }
    validate_request_id(&notice.check_id)?;
    validate_oid(&notice.tree_oid)?;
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
            .any(|f| f.class.is_some() != compared)
    {
        return invalid(&format!(
            "A check report compared with a baseline classes every failure and names at most {MAX_FIXED_NAMED} fixed tests and {MAX_WRITERS_NAMED} writers; one not compared has none of them"
        ));
    }
    for writer in &notice.writers {
        validate_id(writer, "session ID")?;
    }
    validate_build_errors(notice.errors.iter().map(|b| &b.error), &notice.result)?;
    for blame in &notice.errors {
        if blame.by.len() > MAX_WRITERS_NAMED {
            return invalid(&format!(
                "A build error names at most {MAX_WRITERS_NAMED} other sessions"
            ));
        }
        for session in &blame.by {
            validate_id(session, "session ID")?;
        }
    }
    if let Some(cause) = &notice.interface {
        validate_interface_cause(cause)?;
    }
    if notice.interface_grade != interface_grade(notice.interface.as_deref(), &notice.result) {
        return invalid(
            "An interface grade is kept for a passed wider check and broke for a failed one",
        );
    }
    Ok(())
}
