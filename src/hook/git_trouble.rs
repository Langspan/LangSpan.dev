//! Git trouble after a shell call (issue #83, ADR 0019): once the shell
//! post-hook has done its work, a Git conflict, rejected push or revert that
//! the command's result shows is recorded as `record_git_trouble`. Nothing
//! reaches the agent and nothing is held: the reply's context is the same
//! either way. The output is read in memory by `shell::git_trouble` and not
//! kept; the hook's log line names only the kind and the verb.

use super::*;
use langspan_core::GitTrouble;
use std::time::Duration;

/// Below this much time left, the trouble is not recorded: the shell
/// post-hook's own work comes first.
const RECORD_BUDGET: Duration = Duration::from_millis(100);

/// A finished shell command's result, as its host gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShellResult {
    /// `None` when the host does not say.
    pub exit: Option<i32>,
    pub output: String,
}

/// `execute`, then, for a finished shell call with a `result`, the Git
/// trouble it shows.
pub(crate) fn execute_shell(
    operation: Operation,
    config: &Config,
    deadline: Instant,
    result: Option<ShellResult>,
) -> Reply {
    let trouble = match (&operation.phase, &operation.shell, &result) {
        (Phase::ShellPost, Some(call), Some(result)) => {
            crate::shell::git_trouble(&call.command, result.exit, &result.output)
        }
        _ => None,
    };
    let Some(trouble) = trouble else {
        return execute(operation, config, deadline);
    };
    let ids = identities_for(
        &operation.source,
        &operation.host_session,
        &operation.tool_use_id,
    );
    let (source, parent) = (operation.source.clone(), operation.parent.clone());
    let mut reply = execute(operation, config, deadline);
    let session = Session::new(config, deadline, &source, parent.as_deref());
    let note = session.record_git_trouble(&ids, trouble);
    let note = match session.finish_batch() {
        Ok(()) => note,
        Err(failure) => format!(
            "; git trouble ({} in {}) not recorded: {}",
            trouble.kind.name(),
            trouble.verb.name(),
            failure_reply(failure).detail
        ),
    };
    reply.detail.push_str(&note);
    reply
}

impl Session<'_> {
    /// What to add to the hook's log detail.
    fn record_git_trouble(&self, ids: &Identities, trouble: GitTrouble) -> String {
        let named = format!("{} in {}", trouble.kind.name(), trouble.verb.name());
        if self.deadline.saturating_duration_since(Instant::now()) < RECORD_BUDGET {
            return format!(
                "; git trouble ({named}) not recorded: too little of the hook's time is left"
            );
        }
        if let Err(failure) = self.attach(ids) {
            return format!(
                "; git trouble ({named}) not recorded: {}",
                failure_reply(failure).detail
            );
        }
        // One tool call is one request, so a redelivered hook counts once.
        let request_id = wire_id(
            "git-trouble",
            &[self.source, &ids.session_id, &ids.operation_id],
        );
        let command = Command::RecordGitTrouble {
            session_id: ids.session_id.clone(),
            kind: trouble.kind,
            verb: trouble.verb,
        };
        match self.call(request_id, command) {
            Ok(Response {
                outcome: Outcome::GitTroubleRecorded { .. },
                ..
            }) => format!("; git trouble recorded ({named})"),
            Ok(other) => {
                format!("; git trouble ({named}) not recorded: unexpected outcome {other:?}")
            }
            Err(Failure::Rejected(message) | Failure::Transport(_, message)) => {
                format!("; git trouble ({named}) not recorded: {message}")
            }
        }
    }
}
