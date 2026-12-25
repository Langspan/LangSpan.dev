//! Workspaces and sessions.

use langspan_core::{WorkspaceEnding, WorkspaceSummary};

/// The context a session's hooks added, in bytes and estimated tokens
/// (issue #222).
pub(super) fn context_line(context: &langspan_core::ContextUse) -> String {
    let per_turn = context.bytes_per_turn();
    let tokens = langspan_core::ContextUse::estimated_tokens;
    format!(
        "Added context: {} bytes over {} turn(s), {per_turn} bytes (about {} tokens) per turn; the largest turn {} bytes (about {} tokens). Tokens are estimated at {} bytes each.",
        context.bytes,
        context.turns,
        tokens(per_turn),
        context.largest_turn_bytes,
        tokens(context.largest_turn_bytes),
        langspan_core::BYTES_PER_TOKEN
    )
}

pub(super) fn print_workspaces(workspaces: &[WorkspaceSummary], next: &Option<String>) {
    if workspaces.is_empty() {
        println!("No workspaces are registered.");
    }
    for workspace in workspaces {
        println!(
            "{} {:?}{}: {} current sessions, {} notes, {} pending messages",
            workspace.workspace_id,
            workspace.root,
            if workspace.root_exists {
                ""
            } else {
                " (root missing)"
            },
            workspace.sessions_current,
            workspace.notes,
            workspace.messages_pending,
        );
    }
    if let Some(next) = next {
        println!("More: langspan workspace list --after {next}");
    }
}

pub(super) fn print_workspace_removal(
    workspace_id: &str,
    applied: &bool,
    ending: &WorkspaceEnding,
) {
    let mut sessions = ending.sessions.join(", ");
    if ending.more_sessions > 0 {
        sessions.push_str(&format!(" and {} more", ending.more_sessions));
    }
    let ends = format!(
        "{} sessions{}, {} intents, {} notes, {} decisions, {} pending messages",
        ending.sessions.len() + ending.more_sessions as usize,
        if sessions.is_empty() {
            String::new()
        } else {
            format!(" ({sessions})")
        },
        ending.intents,
        ending.notes,
        ending.decisions,
        ending.messages_pending,
    );
    if *applied {
        println!(
            "Workspace {workspace_id} removed. Ended: {ends}. Its history stays in `langspan events`."
        );
    } else {
        println!(
            "Dry run, nothing changed. Removing workspace {workspace_id} would end: {ends}. Its history would stay in `langspan events`. Add --apply to remove it."
        );
    }
}
