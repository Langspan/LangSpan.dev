//! Prepare the graph and delivery inputs for a briefing.
use super::{brief_inflight, mentioned_anchors};
use crate::daemon::unix::{RECENT_WINDOW_MS, now_ms};
use langspan_core::{Command, State};

/// `Brief` with what the index finds in flight in other worktrees for
/// the session's own files. An index that cannot be read leaves it out.
pub(in crate::daemon) fn prepare_brief(
    state_dir: &std::path::Path,
    state: &State,
    graph: Option<&crate::graph::Index>,
    command: &Command,
) -> Command {
    let Command::Brief {
        session_id,
        max_peers,
        deliver,
        mid_turn,
        left,
        recent,
        recent_window_ms,
        mcp,
        changes_only,
        confirm,
        confirm_messages,
        confirm_inflight,
        remote_messages,
    } = command
    else {
        return command.clone();
    };
    let concern = langspan_core::briefing_concern(state, session_id, now_ms());
    let indexed = graph
        .zip(concern.as_ref())
        .filter(|(_, (_, paths))| !paths.is_empty());
    let (mut inflight, inflight_partial) = indexed
            .and_then(|(graph, (workspace_id, concerned))| {
                brief_inflight(graph, state, session_id, workspace_id, concerned)
                .inspect_err(|error| {
                    eprintln!(
                        "{}",
                        serde_json::json!({"level":"warn","event":"inflight_unavailable","detail":error.to_string()})
                    );
                })
                .ok()
            })
            .unwrap_or_default();
    let mentioned = indexed
            .and_then(|(graph, (workspace_id, concerned))| {
                mentioned_anchors(graph, state, workspace_id, concerned)
                    .inspect_err(|error| {
                        eprintln!(
                            "{}",
                            serde_json::json!({"level":"warn","event":"note_mentions_unavailable","detail":error.to_string()})
                        );
                    })
                    .ok()
            })
            .unwrap_or_default();
    let defer_legacy = crate::briefing::output::defer_legacy(
        state_dir,
        state,
        session_id,
        *deliver,
        *confirm_messages,
        !inflight.is_empty(),
    );
    if defer_legacy {
        inflight.clear();
    }
    Command::BriefPrepared {
        session_id: session_id.clone(),
        max_peers: *max_peers,
        deliver: *deliver,
        mid_turn: *mid_turn,
        recent: *recent,
        // A start uses the daemon's configured window (roadmap C3).
        recent_window_ms: if *recent {
            RECENT_WINDOW_MS.get().copied()
        } else {
            *recent_window_ms
        },
        mcp: *mcp,
        left: left.clone(),
        changes_only: *changes_only,
        confirm: *confirm,
        confirm_messages: *confirm_messages,
        confirm_inflight: *confirm_inflight,
        defer_messages: defer_legacy,
        remote_messages: *remote_messages,
        inflight,
        inflight_partial,
        mentioned,
        typed: crate::daemon::typed_mentions::typed_mentions(state, graph, session_id, now_ms()),
    }
}
