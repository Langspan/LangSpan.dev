//! Landings an earlier version held under `land-queue/` until a promotion
//! passed. LangSpan no longer promotes, so nothing would ever run them. The
//! next landing tells each one's session to land its commits again, and a
//! file goes only once its session was told or the person landing was shown
//! what is left.

use super::batch::tell;
use crate::store::land_queue::{Waiting, waiting};
use std::path::Path;

/// How many commits a message names, so it stays under the coordinator's
/// limit with the longest session ID.
const NAMED: usize = 6;

fn covers(commits: &[String], held: &Waiting) -> bool {
    let named = |held: &String| {
        commits
            .iter()
            .any(|commit| commit.len() >= 7 && held.starts_with(commit.as_str()))
    };
    !held.commits.is_empty() && held.commits.iter().all(named)
}

fn message(entry: &Waiting) -> String {
    let short: Vec<&str> = entry
        .commits
        .iter()
        .take(NAMED)
        .map(|oid| oid.get(..12).unwrap_or(oid))
        .collect();
    let more = match entry.commits.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Your held landing did not run and nothing will run it: LangSpan no longer promotes. Land its {} commit(s) again with `langspan land`, oldest first: {}{more}.",
        entry.commits.len(),
        short.join(" ")
    )
}

/// Take away `session`'s held landings (any session's, for `None`) that
/// `commits` covers: they landed, or a submission took them over.
pub(super) fn forget(state_dir: &Path, session: Option<&str>, commits: &[String]) {
    for (path, entry) in waiting(state_dir) {
        if session.is_none_or(|id| id == entry.session) && covers(commits, &entry) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Release every held landing that `landing`, the commits being landed now
/// or waiting to, doesn't cover. `shown` says a person reads this process's
/// log. A landing whose session can't be told stays until one does.
pub(super) fn release(state_dir: &Path, landing: &[String], shown: bool) {
    let mut held = waiting(state_dir);
    held.retain(|(_, entry)| !covers(landing, entry));
    if held.is_empty() {
        return;
    }
    let Ok((state, _)) = crate::ipc::client::status_from(state_dir, &["sessions"]) else {
        return;
    };
    for (path, entry) in held {
        let workspace = entry.submitted_workspace.clone().or_else(|| {
            let session = state.sessions().get(entry.session.as_str())?;
            Some(session.workspace_id.clone())
        });
        let told = workspace.map_or(Ok(false), |workspace| {
            let id = path.to_string_lossy();
            tell(state_dir, &workspace, &entry.session, message(&entry), &id)
        });
        let commits = entry.commits.join(" ");
        crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message": format!(
            "session {}'s landing, held for a promotion LangSpan no longer runs, did not run{}. Land it again: langspan land {commits}",
            entry.session,
            if matches!(told, Ok(true)) { "; the session was told" } else { ", and the session could not be told" }
        )}));
        if matches!(told, Ok(true)) || (shown && told.is_ok()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_fits_the_coordinators_limit_however_many_commits_were_held() {
        for count in [1, NAMED, NAMED + 1, 512] {
            let entry = Waiting {
                submitted_workspace: None,
                session: "s".repeat(128),
                commits: vec!["a".repeat(64); count],
                queued_ms: 1,
            };
            let text = message(&entry);
            assert!(text.len() <= langspan_core::MESSAGE_BYTES, "{text}");
            assert!(text.contains(&format!("{count} commit(s)")), "{text}");
        }
    }
}
