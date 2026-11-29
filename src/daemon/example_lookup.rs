//! Worked examples at a passing check (roadmap C11, issue #48): what the
//! source index holds for each session the check may leave an example of.
//! The core decides which of them qualify (`langspan_core::example_sessions`
//! and the decision of `RecordCheckPrepared`); this only reads the index.
//!
//! Latency budget (**Target**, not measured): under 50 ms on the owner
//! thread, at most `EXAMPLE_SESSIONS` sessions of at most `EXAMPLE_FILES`
//! files, `FILE_DEFINITIONS` definitions read per file, details read for at
//! most `EXAMPLE_DEFINITIONS` of them and at most `CALLEE_LOOKUPS` called
//! names looked up. Failure mode: an index that cannot be read, or has no
//! complete scan, leaves the check as it came, and so no example.

use super::Registration;
use langspan_core::{
    CheckResult, Command, EXAMPLE_DEFINITIONS, ErrorCode, ExampleDefinition, ExampleFound,
    ExampleSession, FoundDefinitions, Outcome, SessionId, State, SymbolRef, WorkspaceId,
    is_test_path,
};
use std::collections::BTreeSet;

/// Definitions read per written file, at most.
const FILE_DEFINITIONS: u32 = 200;
/// Files read per session, at most: as many as an example keeps.
const SESSION_FILES: usize = 8;
/// Called names looked up per session, at most.
const CALLEE_LOOKUPS: usize = 32;

/// A passing check of the working tree as `RecordCheckPrepared`, with what
/// the index holds for the sessions it may leave an example of. Any other
/// command, or a check the index cannot answer for, is returned as given.
pub(super) fn prepare_record_check(
    state: &State,
    graph: Option<&crate::graph::Index>,
    request_id: &str,
    command: &Command,
) -> Command {
    let Command::RecordCheck {
        workspace_id,
        inputs,
        result,
        ..
    } = command
    else {
        return command.clone();
    };
    if !inputs.is_empty() || !matches!(result, CheckResult::Passed {}) {
        return command.clone();
    }
    let sessions = langspan_core::example_sessions(state, &workspace_id.as_str().into());
    let (Some(graph), Some(of)) = (graph, Registration::of(state, workspace_id)) else {
        return command.clone();
    };
    if sessions.is_empty() {
        return command.clone();
    }
    let looked_up = graph.with_coverage(&of, |graph| {
        sessions
            .iter()
            .map(|session| {
                Ok(ExampleFound {
                    session_id: session.session_id.clone(),
                    example_id: crate::ids::wire_id("example", &[request_id, &session.session_id]),
                    found: found(graph, workspace_id, session)?,
                })
            })
            .collect::<Result<Vec<_>, _>>()
    });
    match looked_up {
        Ok((examples, coverage)) if coverage.scanned => Command::RecordCheckPrepared {
            check: Box::new(command.clone()),
            examples,
            wall_ms: crate::store::wall_now_ms(),
        },
        Ok(_) => command.clone(),
        Err(failure) => {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"examples_unavailable","workspace_id":workspace_id,"detail":failure.to_string()})
            );
            command.clone()
        }
    }
}

/// `Examples`: the workspace's worked examples, each with whether every
/// helper it used is indexed now with the signature it had, from one
/// snapshot of the index. Without a complete scan, or with an index that
/// cannot be read, that is left unsaid (`fresh` absent), and such an
/// example is not offered.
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
    let examples = state.examples(&workspace_id.as_str().into());
    // Each helper an example used, as the index holds its name now.
    let mut current = std::collections::BTreeMap::new();
    if let (Some(graph), Some(of)) = (graph, Registration::of(state, workspace_id)) {
        let names: BTreeSet<&str> = examples
            .iter()
            .flat_map(|example| &example.used)
            .map(|helper| helper.name.as_str())
            .collect();
        let looked_up = graph.with_coverage(&of, |graph| {
            let mut found = std::collections::BTreeMap::new();
            for name in names {
                found.insert(
                    name,
                    graph.symbol(workspace_id, name, crate::graph::MAX_RESULTS)?,
                );
            }
            Ok(found)
        });
        match looked_up {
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
    let checked = !current.is_empty() || examples.iter().all(|example| example.used.is_empty());
    let fresh = |example: &langspan_core::Example| {
        checked.then(|| {
            example.used.iter().all(|helper| {
                current.get(helper.name.as_str()).is_some_and(|symbols| {
                    symbols.iter().any(|symbol| {
                        symbol.path == helper.path
                            && langspan_graph::same_signature(&symbol.signature, &helper.signature)
                    })
                })
            })
        })
    };
    let (wall_ms, now) = (crate::store::wall_now_ms(), super::unix::now_ms());
    let session = session_id.as_deref().map(SessionId::from);
    let workspace = WorkspaceId::from(workspace_id.as_str());
    let examples =
        langspan_core::listed_examples(state, &workspace, session.as_ref(), (wall_ms, now), fresh)
            .map_err(|error| (ErrorCode::UnknownWorkspace, error.message))?;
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

/// The definitions `session` added or changed outside test files, by the
/// names its writes were placed in (every definition of a file whose writes
/// were not placed), and the indexed definitions those call that it did not
/// write. Called names are matched by name, as the index holds them.
fn found(
    graph: &crate::graph::Index,
    workspace_id: &str,
    session: &ExampleSession,
) -> Result<FoundDefinitions, Box<dyn std::error::Error + Send + Sync>> {
    let mut written = Vec::new();
    for path in session
        .files
        .iter()
        .filter(|path| !is_test_path(path))
        .take(SESSION_FILES)
    {
        let placed = session.wrote.get(path);
        written.extend(
            graph
                .symbols_in(workspace_id, path, FILE_DEFINITIONS)?
                .into_iter()
                .filter(|symbol| placed.is_none_or(|names| names.contains(&symbol.name))),
        );
    }
    // The ones an example keeps, in its order, before any detail is read.
    written.sort_by_key(definition);
    written.truncate(EXAMPLE_DEFINITIONS);
    let names: BTreeSet<String> = written.iter().map(|symbol| symbol.name.clone()).collect();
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
        // A name defined more than once is told by its first definition.
        if let Some(symbol) = graph.symbol(workspace_id, name, 1)?.first() {
            used.push(definition(symbol));
        }
    }
    Ok(FoundDefinitions {
        added: written.iter().map(definition).collect(),
        used,
    })
}
