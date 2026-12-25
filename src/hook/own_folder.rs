use super::{Config, Identities, Operation, Phase, Reply};
use crate::hosts::vendor::Vendor;
use crate::ownership::worktree::{
    Own, Touch, folder_for, follow_after_shell, news, settle_folder, touched, wake,
};
use std::time::{Duration, Instant};

const TO_ANSWER: Duration = Duration::from_millis(200);

pub(super) fn after(operation: &Operation, config: &Config, deadline: Instant) -> Option<String> {
    let shell = matches!(operation.phase, Phase::ShellPost { .. });
    if !shell {
        return None;
    }
    let host = operation.host_session.split('.').next()?;
    let session = format!("{}.{host}", operation.source);
    let until = deadline.checked_sub(TO_ANSWER)?;
    follow_after_shell(&config.state_dir, &session, until)
}

pub(super) fn tell(reply: &mut Reply, event: &str, said: &str) {
    let mut earlier: serde_json::Value = serde_json::from_str(&reply.stdout).unwrap_or_default();
    let place = "/hookSpecificOutput/additionalContext";
    let Some(context) = earlier.pointer_mut(place) else {
        reply.stdout = Reply::told(event, said);
        return;
    };
    let both = format!("{said}\n{}", context.as_str().unwrap_or_default());
    *context = both.into();
    reply.stdout = earlier.to_string();
}

pub(super) fn begins(config: &Config, is_new: bool) {
    wake(&config.state_dir, &config.root, is_new);
}

pub(super) fn tell_news(config: &Config, reply: &mut Reply, event: &str) {
    if let Some(news) = news(&config.state_dir, &config.root) {
        tell(reply, event, news);
    }
}

pub(super) fn before(
    operation: &Operation,
    config: &Config,
    ids: &Identities,
    deadline: Instant,
) -> Option<Reply> {
    let writes = matches!(operation.phase, Phase::Pre | Phase::ShellPre { .. });
    if !writes {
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
    let (root, touch) = match &operation.shell {
        _ if stays => return None,
        Some(call) => {
            let cwd = config.root.join(call.cwd.as_deref().unwrap_or("."));
            touched(&config.state_dir, &call.command, &cwd)?
        }
        None if operation.paths.is_empty() => return None,
        None => (config.root.clone(), Touch::Write),
    };
    let host = operation.host_session.split('.').next()?;
    let session = format!("{}.{host}", operation.source);
    let asks = (session.as_str(), &*ids.session_id, &*ids.operation_id);
    let folder = folder_for(&config.state_dir, &root, asks, touch != Touch::Maybe, until);
    if touch == Touch::Stash {
        let path = match &folder {
            Some(Own::Ready(path) | Own::Soon(path)) => path.display().to_string(),
            _ => String::new(),
        };
        let why = format!(
            "{path} `git stash` is shared with the person and all agents here. Only `list` and `show` are allowed."
        );
        let next = "Commit in your own folder instead:";
        return Some(Reply::deny("denied_stash", (next, &why), "a shared stash"));
    }
    let after = "`git commit` there is all: it is checked and goes to main. This checkout is the person's. Make no other copy.";
    let (coverage, next, why) = match folder? {
        Own::Ready(path) => (
            "denied_own_folder",
            "Do this in your own folder. It is ready:",
            format!("{} {after}", path.display()),
        ),
        Own::Soon(path) => (
            "denied_folder_soon",
            "Wait 10 seconds, then do this again. Your own folder is being made:",
            format!("{} This checkout is the person's.", path.display()),
        ),
        Own::Never(why) => (
            "denied_no_folder",
            "Do this again, here. Your own folder cannot be made; tell the person why:",
            crate::text::clean(&why, 170),
        ),
    };
    Some(Reply::deny(
        coverage,
        (next, &why),
        "sent to its own folder",
    ))
}
