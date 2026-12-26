use super::Registration;
use super::unix::{error, now_ms, relayed};
use crate::{
    protocol::{MAX_FRAME_BYTES, PROTOCOL_VERSION, Response},
    store::{Execution, Store},
};
use langspan_core::{Command, ErrorCode, Outcome, State};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

mod inflight;
use inflight::inflight_mentioned;

pub(super) fn graph_query(
    graph: Option<&crate::graph::Index>,
    state: &State,
    command: &Command,
) -> Result<Outcome, String> {
    let Command::GraphReferences {
        workspace_id,
        name,
        limit,
    } = command
    else {
        return Err("not an index query".into());
    };
    let limit = *limit;
    let of = Registration::of(state, workspace_id).ok_or("workspace is not registered")?;
    if !(1..=crate::graph::MAX_RESULTS).contains(&limit) {
        return Err("limit must be between 1 and 200".into());
    }
    let graph = graph.ok_or("the index is not available yet; try again shortly")?;
    let ((mut symbols, mut references), coverage) = graph
        .with_coverage(&of, |graph| {
            Ok((
                graph.symbol(workspace_id, name, limit)?,
                graph.references(workspace_id, name, limit)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut truncated = symbols.len() > limit as usize || references.len() > limit as usize;
    symbols.truncate(limit as usize);
    references.truncate(limit as usize);
    truncated |= fit_frame(&mut symbols, &(&references, &coverage));
    Ok(Outcome::Graph {
        symbols,
        references,
        coverage,
        truncated,
    })
}

fn fit_frame(symbols: &mut Vec<langspan_core::SymbolRef>, rest: &impl serde::Serialize) -> bool {
    const ROOM: usize = 1024;
    fn size(value: &impl serde::Serialize) -> usize {
        serde_json::to_vec(value).map_or(usize::MAX / 2, |bytes| bytes.len())
    }
    let mut used = ROOM + size(rest);
    let keep = symbols
        .iter()
        .take_while(|symbol| {
            used = used.saturating_add(size(*symbol) + 1);
            used < MAX_FRAME_BYTES
        })
        .count();
    let cut = keep < symbols.len();
    symbols.truncate(keep);
    cut
}

pub(super) fn graph_context(
    graph: Option<&crate::graph::Index>,
    state: &State,
    command: &Command,
) -> Result<Outcome, (ErrorCode, String)> {
    let Command::GraphContext {
        workspace_id,
        names,
        limit,
        session_id,
        qualifiers,
    } = command
    else {
        let refused = (
            ErrorCode::InvalidGraphContext,
            "not a code-context query".into(),
        );
        return Err(refused);
    };
    let limit = *limit;
    langspan_core::validate_graph_context(names, limit)
        .map_err(|error| (ErrorCode::InvalidGraphContext, error.message))?;
    langspan_core::validate_rank(qualifiers)
        .map_err(|error| (ErrorCode::InvalidGraphContext, error.message))?;
    let inputs = langspan_core::rank_inputs(state, workspace_id, session_id, qualifiers, now_ms());
    let unavailable = |message: String| (ErrorCode::IndexUnavailable, message);
    let of = Registration::of(state, workspace_id)
        .ok_or_else(|| unavailable("workspace is not registered".into()))?;
    let graph = graph
        .ok_or_else(|| unavailable("the index is not available yet; try again shortly".into()))?;
    let failed = |error: Box<dyn std::error::Error + Send + Sync>| unavailable(error.to_string());
    let (mut matches, coverage) = graph
        .with_coverage(&of, |graph| {
            let mut matches = Vec::new();
            for name in names {
                if graph.defined_widely(workspace_id, name)? {
                    continue;
                }
                let (definitions, total) =
                    ranked_definitions(graph, &inputs, workspace_id, name, limit)?;
                if definitions.is_empty() {
                    continue;
                }
                let files = langspan_core::CONTEXT_FILES;
                let widely = (definitions.iter()).any(|symbol| symbol.dependent_count.is_none());
                let mut mentioned_in = Vec::new();
                if !widely {
                    mentioned_in = graph.mentioned_in(workspace_id, name, files)?;
                }
                let truncated = widely || total > limit || mentioned_in.len() > files as usize;
                mentioned_in.truncate(files as usize);
                matches.push(langspan_core::NameContext {
                    name: name.clone(),
                    definitions,
                    mentioned_in,
                    truncated,
                    definition_count: total,
                });
            }
            Ok(matches)
        })
        .map_err(failed)?;
    fit_context(&mut matches, &coverage);
    Ok(Outcome::GraphContext { matches, coverage })
}

fn fit_context(
    matches: &mut [langspan_core::NameContext],
    coverage: &langspan_core::GraphCoverage,
) {
    const ROOM: usize = 1024;
    for last in (0..matches.len()).rev() {
        let fits = serde_json::to_vec(&(&*matches, coverage))
            .is_ok_and(|bytes| bytes.len() + ROOM < MAX_FRAME_BYTES);
        if fits {
            return;
        }
        if let Some(cut) = matches.get_mut(last) {
            cut.definitions.clear();
            cut.mentioned_in.clear();
            cut.truncated = true;
        }
    }
}

fn ranked_definitions(
    graph: &crate::graph::Index,
    inputs: &langspan_core::RankInputs<'_>,
    workspace_id: &str,
    name: &str,
    limit: u32,
) -> Result<(Vec<langspan_core::SymbolRef>, u32), Box<dyn std::error::Error + Send + Sync>> {
    let (mut definitions, total) = graph.rank_candidates(workspace_id, name, inputs)?;
    if definitions.is_empty() {
        return Ok((definitions, total));
    }
    langspan_core::rank_definitions(inputs, &mut definitions);
    definitions.truncate(limit as usize);
    let asked = inputs.among(definitions.iter().map(|symbol| symbol.path.clone()));
    let (files, mentioning) = graph.mention_counts(workspace_id, name, &asked)?;
    for symbol in &mut definitions {
        let own = files.iter().any(|(path, _)| *path == symbol.path);
        let others: Vec<(String, u32)> = files
            .iter()
            .filter(|(path, _)| *path != symbol.path)
            .cloned()
            .collect();
        let mut dependents = langspan_core::rank_dependents(inputs, &others);
        dependents.truncate(langspan_core::CONTEXT_FILES as usize);
        symbol.dependents = Some(dependents);
        symbol.dependent_count = mentioning.map(|files| files.saturating_sub(u32::from(own)));
    }
    Ok((definitions, total))
}

const INFLIGHT_OFFERED: usize = 256;

type InflightAt = (String, crate::graph::InflightRow);

static BRIEF_WINDOWS: std::sync::Mutex<std::collections::BTreeMap<String, InflightAt>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(super) fn inflight_worktrees<'a>(
    state: &'a State,
    workspace_id: &str,
) -> Vec<(&'a String, Registration)> {
    let Some(git) = state.workspace_git().get(workspace_id) else {
        return Vec::new();
    };
    state
        .workspace_git()
        .iter()
        .filter(|(other, other_git)| {
            *other != workspace_id && other_git.repository_id == git.repository_id
        })
        .filter_map(|(other, _)| Some((other, Registration::of(state, other)?)))
        .collect()
}

fn inflight_after(
    graph: &crate::graph::Index,
    state: &State,
    workspace_id: &str,
    after: Option<&InflightAt>,
    budget: usize,
) -> Result<(Vec<InflightAt>, bool), Box<dyn std::error::Error + Send + Sync>> {
    let mut rows = Vec::new();
    for (other, at) in inflight_worktrees(state, workspace_id) {
        if after.is_some_and(|(from, _)| other < from) {
            continue;
        }
        let from = after.filter(|(from, _)| from == other).map(|(_, row)| row);
        let left = budget - rows.len();
        let (read, coverage) =
            graph.with_coverage(&at, |graph| graph.inflight_after(other, from, left + 1))?;
        if !coverage.scanned || coverage.scan_running {
            continue;
        }
        let cut = read.len() > left;
        rows.extend(read.into_iter().take(left).map(|row| (other.clone(), row)));
        if cut {
            return Ok((rows, false));
        }
    }
    Ok((rows, true))
}

fn brief_inflight(
    graph: &crate::graph::Index,
    state: &State,
    session_id: &str,
    workspace_id: &str,
    concerned: &langspan_core::Concern<'_>,
) -> Result<Vec<langspan_core::InflightSymbol>, Box<dyn std::error::Error + Send + Sync>> {
    let Some(of) = Registration::of(state, workspace_id) else {
        return Ok(Vec::new());
    };
    if inflight_worktrees(state, workspace_id).is_empty() {
        return Ok(Vec::new());
    }
    let mut windows = BRIEF_WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    windows.retain(|session, _| state.sessions().contains_key(session));
    let from = windows.get(session_id).cloned();
    let (mut rows, end) =
        inflight_after(graph, state, workspace_id, from.as_ref(), INFLIGHT_OFFERED)?;
    if let Some(from) = from.as_ref().filter(|_| end) {
        let (first, _) = inflight_after(
            graph,
            state,
            workspace_id,
            None,
            INFLIGHT_OFFERED - rows.len(),
        )?;
        rows.extend(first.into_iter().take_while(|row| row <= from));
    }
    let place = |at: usize| at.checked_sub(1).map(|at| rows[at].clone());
    let last = rows.last().cloned();
    let read = rows.len();
    let (found, _) = inflight_mentioned(
        graph,
        &of,
        workspace_id,
        concerned,
        rows.clone(),
        langspan_core::INFLIGHT_CANDIDATES,
        |item| !langspan_core::inflight_told(state, session_id, item),
    )?;
    let next = match found.first() {
        Some((0, _)) => from,
        Some((first, _)) => place(*first),
        None if read == 0 => None,
        None => last,
    };
    match next {
        Some(next) => windows.insert(session_id.to_owned(), next),
        None => windows.remove(session_id),
    };
    Ok(found.into_iter().map(|(_, item)| item).collect())
}

mod brief;
pub(super) use brief::{prepare_admit, prepare_brief};

fn anchor_index(
    graph: Option<&crate::graph::Index>,
    state: &State,
    workspace_id: &str,
    lookups: &std::collections::BTreeMap<String, langspan_core::AnchorLookup>,
) -> Result<Option<langspan_core::AnchorIndex>, Box<dyn std::error::Error + Send + Sync>> {
    let (Some(graph), Some(of)) = (graph, Registration::of(state, workspace_id)) else {
        return Ok(None);
    };
    let (found, coverage) = graph.with_coverage(&of, |graph| {
        let mut found = langspan_core::AnchorIndex::default();
        let mut seen = std::collections::BTreeSet::new();
        let mut asked = std::collections::BTreeSet::new();
        for (name, lookup) in lookups {
            let mut rows = Vec::new();
            for path in &lookup.paths {
                rows.extend(graph.anchor_definitions(
                    workspace_id,
                    Some(path),
                    name,
                    u32::MAX - 1,
                )?);
                asked.insert(path.clone());
            }
            if lookup.workspace {
                let mut wide = graph.anchor_definitions(
                    workspace_id,
                    None,
                    name,
                    crate::graph::MAX_RESULTS,
                )?;
                if wide.len() > crate::graph::MAX_RESULTS as usize {
                    wide.truncate(crate::graph::MAX_RESULTS as usize);
                    found.truncated.insert(name.clone());
                }
                rows.extend(wide);
            }
            for symbol in rows {
                let key = (
                    symbol.path.clone(),
                    symbol.line,
                    symbol.end_line,
                    symbol.kind.clone(),
                    symbol.name.clone(),
                );
                if seen.insert(key) {
                    asked.insert(symbol.path.clone());
                    found.definitions.push(symbol);
                }
            }
        }
        found.fresh = graph.fresh(workspace_id, &asked)?;
        found.absent = graph.absent(workspace_id, &asked)?;
        Ok(found)
    })?;
    Ok(coverage.scanned.then_some(langspan_core::AnchorIndex {
        complete: coverage.blind_in_scope == 0,
        ..found
    }))
}

pub(super) fn prepare_anchors(
    state: &State,
    graph: Option<&crate::graph::Index>,
    command: &Command,
) -> Result<Command, (ErrorCode, String)> {
    let unavailable = |error: Box<dyn std::error::Error + Send + Sync>| {
        (ErrorCode::IndexUnavailable, error.to_string())
    };
    match command {
        Command::Remember {
            workspace_id,
            author,
            text,
            paths,
            symbol,
            tags,
        } => {
            let index = match symbol {
                Some(name) => {
                    let named: Vec<&str> = paths.iter().map(String::as_str).collect();
                    anchor_index(
                        graph,
                        state,
                        workspace_id,
                        &langspan_core::remember_lookups(name, &named),
                    )
                    .map_err(unavailable)?
                }
                None => None,
            };
            Ok(Command::RememberPrepared {
                workspace_id: workspace_id.clone(),
                author: author.clone(),
                text: text.clone(),
                paths: paths.clone(),
                symbol: symbol.clone(),
                tags: tags.clone(),
                index,
            })
        }
        Command::ObserveNoteAnchors { workspace_id } => {
            let lookups = langspan_core::anchored(state, workspace_id);
            if lookups.is_empty() {
                return Ok(command.clone());
            }
            match anchor_index(graph, state, workspace_id, &lookups).map_err(unavailable)? {
                Some(index) => Ok(Command::NoteAnchorsPrepared {
                    workspace_id: workspace_id.clone(),
                    index,
                }),
                None => Ok(command.clone()),
            }
        }
        _ => Ok(command.clone()),
    }
}

const STANDING_BUDGET: Duration = Duration::from_millis(250);

#[cfg(debug_assertions)]
pub(super) fn standing_budget() -> Duration {
    crate::text::test_setting::var("LANGSPAN_TEST_STANDING_BUDGET_MS")
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map_or(STANDING_BUDGET, |ms| Duration::from_millis(ms.min(10_000)))
}
#[cfg(not(debug_assertions))]
pub(super) fn standing_budget() -> Duration {
    STANDING_BUDGET
}

pub(super) fn standings(
    state: &State,
    session_id: &str,
    questions: Vec<langspan_core::StandingQuestion>,
) -> langspan_core::Standings {
    let mut standings = langspan_core::Standings::new();
    let base = state
        .sessions()
        .get(session_id)
        .and_then(|session| state.workspaces().get(&session.workspace_id));
    let (Some(base), false) = (base, questions.is_empty()) else {
        return standings;
    };
    let deadline = Instant::now() + standing_budget();
    let mut by_folder =
        std::collections::BTreeMap::<&str, Vec<&langspan_core::StandingQuestion>>::new();
    for question in &questions {
        let folder = by_folder.entry(&question.workspace_id).or_default();
        folder.push(question);
    }
    for (workspace_id, asked) in by_folder {
        let Some(changed) = state.workspaces().get(workspace_id) else {
            continue;
        };
        let unknown = |detail: crate::git::GitError| {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"info","event":"change_standing_unknown","workspace_id":workspace_id,"detail":detail.to_string()}),
            );
        };
        let paths: Vec<&str> = asked
            .iter()
            .map(|question| question.path.as_str())
            .collect();
        let (changed, base) = (Path::new(&changed.root), Path::new(&base.root));
        match crate::git::standings(changed, &paths, base, deadline) {
            Ok(answers) => {
                for (question, answer) in asked.into_iter().zip(answers) {
                    match answer {
                        Ok(standing) => {
                            let notice = (workspace_id.to_owned(), question.notice_id.clone());
                            standings.insert(notice, standing);
                        }
                        Err(detail) => unknown(detail),
                    }
                }
            }
            Err(detail) => unknown(detail),
        }
    }
    standings
}

