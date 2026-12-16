use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use langspan_core::{
    AgentState, CheckResult, CollisionKind, CollisionState, Dashboard, Outcome, StateSummary,
    SwarmMemberState, WaitKind,
};

use super::{
    model::{App, Bucket, LiveText, Relation, State, Wait, Worker},
    onboarding::TOOLS,
};

fn host(worker: &Worker) -> &str {
    TOOLS
        .get(worker.harness)
        .map_or_else(|| worker.display_name(), |tool| tool.0)
}

pub(crate) struct Freshness {
    last_ok: Option<Instant>,
    stale_after: Duration,
}

impl Freshness {
    pub(crate) fn new(ok: bool, now: Instant, stale_after: Duration) -> Self {
        Self {
            last_ok: ok.then_some(now),
            stale_after,
        }
    }

    pub(crate) fn record(&mut self, ok: bool, now: Instant) -> bool {
        if ok {
            self.last_ok = Some(now);
            true
        } else {
            self.last_ok
                .is_some_and(|at| now.saturating_duration_since(at) < self.stale_after)
        }
    }
}

pub(crate) fn snapshot(
    root: &str,
    summary: StateSummary,
    dashboard: &Dashboard,
) -> (StateSummary, Vec<Worker>) {
    let ours = matching_workspaces(root, dashboard);
    if ours.is_empty() {
        return (summary, Vec::new());
    }
    let human = sessions_needing_input(dashboard);
    let queued: BTreeSet<&str> = dashboard
        .push_turns
        .iter()
        .filter(|t| ours.contains(t.workspace_id.as_str()))
        .flat_map(|t| &t.waiting)
        .filter_map(|w| w.session_id.as_deref())
        .collect();
    let holding_turn: BTreeSet<&str> = dashboard
        .push_turns
        .iter()
        .filter(|t| ours.contains(t.workspace_id.as_str()))
        .filter_map(|t| t.holder_session.as_deref())
        .collect();
    let active_leases = workspace_leases(dashboard, &ours);
    let (ws_proofs, ws_receipt) = workspace_checks(dashboard, &ours);

    let mut workers = Vec::new();
    let mut index_by_session: HashMap<&str, usize> = HashMap::new();
    for agent in &dashboard.agents {
        if !agent.local
            || !ours.contains(agent.workspace_id.as_str())
            || agent.state == AgentState::EarlierRun
        {
            continue;
        }
        let Some(sid) = agent.session_id.as_deref() else {
            continue;
        };
        let leased = active_leases
            .get(sid)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let collision = dashboard.collisions.items.iter().find(|item| {
            item.workspace_id == agent.workspace_id
                && item.state == CollisionState::Open
                && item.sessions.first().is_some_and(|id| id == sid)
                && item.kind != CollisionKind::Conflict
                && !matches!(agent.state, AgentState::Ended | AgentState::Exited)
        });
        let file = leased
            .first()
            .copied()
            .or_else(|| agent.editing.first().map(String::as_str))
            .or_else(|| agent.recent.first().map(|r| r.path.as_str()))
            .unwrap_or("");
        let deferred_landing = dashboard
            .denials
            .as_ref()
            .is_some_and(|d| d.deferred_landings.contains(sid));
        let (state, stage) = worker_state(
            agent.state,
            human.contains(sid),
            queued.contains(sid) || deferred_landing,
            holding_turn.contains(sid),
            !file.is_empty(),
        );
        let workspace = dashboard
            .workspaces
            .iter()
            .find(|w| w.workspace_id == agent.workspace_id);
        let worktree = workspace.map_or("", |w| w.root.as_str());
        let ws_branch = workspace.and_then(|w| w.branch_ref.as_deref());
        let branch = agent
            .branch_ref
            .as_deref()
            .or(ws_branch)
            .unwrap_or("-")
            .to_owned();
        let files_touched =
            (agent.editing.len() + agent.recent.len()).max(usize::from(!file.is_empty()));
        let proofs = ws_proofs
            .get(agent.workspace_id.as_str())
            .cloned()
            .unwrap_or_default();
        let receipt = ws_receipt.get(agent.workspace_id.as_str()).cloned();
        let name = member_name(dashboard, sid)
            .unwrap_or_else(|| host_name(&agent.host))
            .to_owned();
        let idx = workers.len();
        index_by_session.insert(sid, idx);
        workers.push(Worker {
            name: "",
            session: sid.to_owned(),
            harness: harness_of(&agent.host),
            branch,
            worktree: worktree.to_owned(),
            stage,
            state,
            minutes_in_stage: (agent.active_age_ms.unwrap_or(0) / 60_000) as usize,
            tokens_per_min: 0,
            file: "",
            symbol: None,
            wait: None,
            retry_after_ms: 1200,
            switching_owner: false,
            door: if state == State::Hold {
                "ONE-WAY"
            } else {
                "TWO-WAY"
            },
            blast_radius: "local workspace",
            files_touched,
            proofs: Vec::new(),
            error: None,
            pr: None,
            pr_title: None,
            live: LiveText {
                session_id: Some(sid.to_owned()),
                name: Some(name),
                file: Some(file.to_owned()),
                symbol: None,
                wait_symbol: None,
                proofs,
                receipt,
                live: true,
                refusal: None,
                deferred_landing,
                collision: collision.and_then(|c| Some((c.kind, c.paths.first()?.clone()))),
                leases: leased.iter().map(|path| (*path).to_owned()).collect(),
                pane: session_pane(dashboard, sid),
            },
        });
    }

    attach_semantic_refusals(dashboard, &active_leases, &index_by_session, &mut workers);
    attach_conflict_waits(
        dashboard,
        &ours,
        &active_leases,
        &index_by_session,
        &mut workers,
    );
    (summary, workers)
}

