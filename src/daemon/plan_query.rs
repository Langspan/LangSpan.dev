//! `plan`: planned work split into independent groups (roadmap B18, issue
//! #34). The grouping rules are `langspan_core::plan_work`; this reads what
//! they are given: which planned files mention names another planned file
//! exports (from the source index) and which files a live admission or
//! intent holds now (from the state). Read-only; nothing is recorded.

use super::Registration;
use super::unix::now_ms;
use langspan_core::{
    Command, ErrorCode, GraphCoverage, LeaseStatus, LiveClaim, Outcome, PlanLink, PlanUnit, State,
    plan_work,
};

/// The most mentions read for one exported file or one named symbol: the
/// index's per-query cap.
const MENTIONS_PER_QUERY: u32 = crate::graph::MAX_RESULTS;

/// The files other sessions hold in `workspace_id` now: unexpired active
/// admissions and recorded intents.
fn live_claims(state: &State, workspace_id: &str, now: u64) -> Vec<LiveClaim> {
    let leases = state
        .leases
        .values()
        .filter(|lease| {
            lease.workspace_id == workspace_id
                && lease.status == LeaseStatus::Active
                && lease.expires_at_ms > now
        })
        .map(|lease| (&lease.session_id, &lease.paths));
    let intents = state
        .intents
        .values()
        .filter(|intent| intent.workspace_id == workspace_id)
        .map(|intent| (&intent.session_id, &intent.paths));
    leases
        .chain(intents)
        .flat_map(|(holder, paths)| {
            paths.iter().map(|path| LiveClaim {
                path: path.clone(),
                holder: holder.clone(),
            })
        })
        .collect()
}

/// The mentions between planned files, read in one snapshot with the index
/// coverage. `Ok(None)` is no complete scan: nothing is known.
fn read_links(
    graph: &crate::graph::Index,
    of: &Registration,
    units: &[PlanUnit],
) -> Result<(Vec<PlanLink>, bool, GraphCoverage), Box<dyn std::error::Error + Send + Sync>> {
    let workspace_id = of.workspace_id.as_str();
    let ((links, truncated), coverage) =
        graph.with_coverage(of, |graph| {
            let mut links = Vec::new();
            let mut truncated = false;
            let mut seen = std::collections::BTreeSet::new();
            for unit in units {
                for path in &unit.paths {
                    if !seen.insert(path.as_str()) {
                        continue;
                    }
                    let (_, found) = graph.impact(workspace_id, path, MENTIONS_PER_QUERY)?;
                    truncated |= found.len() > MENTIONS_PER_QUERY as usize;
                    links.extend(found.into_iter().take(MENTIONS_PER_QUERY as usize).map(
                        |found| PlanLink {
                            from: path.clone(),
                            to: found.path,
                            name: found.name,
                        },
                    ));
                }
                for name in &unit.symbols {
                    let found =
                        graph.references(workspace_id, name, None, MENTIONS_PER_QUERY + 1)?;
                    truncated |= found.len() > MENTIONS_PER_QUERY as usize;
                    for path in &unit.paths {
                        links.extend(found.iter().take(MENTIONS_PER_QUERY as usize).map(|found| {
                            PlanLink {
                                from: path.clone(),
                                to: found.path.clone(),
                                name: name.clone(),
                            }
                        }));
                    }
                }
            }
            Ok((links, truncated))
        })?;
    Ok((links, truncated, coverage))
}

/// Answer `plan`: groups by shared files and index mentions, with the live
/// holders of the planned files. Without a complete scan the groups use
/// shared files alone and `by_files_only` says so.
pub(super) fn plan_query(
    graph: Option<&crate::graph::Index>,
    state: &State,
    command: &Command,
) -> Result<Outcome, (ErrorCode, String)> {
    let Command::PlanWork {
        workspace_id,
        units,
    } = command
    else {
        return Err((ErrorCode::InvalidCommand, "not a plan query".into()));
    };
    let of = Registration::of(state, workspace_id).ok_or((
        ErrorCode::UnknownWorkspace,
        "workspace is not registered".into(),
    ))?;
    // Reject a bad plan before reading the index.
    plan_work(units, &[], &[]).map_err(|error| (ErrorCode::InvalidRequest, error.message))?;
    let (links, truncated, coverage) = match graph {
        Some(graph) => read_links(graph, &of, units)
            .map_err(|error| (ErrorCode::IndexUnavailable, error.to_string()))?,
        None => (Vec::new(), false, GraphCoverage::default()),
    };
    let by_files_only = !coverage.scanned;
    let links = if by_files_only { Vec::new() } else { links };
    let live = live_claims(state, workspace_id, now_ms());
    let plan = plan_work(units, &links, &live)
        .map_err(|error| (ErrorCode::InvalidRequest, error.message))?;
    Ok(Outcome::PlanWork {
        groups: plan.groups,
        edges: plan.edges,
        live: plan.live,
        coverage,
        by_files_only,
        truncated,
    })
}
