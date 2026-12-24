//! Prepare what the index adds to a briefing and to an admission.
use super::brief_inflight;
use crate::daemon::{Registration, unix::now_ms};
use langspan_core::{Command, Mentioned, State};
use std::collections::BTreeSet;

/// Which of `files` mention which of `names`, empty when the index cannot say.
fn mentioned(
    state: &State,
    graph: Option<&crate::graph::Index>,
    workspace_id: &str,
    names: &BTreeSet<String>,
    files: impl IntoIterator<Item = String>,
) -> Mentioned {
    let (Some(graph), Some(of), false) = (
        graph,
        Registration::of(state, workspace_id),
        names.is_empty(),
    ) else {
        return Mentioned::new();
    };
    let files: Vec<String> = files.into_iter().collect();
    match graph.with_coverage(&of, |graph| {
        graph.mentioned_among(workspace_id, names, &files)
    }) {
        Ok((found, _)) => found,
        Err(error) => {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"warn","event":"mentions_unavailable","detail":error.to_string()}),
            );
            Mentioned::new()
        }
    }
}

/// `AdmitTool` naming also the changed names the index finds in its files.
pub(in crate::daemon) fn prepare_admit(
    state: &State,
    graph: Option<&crate::graph::Index>,
    command: &mut Command,
) {
    let Command::AdmitTool {
        session_id,
        paths,
        called,
        ..
    } = command
    else {
        return;
    };
    let Some(session) = state.sessions().get(session_id) else {
        return;
    };
    let names = langspan_core::names_changed_for(state, session_id, paths.iter(), now_ms());
    called
        .extend(mentioned(state, graph, &session.workspace_id, &names, paths.clone()).into_keys());
}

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
        mcp,
        changes_only,
        confirm,
        confirm_messages,
        confirm_inflight,
    } = command
    else {
        return command.clone();
    };
    let concern = langspan_core::briefing_concern(state, session_id, now_ms());
    let indexed = graph
        .zip(concern.as_ref())
        .filter(|(_, (_, paths))| !paths.is_empty());
    let mut inflight = indexed
            .and_then(|(graph, (workspace_id, concerned))| {
                brief_inflight(graph, state, session_id, workspace_id, concerned)
                .inspect_err(|error| {
                    crate::text::log_line::log_json(&serde_json::json!({"level":"warn","event":"inflight_unavailable","detail":error.to_string()}));
                })
                .ok()
            })
            .unwrap_or_default();
    let mentioned = concern.map_or_else(Mentioned::new, |(workspace_id, concerned)| {
        let mut names =
            langspan_core::names_changed_for(state, session_id, concerned.iter(), now_ms());
        names.extend(langspan_core::anchored(state, &workspace_id).into_keys());
        mentioned(state, graph, &workspace_id, &names, concerned)
    });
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
        mcp: *mcp,
        left: left.clone(),
        changes_only: *changes_only,
        confirm: *confirm,
        confirm_messages: *confirm_messages,
        confirm_inflight: *confirm_inflight,
        defer_messages: defer_legacy,
        inflight,
        mentioned,
    }
}
