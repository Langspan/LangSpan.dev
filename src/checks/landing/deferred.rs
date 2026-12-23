//! Landings an earlier version held under `land-queue/` until a promotion
//! passed. LangSpan no longer promotes, so nothing would ever run them: the
//! next landing tells each one's session to land its commits again and takes
//! the file away.

use super::batch::tell;
use crate::store::land_queue::waiting;

pub(super) fn release(state_dir: &std::path::Path) {
    let held = waiting(state_dir);
    if held.is_empty() {
        return;
    }
    let sessions = crate::ipc::client::status_from(state_dir, &["sessions"]).ok();
    for (path, entry) in held {
        let commits = entry.commits.join(" ");
        crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message":
            format!("released session {}'s landing of {commits}, held for a promotion LangSpan no longer runs", entry.session)}));
        let workspace = entry.submitted_workspace.or_else(|| {
            let (state, _) = sessions.as_ref()?;
            let session = state.sessions().get(entry.session.as_str())?;
            Some(session.workspace_id.clone())
        });
        if let Some(workspace) = workspace {
            let text = format!(
                "Your held landing of {} commit(s) did not run: LangSpan no longer promotes an integration branch, so no promotion will release it. Land again: `langspan land {commits}`.",
                entry.commits.len()
            );
            tell(
                state_dir,
                &workspace,
                &entry.session,
                text,
                &path.to_string_lossy(),
            );
        }
        let _ = std::fs::remove_file(path);
    }
}
