//! Workspace lifecycle after registration (roadmap G6): list, rebind to a moved
//! checkout, and remove. The event log keeps history; only derived state changes.

use std::collections::BTreeMap;
use std::ops::Bound;

use serde::{Deserialize, Serialize};

use crate::{
    CoreError, Decision, Event, LeaseRelation, Outcome, Session, State, Workspace, error,
    lease_relation, normalized_workspace_links, validate_id, validate_workspace, waiting_for,
};

/// One registered workspace as `workspace list` shows it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceSummary {
    pub workspace_id: String,
    pub root: String,
    /// Filled in by the daemon; the pure core always sets `false`.
    pub root_exists: bool,
    pub sessions_current: u32,
    pub notes: u32,
    pub messages_pending: u32,
    pub checks: u32,
    pub auto_check: bool,
    pub remote_sharing: bool,
}

/// Counts of retained state across a workspace move.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceKept {
    pub notes: u32,
    pub messages_pending: u32,
    pub checks: u32,
    pub landings: u32,
}

/// What a workspace removal ends (at most `MAX_ENDING_SESSIONS` listed; rest in `more_sessions`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceEnding {
    pub sessions: Vec<String>,
    #[serde(default, skip_serializing_if = "crate::is_zero")]
    pub more_sessions: u32,
    pub intents: u32,
    pub notes: u32,
    pub messages_pending: u32,
    pub auto_check: Option<String>,
}

pub const MAX_ENDING_SESSIONS: usize = 32;
/// Maximum workspaces returned per `workspace list` page.
pub const MAX_WORKSPACE_PAGE: usize = 100;

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn map_len<T>(map: &BTreeMap<String, Vec<T>>, id: &str) -> u32 {
    count(map.get(id).map_or(0, Vec::len))
}

fn sessions_of<'a>(state: &'a State, id: &'a str) -> impl Iterator<Item = &'a Session> {
    state
        .sessions
        .values()
        .filter(move |s| s.workspace_id == id)
}

fn current_sessions<'a>(state: &'a State, id: &'a str) -> impl Iterator<Item = &'a str> {
    sessions_of(state, id)
        .filter(|s| {
            s.generation == state.generation
                && !state.activity.get(&s.session_id).is_some_and(|a| a.ended)
        })
        .map(|s| s.session_id.as_str())
}

/// One page of workspaces in ID order after `after`, plus the next cursor if more remain.
pub(crate) fn list(
    state: &State,
    after: Option<&str>,
) -> Result<(Vec<WorkspaceSummary>, Option<String>), CoreError> {
    let start = match after {
        Some(after) => {
            validate_id(after, "workspace list cursor")?;
            Bound::Excluded(after)
        }
        None => Bound::Unbounded,
    };
    let mut rest = state
        .workspaces
        .range::<str, _>((start, Bound::Unbounded))
        .map(|(_, w)| w);
    let page: Vec<WorkspaceSummary> = rest
        .by_ref()
        .take(MAX_WORKSPACE_PAGE)
        .map(|w| {
            let id = w.workspace_id.as_str();
            WorkspaceSummary {
                workspace_id: id.to_owned(),
                root: w.root.clone(),
                root_exists: false,
                sessions_current: count(current_sessions(state, id).count()),
                notes: map_len(&state.notes, id),
                messages_pending: map_len(&state.messages, id),
                checks: map_len(&state.checks, id),
                auto_check: state.auto_checks.contains_key(id),
                remote_sharing: state.remote_links.get(id).is_some_and(|l| l.enabled),
            }
        })
        .collect();
    let next = rest.next().and(page.last()).map(|w| w.workspace_id.clone());
    Ok((page, next))
}

fn registered<'a>(state: &'a State, id: &str) -> Result<&'a Workspace, CoreError> {
    validate_id(id, "workspace ID")?;
    state.workspaces.get(id).ok_or_else(|| {
        error(
            "workspace_not_found",
            "No workspace is registered under this ID; `langspan workspace list` shows them",
        )
    })
}