type Proofs<'a> = HashMap<&'a str, Vec<(String, bool)>>;

fn workspace_checks<'a>(
    dashboard: &'a Dashboard,
    ours: &BTreeSet<&str>,
) -> (Proofs<'a>, HashMap<&'a str, String>) {
    let mut proofs: Proofs<'a> = HashMap::new();
    let mut receipts: HashMap<&str, String> = HashMap::new();
    for check in &dashboard.checks {
        if !ours.contains(check.workspace_id.as_str()) {
            continue;
        }
        proofs
            .entry(check.workspace_id.as_str())
            .or_default()
            .push((
                check.name.clone(),
                matches!(check.result, CheckResult::Passed { .. }),
            ));
        receipts
            .entry(check.workspace_id.as_str())
            .or_insert_with(|| short_oid(&check.tree_oid));
    }
    (proofs, receipts)
}

fn member_name<'a>(dashboard: &'a Dashboard, sid: &str) -> Option<&'a str> {
    (dashboard.swarms.iter())
        .flat_map(|view| &view.swarm.members)
        .find(|m| m.reservation.session_id == sid)
        .map(|m| m.reservation.name.as_str())
}

pub(crate) fn host_name(host: &str) -> &str {
    TOOLS.get(harness_of(host)).map_or(host, |tool| tool.0)
}

fn session_pane(dashboard: &Dashboard, sid: &str) -> Option<(String, String)> {
    dashboard.swarms.iter().find_map(|view| {
        let member = view
            .swarm
            .members
            .iter()
            .find(|m| m.reservation.session_id == sid)?;
        Some((
            view.swarm.swarm_id.clone(),
            member.pane.as_ref()?.pane_id.clone(),
        ))
    })
}

fn workspace_leases<'a>(
    dashboard: &'a Dashboard,
    ours: &BTreeSet<&str>,
) -> HashMap<&'a str, Vec<&'a str>> {
    let mut leases: HashMap<&str, Vec<&str>> = HashMap::new();
    for edit in &dashboard.editing {
        if ours.contains(edit.workspace_id.as_str()) {
            leases.entry(&edit.session_id).or_default().push(&edit.path);
        }
    }
    leases
}

