//! What the source index says of the symbols that typed intents name (issue
//! #33, ADR 0017): which files mention each, for a briefing to predict a
//! rename that a peer's files would feel. A name match, not a resolved call.

use std::collections::{BTreeMap, BTreeSet};

use langspan_core::{State, TypedMentions, briefing_concern};

use super::Registration;

/// Symbols looked up for one briefing, and files named for each.
const MAX_SYMBOLS: usize = 32;
const FILES_PER_SYMBOL: usize = 16;

/// The mentions of every symbol a live typed part names, among the files the
/// asking session and the other typed sessions of its repository work on.
/// Empty, and said so, when no live intent has a typed part; `complete` is
/// false when a workspace's index has no finished scan.
pub(super) fn typed_mentions(
    state: &State,
    graph: Option<&crate::graph::Index>,
    session_id: &str,
    now_ms: u64,
) -> TypedMentions {
    let Some((workspace_id, _)) = briefing_concern(state, session_id, now_ms) else {
        return TypedMentions::default();
    };
    let repository = state
        .workspace_git()
        .get(&workspace_id)
        .map(|git| git.repository_id.as_str());
    // The asking session and every typed session of its repository.
    let in_scope = |id: &str, intent_workspace: &str| {
        id == session_id
            || intent_workspace == workspace_id
            || repository.is_some()
                && state
                    .workspace_git()
                    .get(intent_workspace)
                    .map(|git| git.repository_id.as_str())
                    == repository
    };
    let mut symbols = BTreeSet::new();
    let mut workspaces = BTreeSet::from([workspace_id.clone()]);
    let mut among = BTreeSet::new();
    let mut typed = false;
    // The files of every session in scope, not only those with typed parts:
    // a session that declared nothing still has files that mention a name.
    for session in state.sessions().values() {
        let id = session.session_id.as_str();
        if session.generation != state.generation() || !in_scope(id, &session.workspace_id) {
            continue;
        }
        if let Some((workspace, files)) = briefing_concern(state, id, now_ms) {
            workspaces.insert(workspace);
            among.extend(files);
        }
        if let Some(intent) = state
            .intents()
            .get(id)
            .filter(|intent| intent.generation == state.generation())
        {
            typed |= !intent.parts.is_empty();
            symbols.extend(intent.parts.iter().map(|part| part.symbol.clone()));
        }
    }
    if !typed {
        return TypedMentions::default();
    }
    let mut files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut complete = graph.is_some();
    for workspace in &workspaces {
        let (Some(graph), Some(of)) = (graph, Registration::of(state, workspace)) else {
            complete = false;
            continue;
        };
        let found = graph.with_coverage(&of, |graph| {
            let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for symbol in symbols.iter().take(MAX_SYMBOLS) {
                let paths = graph.mentioning(
                    workspace,
                    ("", symbol),
                    &[],
                    Some(&among),
                    FILES_PER_SYMBOL,
                )?;
                found.insert(symbol.clone(), paths);
            }
            Ok(found)
        });
        match found {
            Ok((found, coverage)) => {
                complete &= coverage.scanned && coverage.blind_in_scope == 0;
                for (symbol, paths) in found {
                    files.entry(symbol).or_default().extend(paths);
                }
            }
            Err(error) => {
                eprintln!(
                    "{}",
                    serde_json::json!({"level":"warn","event":"typed_mentions_unavailable","detail":error.to_string()})
                );
                complete = false;
            }
        }
    }
    TypedMentions { files, complete }
}