/// Refuse move/remove while an admission, push turn, queue waiter, or remote ref is active.
fn refuse_while_in_use(state: &State, id: &str, now_ms: u64) -> Result<(), CoreError> {
    if let Some(lease) = state.leases.values().find(|l| {
        l.workspace_id == id && lease_relation(state, l, now_ms) == LeaseRelation::Current
    }) {
        return Err(error(
            "workspace_busy",
            &format!(
                "Session {} holds an admission in workspace {id} until it completes or expires; wait for it, then retry with a new request ID",
                lease.session_id
            ),
        ));
    }
    if let Some(turn) = state.turns.values().find(|t| t.workspace_id == id) {
        return Err(error(
            "workspace_busy",
            &format!(
                "A landing holds the push turn for {} in workspace {id}; wait for it to finish (`langspan land-queue {id} --onto {}`), then retry with a new request ID",
                turn.onto, turn.onto
            ),
        ));
    }
    if let Some(waiter) = state
        .turn_queues
        .keys()
        .flat_map(|key| waiting_for(state, key, now_ms))
        .find(|w| w.workspace_id == id)
    {
        return Err(error(
            "workspace_busy",
            &format!(
                "A landing waits for the push turn for {} in workspace {id}; wait for it or stop it (`langspan land-cancel`), then retry with a new request ID",
                waiter.onto
            ),
        ));
    }
    if let Some(link) = state.remote_links.get(id) {
        if link.enabled {
            return Err(error(
                "remote_sharing_on",
                &format!(
                    "Workspace {id} publishes its work to teammates; run `langspan remote disable {id}` first, so the published ref is removed, then retry with a new request ID"
                ),
            ));
        }
        if !link.withdrawn {
            return Err(error(
                "remote_sharing_on",
                &format!(
                    "Publication for workspace {id} is off, but its ref is not yet removed from the remote; `langspan doctor` shows its progress. Retry with a new request ID once it is gone"
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn decide_move(
    state: &State,
    workspace_id: &str,
    root: &str,
    verified_overlaps: &[String],
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let old = registered(state, workspace_id)?;
    if old.root == root {
        return Err(error(
            "invalid_move",
            "The workspace is already registered at this root; nothing to move",
        ));
    }
    refuse_while_in_use(state, workspace_id, now_ms)?;
    let workspace = Workspace {
        workspace_id: workspace_id.to_owned(),
        root: root.to_owned(),
        verified_overlaps: normalized_workspace_links(verified_overlaps)?,
    };
    validate_rebinding(state, &workspace)?;
    let kept = WorkspaceKept {
        notes: map_len(&state.notes, workspace_id),
        messages_pending: map_len(&state.messages, workspace_id),
        checks: map_len(&state.checks, workspace_id),
        landings: map_len(&state.landings, workspace_id),
    };
    Ok(Decision {
        events: vec![Event::WorkspaceMoved {
            workspace: workspace.clone(),
            from_root: old.root.clone(),
        }],
        outcome: Outcome::WorkspaceMoved {
            workspace,
            from_root: old.root.clone(),
            kept,
        },
    })
}

fn validate_rebinding(state: &State, workspace: &Workspace) -> Result<(), CoreError> {
    let mut without = state.clone();
    without.workspaces.remove(&workspace.workspace_id);
    validate_workspace(&without, workspace)
}

/// Clear checkout-derived state, drop other workspaces' verified-overlap links to `id`,
/// and advance `id`'s registration revision.
fn clear_checkout_state(state: &mut State, id: &str, sessions: &[String]) {
    for other in state.workspaces.values_mut() {
        if other.workspace_id != id {
            other.verified_overlaps.retain(|linked| linked != id);
        }
    }
    state.units.forget_workspace(id, sessions);
    state.workspace_git.remove(id);
    state.scan_failures.remove(id);
    state.scan_coverage.remove(id);
    state.checkouts.remove(id);
    state.checkout_runs.remove(id);
    state.uncoordinated.remove(id);
    let revision = state.workspace_revisions.entry(id.to_owned()).or_default();
    *revision = revision.saturating_add(1);
}

pub(crate) fn apply_moved(
    state: &mut State,
    workspace: &Workspace,
    from_root: &str,
) -> Result<(), CoreError> {
    let old = registered(state, &workspace.workspace_id)?;
    if old.root != from_root || old.root == workspace.root {
        return Err(error(
            "invalid_event",
            "A move names the workspace's current root and a different new one",
        ));
    }
    validate_rebinding(state, workspace)?;
    let id = workspace.workspace_id.as_str();
    state.workspaces.insert(id.into(), workspace.clone());
    // File versions under the old root say nothing about the new one.
    let sessions: Vec<String> = sessions_of(state, id)
        .map(|s| s.session_id.clone())
        .collect();
    for session in &sessions {
        if let Some(activity) = state.activity.get_mut(session) {
            activity.known.clear();
        }
    }
    clear_checkout_state(state, id, &sessions);
    Ok(())
}

pub(crate) fn decide_remove(
    state: &State,
    workspace_id: &str,
    apply: bool,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    registered(state, workspace_id)?;
    if crate::swarm::live_in(state, workspace_id).is_some() {
        return Err(crate::swarm::workspace_busy());
    }
    refuse_while_in_use(state, workspace_id, now_ms)?;
    let sessions: Vec<&str> = current_sessions(state, workspace_id).collect();
    let ending = WorkspaceEnding {
        sessions: sessions
            .iter()
            .take(MAX_ENDING_SESSIONS)
            .map(|&s| s.to_owned())
            .collect(),
        more_sessions: count(sessions.len().saturating_sub(MAX_ENDING_SESSIONS)),
        intents: count(
            state
                .intents
                .values()
                .filter(|i| i.workspace_id == workspace_id)
                .count(),
        ),
        notes: map_len(&state.notes, workspace_id),
        messages_pending: map_len(&state.messages, workspace_id),
        auto_check: state.auto_checks.get(workspace_id).map(|c| c.name.clone()),
    };
    Ok(Decision {
        events: if apply {
            vec![Event::WorkspaceRemoved {
                workspace_id: workspace_id.to_owned(),
            }]
        } else {
            Vec::new()
        },
        outcome: Outcome::WorkspaceRemoval {
            workspace_id: workspace_id.to_owned(),
            applied: apply,
            ending,
        },
    })
}

/// Remove derived workspace/session state while keeping withdrawn remote links and `writes`.
pub(crate) fn apply_removed(state: &mut State, workspace_id: &str) -> Result<(), CoreError> {
    registered(state, workspace_id)?;
    let id = workspace_id;
    let sessions: Vec<String> = sessions_of(state, id)
        .map(|s| s.session_id.clone())
        .collect();
    state.workspaces.remove(id);
    state.swarms.retain(|_, swarm| swarm.workspace_id != id);
    state
        .replaced_sessions
        .retain(|_, workspace| workspace.as_str() != id);
    for session in &sessions {
        state.sessions.remove(session);
        state.intents.remove(session);
        state.session_liveness.remove(session);
        state.activity.remove(session);
        state.reported_writes.remove(session);
        state.check_notices.remove(session);
        state.retracted_notices.remove(session);
        state.presence.remove(session);
        state.first_writes.remove(session);
        state.unsettled.remove(session);
    }
    state.retracted_notices.retain(|_, notices| {
        notices.retain(|n| n.workspace_id != id);
        !notices.is_empty()
    });
    state.intents.retain(|_, i| i.workspace_id != id);
    state.adoptions.retain(|_, a| a.workspace_id != id);
    state.leases.retain(|_, l| l.workspace_id != id);
    state.turns.retain(|_, t| t.workspace_id != id);
    state
        .turn_queues
        .retain(|_, waiters| waiters.iter().all(|w| w.workspace_id != id));
    state.remote_peers.retain(|_, p| p.workspace_id != id);
    state.remote_sent.remove(id);
    state
        .remote_delivered
        .retain(|key, _| key.rsplit_once(':').is_none_or(|(ws, _)| ws != id));
    state.refusals.retain(|r| r.workspace_id != id);
    state.conflict_waits.remove(id);
    state.checks.remove(id);
    state.landings.remove(id);
    state.interface_notices.remove(id);
    state.renames.remove(id);
    state.trails.remove(id);
    state.notes.remove(id);
    state.messages.remove(id);
    state.message_history.remove(id);
    state.dropped_messages.remove(id);
    state.auto_checks.remove(id);
    state.test_learning.remove(id);
    state.kept_tests.remove(id);
    state.write_runs.remove(id);
    clear_checkout_state(state, id, &sessions);
    Ok(())
}