fn sessions_needing_input(dashboard: &Dashboard) -> BTreeSet<&str> {
    dashboard
        .swarms
        .iter()
        .filter(|s| !s.swarm.stopped && s.swarm.ended.is_none())
        .flat_map(|s| &s.swarm.members)
        .filter(|m| {
            m.state == SwarmMemberState::Joined
                && m.waiting
                    .is_some_and(|w| matches!(w.kind, WaitKind::Permission | WaitKind::Question))
        })
        .map(|m| m.reservation.session_id.as_str())
        .collect()
}

fn worker_state(
    state: AgentState,
    needs_human: bool,
    queued: bool,
    holds_turn: bool,
    has_file: bool,
) -> (State, usize) {
    let stage = if holds_turn { 4 } else { 1 };
    match state {
        AgentState::Ended | AgentState::Exited => (State::Settled, 4),
        _ if needs_human => (State::Hold, stage),
        _ if queued => (State::Waiting, 4),
        AgentState::Editing => (State::Moving, stage),
        AgentState::Active if holds_turn || has_file => (State::Moving, stage),
        AgentState::Active => (State::Moving, 0),
        _ => (State::Soaking, 0),
    }
}

fn attach_conflict_waits(
    dashboard: &Dashboard,
    ours: &BTreeSet<&str>,
    active_leases: &HashMap<&str, Vec<&str>>,
    index_by_session: &HashMap<&str, usize>,
    workers: &mut [Worker],
) {
    let mut candidates: Vec<(&str, &str, &str)> = Vec::new();
    if let Some(denials) = &dashboard.denials {
        for conflict in denials.conflicts.iter().filter(|c| c.semantic.is_none()) {
            for holder in &conflict.holders {
                for path in &conflict.paths {
                    candidates.push((conflict.session_id.as_str(), holder.as_str(), path.as_str()));
                }
            }
        }
    }
    for item in &dashboard.collisions.items {
        if item.kind != CollisionKind::Conflict
            || item.state != CollisionState::Open
            || !ours.contains(item.workspace_id.as_str())
        {
            continue;
        }
        if let Some((waiter, holders)) = item.sessions.split_first() {
            for holder in holders {
                for path in &item.paths {
                    candidates.push((waiter, holder, path));
                }
            }
        }
    }
    for (waiter_sid, holder_sid, path) in candidates {
        let (Some(&waiter_idx), Some(&owner_idx)) = (
            index_by_session.get(waiter_sid),
            index_by_session.get(holder_sid),
        ) else {
            continue;
        };
        let Ok([waiter, owner]) = workers.get_disjoint_mut([waiter_idx, owner_idx]) else {
            continue;
        };
        if waiter.wait.is_some()
            || waiter.live.refusal.is_some()
            || waiter.state == State::Settled
            || active_leases.contains_key(waiter_sid)
            || owner.wait.is_some()
            || owner.state.hidden()
            || !holds_path(active_leases, holder_sid, path)
        {
            continue;
        }
        let symbol = semantic_symbol(dashboard, ours, holder_sid, path);
        owner.live.file = Some(path.to_owned());
        if let Some(sym) = &symbol {
            owner.live.symbol = Some(sym.clone());
        }
        waiter.wait = Some(Wait {
            owner: owner_idx,
            relation: Relation::SameFile,
        });
        waiter.live.file = Some(path.to_owned());
        waiter.live.wait_symbol = symbol;
        waiter.files_touched = waiter.files_touched.max(1);
        waiter.state = State::Waiting;
        waiter.stage = 0;
    }
}

fn semantic_symbol(
    dashboard: &Dashboard,
    ours: &BTreeSet<&str>,
    holder_sid: &str,
    path: &str,
) -> Option<String> {
    dashboard
        .interface_changes
        .iter()
        .find(|notice| {
            ours.contains(notice.workspace_id.as_str())
                && notice.by_session.as_deref() == Some(holder_sid)
                && notice.dependents.iter().any(|dep| dep == path)
        })
        .and_then(|notice| notice.changes.first())
        .map(|change| change.name.clone())
}

