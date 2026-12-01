//! Worked examples at a passing check (roadmap C11, issue #48): reads the
//! source index for candidate sessions; the core decides which qualify.
//!
//! Target budget (not measured): <50 ms on the owner thread, bounded by
//! `EXAMPLE_SESSIONS`, `SESSION_FILES`, `FILE_DEFINITIONS`, `EXAMPLE_DEFINITIONS`,
//! and `CALLEE_LOOKUPS`. Unreadable or unscanned indexes leave checks unchanged.

use super::Registration;
use langspan_core::{
    CheckResult, Command, EXAMPLE_DEFINITIONS, ErrorCode, ExampleDefinition, ExampleFound,
    ExampleSession, FoundDefinitions, Outcome, SessionId, State, SymbolRef, WorkspaceId,
    is_test_path,
};
use std::collections::{BTreeMap, BTreeSet};

const FILE_DEFINITIONS: u32 = 200;
const SESSION_FILES: usize = 8;
const CALLEE_LOOKUPS: usize = 32;

/// Rewrites a passing working-tree `RecordCheck` into `RecordCheckPrepared`
/// with indexed definitions, or returns the command unchanged.
pub(super) fn prepare_record_check(
    state: &State,
    graph: Option<&crate::graph::Index>,
    request_id: &str,
    command: &Command,
) -> Command {
    if let Command::RecordCheck {
        workspace_id,
        inputs,
        result,
        ..
    } = command
        && inputs.is_empty()
        && matches!(result, CheckResult::Passed {})
        && let (Some(graph), Some(of)) = (graph, Registration::of(state, workspace_id))
    {
        let sessions = langspan_core::example_sessions(state, &workspace_id.as_str().into());
        if !sessions.is_empty() {
            match graph.with_coverage(&of, |graph| {
                sessions
                    .iter()
                    .map(|session| {
                        Ok(ExampleFound {
                            session_id: session.session_id.clone(),
                            example_id: crate::ids::wire_id(
                                "example",
                                &[request_id, &session.session_id],
                            ),
                            found: found(graph, workspace_id, session)?,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()
            }) {
                Ok((examples, coverage)) if coverage.scanned => {
                    return Command::RecordCheckPrepared {
                        check: Box::new(command.clone()),
                        examples,
                        wall_ms: crate::store::wall_now_ms(),
                    };
                }
                Ok(_) => {}
                Err(failure) => eprintln!(
                    "{}",
                    serde_json::json!({"level":"warn","event":"examples_unavailable","workspace_id":workspace_id,"detail":failure.to_string()})
                ),
            }
        }
    }
    command.clone()
}

/// Lists worked examples with helper-signature freshness from one index
/// snapshot (`fresh` omitted without a complete, blind-free scan).
pub(super) fn listed(
    graph: Option<&crate::graph::Index>,
    state: &State,
    command: &Command,
) -> Result<Outcome, (ErrorCode, String)> {
    let Command::Examples {
        workspace_id,
        session_id,
    } = command
    else {
        return Err((ErrorCode::InvalidCommand, "not an examples query".into()));
    };
    let workspace = WorkspaceId::from(workspace_id.as_str());
    let examples = state.examples(&workspace);
    let mut current = BTreeMap::new();
    if let (Some(graph), Some(of)) = (graph, Registration::of(state, workspace_id)) {
        let names: BTreeSet<&str> = examples
            .iter()
            .flat_map(|e| &e.used)
            .map(|h| h.name.as_str())
            .collect();
        match graph.with_coverage(&of, |graph| {
            names
                .into_iter()
                .map(|name| {
                    Ok((
                        name,
                        graph.symbol(workspace_id, name, crate::graph::MAX_RESULTS)?,
                    ))
                })
                .collect::<Result<BTreeMap<_, _>, _>>()
        }) {
            Ok((found, coverage)) if coverage.scanned && coverage.blind_in_scope == 0 => {
                current = found;
            }
            Ok(_) => {}
            Err(failure) => eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"examples_unchecked","workspace_id":workspace_id,"detail":failure.to_string()})
            ),
        }
    }
    let checked = !current.is_empty() || examples.iter().all(|e| e.used.is_empty());
    let fresh = |example: &langspan_core::Example| {
        checked.then(|| {
            example.used.iter().all(|helper| {
                current.get(helper.name.as_str()).is_some_and(|symbols| {
                    symbols.iter().any(|s| {
                        s.path == helper.path
                            && langspan_graph::same_signature(&s.signature, &helper.signature)
                    })
                })
            })
        })
    };
    let session = session_id.as_deref().map(SessionId::from);
    let times = (crate::store::wall_now_ms(), super::unix::now_ms());
    let examples =
        langspan_core::listed_examples(state, &workspace, session.as_ref(), times, fresh)
            .map_err(|e| (ErrorCode::UnknownWorkspace, e.message))?;
    Ok(Outcome::Examples {
        workspace_id: workspace_id.clone(),
        examples,
    })
}

fn definition(symbol: &SymbolRef) -> ExampleDefinition {
    ExampleDefinition {
        name: symbol.name.clone(),
        path: symbol.path.clone(),
        signature: symbol.signature.clone(),
    }
}

fn found(
    graph: &crate::graph::Index,
    workspace_id: &str,
    session: &ExampleSession,
) -> Result<FoundDefinitions, crate::Error> {
    let mut written = Vec::new();
    for path in session
        .files
        .iter()
        .filter(|p| !is_test_path(p))
        .take(SESSION_FILES)
    {
        let placed = session.wrote.get(path);
        written.extend(
            graph
                .symbols_in(workspace_id, path, FILE_DEFINITIONS)?
                .into_iter()
                .filter(|s| placed.is_none_or(|names| names.contains(&s.name))),
        );
    }
    written.sort_by_key(definition);
    written.truncate(EXAMPLE_DEFINITIONS);
    let names: BTreeSet<String> = written.iter().map(|s| s.name.clone()).collect();
    let mut callees = BTreeSet::new();
    for symbol in &mut written {
        graph.add_detail(workspace_id, symbol)?;
        for call in symbol.calls.iter().flatten() {
            if !names.contains(&call.name) && callees.len() < CALLEE_LOOKUPS {
                callees.insert(call.name.clone());
            }
        }
    }
    let mut used = Vec::new();
    for name in &callees {
        if let Some(symbol) = graph.symbol(workspace_id, name, 1)?.first() {
            used.push(definition(symbol));
        }
    }
    Ok(FoundDefinitions {
        added: written.iter().map(definition).collect(),
        used,
    })
}