fn acknowledge_shown_notices(
    store: &mut Store,
    request_id: &str,
    generation: u64,
    session_id: &str,
    (notice_ids, names): (BTreeSet<String>, BTreeSet<String>),
    now: u64,
) -> Option<Response> {
    if notice_ids.is_empty() {
        return None;
    }
    let record = Command::AcknowledgeInterface {
        session_id: session_id.to_owned(),
        notice_ids: notice_ids.into_iter().collect(),
        names,
    };
    let id = super::coordinator_wire_id("interface-alert", &[request_id, &generation.to_string()]);
    match store.execute(&id, &record, &record, now) {
        Ok(Execution {
            outcome: Outcome::Error { code, message },
            ..
        }) => Some(relayed(request_id.to_owned(), generation, code, message)),
        Ok(_) => None,
        Err(failure) => Some(error(
            request_id.to_owned(),
            generation,
            ErrorCode::StorageError,
            failure.to_string(),
        )),
    }
}

fn check_calls(
    store: &mut Store,
    graph: Option<&crate::graph::Index>,
    request_id: String,
    session_id: &str,
    calls: &[langspan_core::CallSite],
    checked: RenameCallers,
    standings: &langspan_core::Standings,
) -> Response {
    let now = now_ms();
    let generation = store.state().generation();
    let answer = |outcome| Response {
        version: PROTOCOL_VERSION,
        request_id: request_id.clone(),
        replayed: false,
        generation,
        lease_valid: None,
        outcome,
    };
    let candidates =
        match langspan_core::call_candidates(store.state(), session_id, calls, standings, now) {
            Ok(candidates) => candidates,
            Err(e) => return relayed(request_id, generation, e.code, e.message),
        };
    let workspace_id = store.state().sessions()[session_id].workspace_id.clone();
    let not_ready = |coverage: Option<langspan_core::GraphCoverage>| {
        let checked = checked.clone();
        answer(checked.outcome(Vec::new(), coverage.unwrap_or_default(), false))
    };
    let (Some(graph), Some(of)) = (graph, Registration::of(store.state(), &workspace_id)) else {
        return not_ready(None);
    };
    match graph.with_coverage(&of, |_| Ok(())) {
        Ok(((), coverage)) if coverage.scanned => {}
        Ok(((), coverage)) => return not_ready(Some(coverage)),
        Err(failure) => {
            return error(
                request_id,
                generation,
                ErrorCode::IndexUnavailable,
                failure.to_string(),
            );
        }
    }
    let mut current = std::collections::BTreeMap::new();
    let mut coverage = None;
    for (notice_workspace, asked) in &candidates {
        let own = *notice_workspace == workspace_id;
        let registration = if own {
            Some(of.clone())
        } else {
            Registration::of(store.state(), notice_workspace)
        };
        let Some(registration) = registration else {
            continue;
        };
        let looked_up = graph.with_coverage(&registration, |graph| {
            graph.definitions_left(notice_workspace, asked)
        });
        match looked_up {
            Ok((definitions, scanned)) if scanned.scanned => {
                current.insert(
                    notice_workspace.clone(),
                    langspan_core::IndexedNames {
                        definitions,
                        complete: scanned.blind_in_scope == 0,
                    },
                );
                if own {
                    coverage = Some(scanned);
                }
            }
            Ok((_, scanned)) if own => return not_ready(Some(scanned)),
            Ok(_) => {}
            Err(failure) => {
                return error(
                    request_id,
                    generation,
                    ErrorCode::IndexUnavailable,
                    failure.to_string(),
                );
            }
        }
    }
    let coverage = match coverage {
        Some(coverage) => coverage,
        None => match graph.with_coverage(&of, |_| Ok(())) {
            Ok(((), coverage)) if coverage.scanned => coverage,
            Ok(((), coverage)) => return not_ready(Some(coverage)),
            Err(failure) => {
                return error(
                    request_id,
                    generation,
                    ErrorCode::IndexUnavailable,
                    failure.to_string(),
                );
            }
        },
    };
    let breaks = match langspan_core::call_breaks(
        store.state(),
        session_id,
        calls,
        standings,
        &current,
        now,
    ) {
        Ok(breaks) => breaks,
        Err(e) => return relayed(request_id, generation, e.code, e.message),
    };
    let shown = crate::regions::breaks::shown_notices(&breaks);
    if let Some(failure) =
        acknowledge_shown_notices(store, &request_id, generation, session_id, shown, now)
    {
        return failure;
    }
    answer(checked.outcome(breaks, coverage, true))
}

#[cfg(test)]
mod frame_tests;

#[cfg(test)]
mod inflight_tests;

mod rename_callers;
pub(super) use rename_callers::{RenameCallers, checked_calls, peer_callers};

#[cfg(test)]
#[path = "../../tests/properties/hosts_daemon.rs"]
mod properties;