fn holds_path(active_leases: &HashMap<&str, Vec<&str>>, sid: &str, path: &str) -> bool {
    active_leases
        .get(sid)
        .is_some_and(|paths| paths.contains(&path))
}

pub(crate) fn scoped_events(
    root: &str,
    dashboard: &Dashboard,
    rows: Vec<langspan_core::DashboardEvent>,
) -> Vec<langspan_core::DashboardEvent> {
    let ours = matching_workspaces(root, dashboard);
    let places = crate::dashboard::places(dashboard, &rows);
    let mut rows: Vec<_> = rows
        .into_iter()
        .zip(places)
        .filter(|(_, place)| place.as_deref().is_some_and(|w| ours.contains(w)))
        .map(|(row, _)| row)
        .collect();
    crate::dashboard::hide_snapshot_ignored(dashboard, &mut rows);
    rows
}

fn matching_workspaces<'a>(root: &str, dashboard: &'a Dashboard) -> BTreeSet<&'a str> {
    let matched = dashboard
        .workspaces
        .iter()
        .filter(|w| {
            let base = w.root.trim_end_matches('/');
            root == w.root
                || root
                    .strip_prefix(base)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|w| w.root.len());
    let Some(ws) = matched else {
        return BTreeSet::new();
    };
    let mut set = BTreeSet::from([ws.workspace_id.as_str()]);
    if let Some(group) = ws.group.as_deref() {
        for other in &dashboard.workspaces {
            if other.group.as_deref() == Some(group) {
                set.insert(other.workspace_id.as_str());
            }
        }
    }
    set
}

fn harness_of(host: &str) -> usize {
    match host {
        "claude-code" | "claude" => 0,
        "codex" => 1,
        "grok" | "grok-build" => 2,
        "antigravity" | "agy" => 3,
        "cursor" => 4,
        _ => usize::MAX,
    }
}

fn short_oid(oid: &str) -> String {
    let short: String = oid.chars().take(7).collect();
    if short.is_empty() {
        "current checks pending".to_owned()
    } else {
        format!("oid {short}")
    }
}

fn area(path: &str) -> &str {
    let mut parts = path.split('/');
    match (parts.next(), parts.next()) {
        (Some("crates"), Some(name)) => name,
        (Some(first), Some(_)) => first,
        _ => path,
    }
}

fn free(worker: &Worker, file: &str) -> bool {
    worker.wait.is_none()
        && !worker.state.hidden()
        && (worker.display_file() == file || worker.live.leases.iter().any(|held| held == file))
}

fn attach_semantic_refusals(
    dashboard: &Dashboard,
    active_leases: &HashMap<&str, Vec<&str>>,
    index_by_session: &HashMap<&str, usize>,
    workers: &mut [Worker],
) {
    let mut placed = BTreeSet::new();
    let rows = dashboard.denials.iter().flat_map(|d| &d.semantic_conflicts);
    for row in rows {
        let (Some(semantic), Some(holder)) = (&row.semantic, row.holders.first()) else {
            continue;
        };
        let path = &semantic.requested_scope;
        let (Some(&waiter), Some(&owner_idx)) = (
            index_by_session.get(row.session_id.as_str()),
            index_by_session.get(holder.as_str()),
        ) else {
            continue;
        };
        let Ok([waiter, owner]) = workers.get_disjoint_mut([waiter, owner_idx]) else {
            continue;
        };
        if waiter.live.refusal.is_some()
            || !holds_path(active_leases, holder, &semantic.holder_scope)
        {
            continue;
        }
        if placed.insert(owner_idx) {
            owner.live.file = Some(semantic.holder_scope.clone());
        }
        waiter.live.file = Some(path.clone());
        waiter.live.refusal = Some(Outcome::SemanticConflict {
            semantic_status: None,
            holder_session_id: holder.clone(),
            symbol: semantic.symbol.clone(),
            edge: semantic.edge.clone(),
            requested_scope: path.clone(),
            holder_scope: semantic.holder_scope.clone(),
            retry_after_ms: semantic.retry_after_ms,
            summary: String::new(),
        });
    }
}

