//! `SendMessage --to-symbol`: the files the index finds a name in (roadmap
//! E4), before the core decides.

use super::{Registration, index_queries::prepare_anchors};
use langspan_core::{Command, ErrorCode, State};

/// `SendMessage --to-symbol` with the files the index finds the name in:
/// every file that defines or mentions it, at most
/// `SYMBOL_MESSAGE_FILES` (roadmap E4). Without a scan of the workspace's
/// current registration the answer is an error: a message held for no
/// file would reach nobody and say nothing.
/// Whether the daemon prepares `command` with its index before deciding.
pub(super) fn wants_index(command: &Command) -> bool {
    matches!(
        command,
        Command::Remember { .. }
            | Command::ObserveNoteAnchors { .. }
            | Command::SendMessage {
                to_symbol: Some(_),
                ..
            }
    )
}

/// The prepared form of a command `wants_index` accepts.
pub(super) fn prepare(
    state: &State,
    graph: Option<&crate::graph::Index>,
    command: &Command,
) -> Result<Command, (ErrorCode, String)> {
    match command {
        Command::SendMessage { .. } => with_files(state, graph, command),
        _ => prepare_anchors(state, graph, command),
    }
}

fn with_files(
    state: &State,
    graph: Option<&crate::graph::Index>,
    command: &Command,
) -> Result<Command, (ErrorCode, String)> {
    let Command::SendMessage {
        workspace_id,
        to_symbol: Some(target),
        ..
    } = command
    else {
        return Ok(command.clone());
    };
    let unavailable = |message: String| (ErrorCode::IndexUnavailable, message);
    let cap = langspan_core::ToSymbol::MAX_FILES as u32;
    let found = match (graph, Registration::of(state, workspace_id)) {
        (Some(graph), Some(of)) => graph
            .with_coverage(&of, |graph| {
                let mut files = std::collections::BTreeSet::new();
                for symbol in graph.symbol(workspace_id, &target.name, cap)? {
                    files.insert(symbol.path);
                }
                files.extend(graph.mentioned_in(workspace_id, &target.name, cap)?);
                Ok(files)
            })
            .map_err(|error| unavailable(error.to_string()))?,
        _ => return Err(unavailable(
            "the index is not available for this workspace yet; try again shortly, or address the message with --to-path".into(),
        )),
    };
    let (files, coverage) = found;
    if !coverage.scanned {
        return Err(unavailable(
            "the workspace has no complete index scan yet, so the files that mention the name are unknown; try again shortly, or address the message with --to-path".into(),
        ));
    }
    let mut command = command.clone();
    if let Command::SendMessage {
        to_symbol: Some(target),
        ..
    } = &mut command
    {
        target.files = files.into_iter().take(cap as usize).collect();
    }
    Ok(command)
}
