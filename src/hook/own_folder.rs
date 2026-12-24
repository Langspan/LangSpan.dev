use super::{Config, Identities, Operation, Phase, Reply};
use crate::hosts::vendor::Vendor;
use crate::ownership::worktree::{Own, folder_for, settle_folder};
use std::time::{Duration, Instant};

const TO_ANSWER: Duration = Duration::from_millis(200);

pub(super) fn before(
    operation: &Operation,
    config: &Config,
    ids: &Identities,
    deadline: Instant,
) -> Option<Reply> {
    let writes = matches!(operation.phase, Phase::Pre | Phase::ShellPre { .. });
    if !writes || !config.user_level {
        return None;
    }
    let until = deadline.checked_sub(TO_ANSWER)?;
    if let Some(why) = settle_folder(&config.state_dir, &config.root, until) {
        let next = "Git was cut off in this folder. Look at `git status`, then go on.";
        return Some(Reply::deny(
            "denied_cut_off",
            (next, &why),
            "a cut-off move",
        ));
    }
    let stays = Vendor::from_name(&operation.source);
    let stays = stays.is_some_and(Vendor::writes_only_in_its_checkout);
    let shell = operation.shell.as_ref();
    let unknown = matches!(
        operation.phase,
        Phase::ShellPre {
            unknown: Some(_),
            ..
        }
    );
    let may = unknown && !shell.is_some_and(|call| crate::shell::only_looks(&call.command));
    if operation.paths.is_empty() && !may || stays {
        return None;
    }
    let host = operation.host_session.split('.').next()?;
    let session = format!("{}.{host}", operation.source);
    let asks = (session.as_str(), &*ids.session_id, &*ids.operation_id);
    let (coverage, next, path) = match folder_for(&config.state_dir, &config.root, asks, until)? {
        Own::Ready(path) => (
            "denied_own_folder",
            "Do this, and everything from now on, in your own folder. It is ready:",
            path,
        ),
        Own::Soon(path) => (
            "denied_folder_soon",
            "Wait 10 seconds, then do this again. Your own folder is being made:",
            path,
        ),
    };
    let why = format!(
        "{} This checkout is the person's. A plain `git commit` there finishes a piece. Set up nothing else and make no other copy.",
        path.display()
    );
    Some(Reply::deny(
        coverage,
        (next, &why),
        "sent to its own folder",
    ))
}