pub(crate) fn semantic_conflict(app: &mut App, requester: &str, outcome: &Outcome) -> bool {
    let Outcome::SemanticConflict {
        holder_session_id,
        symbol,
        edge,
        requested_scope,
        holder_scope,
        retry_after_ms,
        ..
    } = outcome
    else {
        return false;
    };
    if edge.relation != "uses" || edge.hops != 1 || edge.symbol != *symbol {
        return false;
    }
    let Some(data) = app.fixtures.get_mut(app.fixture) else {
        return false;
    };
    let workers = &data.workers;
    let owner = workers.iter().position(|w| {
        w.session == *holder_session_id
            && free(w, holder_scope)
            && (w.live.live || w.symbol == Some(symbol.as_str()))
    });
    let requester = workers
        .iter()
        .position(|w| w.session == requester && free(w, requested_scope))
        .filter(|&id| {
            !workers
                .iter()
                .any(|w| w.wait.is_some_and(|e| e.owner == id))
        });
    let (Some(owner), Some(requester)) = (owner, requester) else {
        return false;
    };
    let (Some(held), Some(paused)) = (workers.get(owner), workers.get(requester)) else {
        return false;
    };
    if owner == requester {
        return false;
    }
    let relation = held.symbol.map_or(Relation::SameFile, Relation::Uses);
    let notice = format!(
        "Breaking change prevented: {} paused on {} while {} updates {symbol} in {}",
        host(paused),
        paused.display_file(),
        host(held),
        area(holder_scope)
    );
    let active = paused.state.bucket() == Bucket::Active;
    if active {
        data.summary.active = data.summary.active.saturating_sub(1);
        data.summary.waiting += 1;
    }
    data.summary.collisions_avoided_today += 1;
    data.notice = Some(notice);
    if let Some(paused) = data.workers.get_mut(requester) {
        paused.wait = Some(Wait { owner, relation });
        if relation == Relation::SameFile {
            paused.live.wait_symbol = Some(symbol.clone());
        }
        if active {
            paused.state = State::Waiting;
        }
        paused.tokens_per_min = 0;
        paused.retry_after_ms = *retry_after_ms;
    }
    if let Some(held) = data.workers.get_mut(owner)
        && held.display_symbol().is_none()
    {
        held.live.symbol = Some(symbol.clone());
    }
    data.tokens_per_min = data
        .workers
        .iter()
        .map(|worker| worker.tokens_per_min)
        .sum();
    true
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use langspan_core::{
        AgentRow, AgentState, CollisionList, Dashboard, DenialRow, Denials, EditRow, StateSummary,
        WorkspaceRow,
    };

    use super::{Freshness, snapshot};
    use crate::tui::model::State;

    fn empty_dashboard() -> Dashboard {
        Dashboard {
            swarms: Vec::new(),
            more_swarms: 0,
            generation: 1,
            uptime_ms: Some(1000),
            active_agents: 0,
            teammates_heard: 0,
            teammates_known: 0,
            agents: Vec::new(),
            more_agents: 0,
            editing: Vec::new(),
            more_editing: 0,
            overlaps: Vec::new(),
            more_overlaps: 0,
            interface_changes: Vec::new(),
            more_interface_changes: 0,
            denials: None,
            checks: Vec::new(),
            more_checks: 0,
            landings: Vec::new(),
            more_landings: 0,
            push_turns: Vec::new(),
            more_push_turns: 0,
            messages: Vec::new(),
            more_messages: 0,
            notes: Vec::new(),
            more_notes: 0,
            workspaces: vec![WorkspaceRow {
                workspace_id: "w1".into(),
                group: Some("repo-1".into()),
                root: "/tmp/repo".into(),
                branch_ref: Some("main".into()),
                sessions: 2,
                scan_failure: None,
                publishing: None,
                teammates: 0,
                coverage: None,
            }],
            more_workspaces: 0,
            uninstalled_hosts: Vec::new(),
            clock_anchor: None,
            refused_roots: Vec::new(),
            collisions: CollisionList::default(),
        }
    }

    fn agent(host: &str, session: &str, state: AgentState, editing: Vec<&str>) -> AgentRow {
        AgentRow {
            id: Some(format!("local:{host}.{session}")),
            group: Some("repo-1".into()),
            local: true,
            machine: None,
            host: host.into(),
            session: session.into(),
            session_id: Some(format!("{host}.{session}")),
            workspace_id: "w1".into(),
            branch_ref: Some("main".into()),
            task: None,
            intent: None,
            editing: editing.into_iter().map(str::to_owned).collect(),
            recent: Vec::new(),
            more_files: 0,
            state,
            liveness: None,
            active_age_ms: Some(60_000),
            heard_age_ms: None,
            adopted_by: None,
            adopted: Vec::new(),
        }
    }

    #[test]
    fn a_grok_swarm_member_uses_its_roster_name_with_claude_compatible_hooks() {
        let mut dash = empty_dashboard();
        dash.agents
            .push(agent("claude-code", "abc12345", AgentState::Active, vec![]));
        dash.swarms.push(serde_json::from_value(serde_json::json!({
            "swarm_id": "crew", "workspace_id": "w1", "stopped": false,
            "started": {"generation": 1, "at_ms": 0},
            "members": [{"name": "grok-2", "host": "claude-code",
                         "session_id": "claude-code.abc12345", "lead": false, "state": "joined"}]
        })).unwrap());
        let (_, workers) = snapshot("/tmp/repo", StateSummary::default(), &dash);
        assert_eq!(workers[0].display_name(), "grok-2");
    }

    #[test]
    fn snapshot_projects_contested_root_and_clears_after_release() {
        let mut dash = empty_dashboard();
        dash.agents = vec![
            agent(
                "claude-code",
                "aaaaaaaa",
                AgentState::Editing,
                vec!["src/lib.rs"],
            ),
            agent("codex", "bbbbbbbb", AgentState::Active, Vec::new()),
        ];
        dash.editing = vec![EditRow {
            workspace_id: "w1".into(),
            path: "src/lib.rs".into(),
            session_id: "claude-code.aaaaaaaa".into(),
            expires_in_ms: 30_000,
            base_unknown: false,
        }];
        dash.denials = Some(Denials {
            deferred_landings: Default::default(),
            conflicts: vec![DenialRow {
                session_id: "codex.bbbbbbbb".into(),
                paths: vec!["src/lib.rs".into()],
                more_paths: 0,
                holders: vec!["claude-code.aaaaaaaa".into()],
                age_ms: None,
                semantic: None,
            }],
            more_conflicts: false,
            stale_refusals: Vec::new(),
            more_stale_refusals: false,
            window: 5000,
            semantic_conflicts: Vec::new(),
        });

        let (_, workers) = snapshot("/tmp/repo", StateSummary::default(), &dash);
        assert_eq!(workers.len(), 2);
        assert_eq!(workers[0].state, State::Moving);
        assert!(workers[0].wait.is_none());
        assert_eq!(workers[0].display_file(), "src/lib.rs");
        assert_eq!(workers[1].state, State::Waiting);
        assert_eq!(workers[1].wait.map(|w| w.owner), Some(0));
        assert_eq!(workers[1].display_file(), "src/lib.rs");

        dash.editing.clear();
        let (_, released) = snapshot("/tmp/repo", StateSummary::default(), &dash);
        assert!(released.iter().all(|w| w.wait.is_none()));
    }

    #[test]
    fn freshness_holds_through_transient_miss_expires_and_recovers() {
        let t0 = Instant::now();
        let mut clock = Freshness::new(true, t0, Duration::from_secs(2));
        assert!(clock.record(false, t0 + Duration::from_millis(500)));
        assert!(!clock.record(false, t0 + Duration::from_secs(2)));
        assert!(clock.record(true, t0 + Duration::from_secs(3)));
        assert!(clock.record(false, t0 + Duration::from_millis(4500)));
    }
}
