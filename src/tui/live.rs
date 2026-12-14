use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use langspan_core::{
    AgentState, CheckResult, CollisionKind, CollisionState, Dashboard, StateSummary,
    SwarmMemberState, WaitKind,
};

use super::model::{LiveText, Relation, State, Wait, Worker};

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
    let ws_info: HashMap<&str, (&str, Option<&str>)> = dashboard
        .workspaces
        .iter()
        .map(|w| {
            (
                w.workspace_id.as_str(),
                (w.root.as_str(), w.branch_ref.as_deref()),
            )
        })
        .collect();
    let human: BTreeSet<&str> = dashboard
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
        .collect();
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
    let mut active_leases: HashMap<&str, Vec<&str>> = HashMap::new();
    for edit in &dashboard.editing {
        if ours.contains(edit.workspace_id.as_str()) {
            active_leases
                .entry(edit.session_id.as_str())
                .or_default()
                .push(edit.path.as_str());
        }
    }
    let mut ws_proofs: HashMap<&str, Vec<(String, bool)>> = HashMap::new();
    let mut ws_receipt: HashMap<&str, String> = HashMap::new();
    for check in &dashboard.checks {
        if !ours.contains(check.workspace_id.as_str()) {
            continue;
        }
        ws_proofs
            .entry(check.workspace_id.as_str())
            .or_default()
            .push((
                check.name.clone(),
                matches!(check.result, CheckResult::Passed { .. }),
            ));
        ws_receipt
            .entry(check.workspace_id.as_str())
            .or_insert_with(|| short_oid(&check.tree_oid));
    }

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
        let file = leased
            .first()
            .copied()
            .or_else(|| agent.editing.first().map(String::as_str))
            .or_else(|| agent.recent.first().map(|r| r.path.as_str()))
            .unwrap_or("");
        let (state, stage) = match agent.state {
            AgentState::Ended | AgentState::Exited => (State::Settled, 4),
            _ if human.contains(sid) => {
                (State::Hold, if holding_turn.contains(sid) { 4 } else { 1 })
            }
            _ if queued.contains(sid) => (State::Waiting, 4),
            AgentState::Editing => (
                State::Moving,
                if holding_turn.contains(sid) { 4 } else { 1 },
            ),
            AgentState::Active => (
                State::Moving,
                if holding_turn.contains(sid) {
                    4
                } else if !file.is_empty() {
                    1
                } else {
                    0
                },
            ),
            _ => (State::Soaking, 0),
        };
        let (worktree, ws_branch) = ws_info
            .get(agent.workspace_id.as_str())
            .copied()
            .unwrap_or(("", None));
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
        let name = if agent.session.is_empty() {
            sid.to_owned()
        } else {
            agent.session.clone()
        };
        let idx = workers.len();
        index_by_session.insert(sid, idx);
        workers.push(Worker {
            name: "",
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
            },
        });
    }

    attach_conflict_waits(
        dashboard,
        &ours,
        &active_leases,
        &index_by_session,
        &mut workers,
    );
    (summary, workers)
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
        for conflict in &denials.conflicts {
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
        for path in &item.paths {
            let Some(holder) = item
                .sessions
                .iter()
                .find(|sid| holds_path(active_leases, sid.as_str(), path.as_str()))
            else {
                continue;
            };
            for waiter in &item.sessions {
                if waiter != holder {
                    candidates.push((waiter.as_str(), holder.as_str(), path.as_str()));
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
        if waiter_idx == owner_idx
            || workers[waiter_idx].wait.is_some()
            || workers[waiter_idx].state == State::Settled
            || active_leases.contains_key(waiter_sid)
            || workers[owner_idx].wait.is_some()
            || workers[owner_idx].state.hidden()
            || !holds_path(active_leases, holder_sid, path)
        {
            continue;
        }
        let symbol = semantic_symbol(dashboard, ours, holder_sid, path);
        workers[owner_idx].live.file = Some(path.to_owned());
        if let Some(sym) = &symbol {
            workers[owner_idx].live.symbol = Some(sym.clone());
        }
        workers[waiter_idx].wait = Some(Wait {
            owner: owner_idx,
            relation: Relation::SameFile,
        });
        workers[waiter_idx].live.file = Some(path.to_owned());
        workers[waiter_idx].live.wait_symbol = symbol;
        workers[waiter_idx].files_touched = workers[waiter_idx].files_touched.max(1);
        workers[waiter_idx].state = State::Waiting;
        workers[waiter_idx].stage = 0;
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
            conflicts: vec![DenialRow {
                session_id: "codex.bbbbbbbb".into(),
                paths: vec!["src/lib.rs".into()],
                more_paths: 0,
                holders: vec!["claude-code.aaaaaaaa".into()],
                age_ms: None,
            }],
            more_conflicts: false,
            stale_refusals: Vec::new(),
            more_stale_refusals: false,
            window: 5000,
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
