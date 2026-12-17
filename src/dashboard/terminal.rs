use super::{hide_snapshot_ignored, read_events, read_snapshot};
use crate::text::clean;
use langspan_core::DashboardEvent;
use std::collections::HashMap;
use std::path::Path;

const ROWS: u32 = 400;
const RECENT_MS: u64 = 10 * 60 * 1000;
#[derive(Debug, Clone, Default)]
pub(crate) struct Live {
    /// The swarms shown: the one asked for, or every running one.
    pub(crate) swarms: Vec<SwarmLive>,
    /// Running swarms the snapshot left out.
    pub(crate) more_swarms: u32,
    pub(crate) problems: usize,
    /// Writes still held by a live lease, per session with a step in the last 10 minutes.
    pub(crate) recent_sessions: HashMap<String, usize>,
}

impl Live {
    pub(crate) fn held_recent(&self) -> usize {
        self.recent_sessions.values().sum()
    }
}

/// A running swarm as its control pane shows it (ADR 0063 item 10).
#[derive(Debug, Clone, Default)]
pub(crate) struct SwarmLive {
    pub(crate) ended: Option<langspan_core::SwarmEnd>,
    pub(crate) notice_count: u32,
    pub(crate) swarm_id: String,
    pub(crate) workspace_id: String,
    /// Lead first, then in the order they were reserved.
    pub(crate) members: Vec<SwarmLane>,
    /// The member the flag and the jump key name: the coordinator's ranking.
    pub(crate) waiting: Option<usize>,
    /// The task ledger's progress; `None` until a member's list is read.
    pub(crate) tasks: Option<Tasks>,
    /// Sessions working in the workspace that are not members (item 12).
    pub(crate) outside: Vec<Outside>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SwarmLane {
    pub(crate) name: String,
    pub(crate) session_id: String,
    pub(crate) lead: bool,
    pub(crate) state: langspan_core::SwarmMemberState,
    pub(crate) pane_id: Option<String>,
    pub(crate) wait: Option<langspan_core::WaitKind>,
    pub(crate) inferred: bool,
    pub(crate) activity: Option<String>,
    /// The session's task or intent and the file it is editing, when known.
    pub(crate) work: Option<String>,
}

/// A session outside the swarm: coordinated and messageable, with no pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outside {
    pub(crate) session_id: String,
    pub(crate) label: String,
}

/// How many of the swarm's tasks are in each state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tasks {
    pub(crate) total: usize,
    pub(crate) done: usize,
    pub(crate) verified: usize,
    pub(crate) claimed: usize,
    pub(crate) blocked: usize,
}

/// One reader per coordinator connection. Keep its cursor between refreshes.
#[derive(Default)]
pub(crate) struct Reader {
    generation: Option<u64>,
    after: u64,
    events: Vec<DashboardEvent>,
}

impl Reader {
    pub(crate) fn read(
        &mut self,
        state_dir: &Path,
        edits: fn(&str) -> bool,
        swarm_id: Option<&str>,
    ) -> Result<Live, crate::Error> {
        let snapshot = read_snapshot(state_dir)?;
        if self.generation != Some(snapshot.generation) {
            *self = Self {
                generation: Some(snapshot.generation),
                ..Self::default()
            };
        }

        let width = u64::from(ROWS);
        let mut start = self.after;
        let probe = read_events(state_dir, start.saturating_add(width), 1)?;
        if !probe.events.is_empty() {
            let mut lo = probe.next;
            let mut step = width;
            loop {
                let hi = lo.saturating_add(step);
                let page = read_events(state_dir, hi, 1)?;
                if page.events.is_empty() {
                    let mut upper = hi;
                    while upper.saturating_sub(lo) > width {
                        let mid = lo + (upper - lo) / 2;
                        let page = read_events(state_dir, mid, 1)?;
                        if page.events.is_empty() {
                            upper = mid;
                        } else {
                            lo = page.next;
                        }
                    }
                    start = lo.saturating_sub(width);
                    break;
                }
                lo = page.next;
                step = step.saturating_mul(2);
            }
        }

        let mut cursor = start;
        let mut additions = Vec::new();
        let end = start.saturating_add(2 * width);
        while cursor < end {
            let mut page = read_events(state_dir, cursor, (end - cursor).min(width) as u32)?;
            if page.events.is_empty() {
                break;
            }
            if page.next <= cursor {
                return Err("the dashboard event cursor did not advance".into());
            }
            cursor = page.next;
            additions.append(&mut page.events);
        }
        hide_snapshot_ignored(&snapshot, &mut additions);
        additions.retain(|e| e.kind != "session_liveness_observed");
        if start > self.after {
            self.events.clear();
        }
        self.events.extend(additions);
        self.events
            .drain(..self.events.len().saturating_sub(ROWS as usize));
        self.after = cursor;

        let mut live = project(
            &snapshot,
            &self.events,
            edits,
            crate::store::wall_now_ms(),
            swarm_id,
        );
        for swarm in &mut live.swarms {
            swarm.tasks = tasks(state_dir, swarm);
        }
        Ok(live)
    }
}

/// An event's daemon time as wall-clock time, from the clock anchor of its
/// own run: the newest `clock_anchored` row before it, else the
/// coordinator's current anchor unless a later anchor shows the row is from
/// an earlier run. `None` without one, as on the web.
fn clock<'a>(
    snapshot: &'a langspan_core::Dashboard,
    events: &'a [DashboardEvent],
) -> impl Fn(&DashboardEvent) -> Option<u64> + 'a {
    let anchors: Vec<(u64, u64, u64)> = events
        .iter()
        .filter(|e| e.kind == "clock_anchored")
        .filter_map(|e| Some((e.seq, e.wall_ms?, e.clock_ms?)))
        .collect();
    move |e| {
        let at = e.at_ms?;
        let (wall, clock) = match anchors.iter().rev().find(|(seq, ..)| *seq < e.seq) {
            Some((_, wall, clock)) => (*wall, *clock),
            None if anchors.is_empty() => {
                let anchor = snapshot.clock_anchor.as_ref()?;
                (anchor.wall_ms, anchor.clock_ms)
            }
            None => return None,
        };
        Some((wall + at).saturating_sub(clock))
    }
}

fn project(
    snapshot: &langspan_core::Dashboard,
    events: &[DashboardEvent],
    edits: fn(&str) -> bool,
    now_ms: u64,
    swarm_id: Option<&str>,
) -> Live {
    let wall = clock(snapshot, events);
    let mut recent_sessions = HashMap::new();
    for event in events {
        let Some(session) = &event.session_id else {
            continue;
        };
        if wall(event).is_none_or(|at| at.saturating_add(RECENT_MS) <= now_ms) {
            continue;
        }
        let worked = match event.kind.as_str() {
            "write_refused" => true,
            "message_sent" | "message_acknowledged" => event.message_id.is_some(),
            "source_observed" => {
                event.origin == Some(langspan_core::SourceOrigin::Read) && !event.paths.is_empty()
            }
            "operation_observed" => {
                event.result == Some(langspan_core::ToolResult::Succeeded)
                    && (!event.tool.as_deref().is_some_and(edits) || !event.paths.is_empty())
            }
            _ => false,
        };
        if worked {
            let held = event.kind == "write_refused"
                && snapshot.editing.iter().any(|lease| {
                    event.workspace_id.as_ref() == Some(&lease.workspace_id)
                        && lease.session_id != *session
                        && event.paths.contains(&lease.path)
                });
            *recent_sessions.entry(session.clone()).or_default() += usize::from(held);
        }
    }
    Live {
        swarms: swarms(snapshot, swarm_id),
        more_swarms: snapshot.more_swarms,
        problems: snapshot.uninstalled_hosts.len()
            + snapshot.refused_roots.len()
            + snapshot
                .workspaces
                .iter()
                .filter(|w| w.scan_failure.is_some())
                .count(),
        recent_sessions,
    }
}
/// The swarms to show, each member's lane with its wait and current work.
pub(crate) fn swarms(snapshot: &langspan_core::Dashboard, id: Option<&str>) -> Vec<SwarmLive> {
    use langspan_core::AgentState;
    let agent =
        |session: &str| (snapshot.agents.iter()).find(|a| a.session_id.as_deref() == Some(session));
    let mut shown = Vec::new();
    for view in &snapshot.swarms {
        let swarm = &view.swarm;
        if id.is_some_and(|id| id != swarm.swarm_id) {
            continue;
        }
        let mut members: Vec<SwarmLane> = (swarm.members.iter())
            .map(|m| SwarmLane {
                name: clean(&m.reservation.name, 120),
                session_id: m.reservation.session_id.clone(),
                lead: m.reservation.lead,
                state: m.state,
                pane_id: m.pane.as_ref().map(|p| p.pane_id.clone()),
                wait: m.waiting.map(|w| w.kind),
                inferred: m.waiting.is_some_and(crate::protocol::inferred_wait),
                activity: (m.reservation.host == langspan_core::ANTIGRAVITY_HOST).then(|| {
                    agent(&m.reservation.session_id)
                        .and_then(|a| a.active_age_ms)
                        .map_or_else(
                            || "last activity unknown".into(),
                            |age| format!("last activity {}", crate::text::age(age)),
                        )
                }),
                work: agent(&m.reservation.session_id).and_then(|a| {
                    let said: Vec<&str> =
                        [a.task.as_ref().or(a.intent.as_ref()), a.editing.first()]
                            .into_iter()
                            .flatten()
                            .map(String::as_str)
                            .collect();
                    (!said.is_empty()).then(|| clean(&said.join(" · "), 240))
                }),
            })
            .collect();
        members.sort_by_key(|m| !m.lead);
        let waiting = (view.waiting.as_ref())
            .and_then(|w| members.iter().position(|m| m.session_id == w.session_id));
        let outside = (snapshot.agents.iter())
            .filter(|a| {
                a.workspace_id == swarm.workspace_id
                    && !matches!(
                        a.state,
                        AgentState::Ended | AgentState::Exited | AgentState::EarlierRun
                    )
            })
            .filter_map(|a| {
                let session = a.session_id.as_ref()?;
                if members.iter().any(|m| &m.session_id == session) {
                    return None;
                }
                let mut label = format!("{} {}", a.host, a.session);
                if let Some(task) = a.task.as_ref().or(a.intent.as_ref()) {
                    label.push_str(" · ");
                    label.push_str(task);
                }
                Some(Outside {
                    session_id: session.clone(),
                    label: clean(&label, 240),
                })
            })
            .collect();
        shown.push(SwarmLive {
            ended: swarm.ended.clone().map(|mut e| {
                e.summary = e.summary.as_ref().map(|s| clean(s, 400));
                e
            }),
            notice_count: view.notice_count,
            swarm_id: swarm.swarm_id.clone(),
            workspace_id: swarm.workspace_id.clone(),
            members,
            waiting,
            tasks: None,
            outside,
        });
    }
    shown
}

/// The ledger's progress, read the way `langspan task list --session`
/// reads it: as a joined member, the lead first. `None` when no member can
/// read it, such as before any has joined.
fn tasks(state_dir: &Path, swarm: &SwarmLive) -> Option<Tasks> {
    use langspan_core::{Command, Outcome, SwarmMemberState, TaskState};
    let reader = (swarm.members.iter()).find(|m| m.state == SwarmMemberState::Joined)?;
    let mut counts = Tasks::default();
    let mut after = None;
    for _ in 0..8 {
        let command = Command::TaskList {
            session_id: reader.session_id.clone(),
            after: after.take(),
        };
        let Ok(Outcome::TaskLedger { tasks, next }) = super::ask_coordinator(state_dir, command)
        else {
            return None;
        };
        for task in &tasks {
            counts.total += 1;
            match task.state {
                TaskState::Done => counts.done += 1,
                TaskState::Verified => counts.verified += 1,
                TaskState::Claimed => counts.claimed += 1,
                TaskState::Blocked => counts.blocked += 1,
                TaskState::Open => {}
            }
        }
        after = next;
        if after.is_none() {
            return Some(counts);
        }
    }
    Some(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{ClockAnchor, Command, Outcome, State, decide};
    use serde_json::json;

    #[test]
    fn project_counts_recent_sessions_individual_holds_and_attention_rows() {
        let Outcome::Dashboard { mut dashboard } =
            decide(&State::default(), &Command::Dashboard, "read", 0).outcome
        else {
            panic!("expected dashboard");
        };
        dashboard.clock_anchor = Some(ClockAnchor {
            generation: 1,
            wall_ms: 1000,
            clock_ms: 100,
        });
        dashboard.uninstalled_hosts.push("codex".into());
        dashboard.refused_roots = serde_json::from_value(json!([{
            "workspace_id": "w", "root": "/other", "registered_root": "/work",
            "refusals": 7, "age_ms": 5
        }]))
        .unwrap();
        dashboard.workspaces = serde_json::from_value(json!([
            {"workspace_id":"healthy","root":"/a","sessions":0,"teammates":0},
            {"workspace_id":"failed","root":"/b","sessions":0,"teammates":0,
             "scan_failure":{"detail":"unavailable"}}
        ]))
        .unwrap();
        let event = |seq, kind, who, at| {
            DashboardEvent::new(seq, kind, Some(who), Some("w"), Some(at), vec![])
        };
        let mut read = event(4, "source_observed", "reader", 104);
        read.origin = Some(langspan_core::SourceOrigin::Read);
        read.paths.push("lib.rs".into());
        let mut edit = event(5, "operation_observed", "empty edit", 105);
        edit.tool = Some("Edit".into());
        edit.result = Some(langspan_core::ToolResult::Succeeded);
        let mut events = [
            event(1, "write_refused", "expired", 100),
            event(2, "write_refused", "writer", 101),
            event(3, "write_refused", "writer", 102),
            read,
            edit,
            event(6, "message_sent", "missing id", 106),
        ];
        for refusal in &mut events[..3] {
            refusal.paths.push("a.rs".into());
        }
        dashboard.editing = serde_json::from_value(json!([{"workspace_id":"w","path":"a.rs",
            "session_id":"holder","expires_in_ms":1,"base_unknown":false}]))
        .unwrap();
        let live = project(&dashboard, &events, |tool| tool == "Edit", 601_000, None);
        assert_eq!(live.recent_sessions.len(), 2);
        assert_eq!(live.recent_sessions.get("writer"), Some(&2));
        assert_eq!(live.recent_sessions.get("reader"), Some(&0));
        assert_eq!(live.held_recent(), 2);
        assert_eq!(live.problems, 3);
    }

    #[test]
    fn held_count_clears_once_the_holder_releases() {
        let mut state = State::default();
        let mut send = |command: serde_json::Value, now| {
            let command: Command = serde_json::from_value(command).unwrap();
            let decision = decide(&state, &command, &format!("req{now}"), now);
            for event in &decision.events {
                langspan_core::apply(&mut state, event).unwrap();
            }
            decision.outcome
        };
        send(
            json!({"op":"workspace_register","workspace_id":"w","root":"/work/w"}),
            0,
        );
        for session in ["holder", "peer"] {
            send(
                json!({"op":"session_register","workspace_id":"w","session_id":session}),
                1,
            );
        }
        let admit =
            |session| json!({"op":"admit","session_id":session,"paths":["a.rs"],"ttl_ms":60_000});
        let Outcome::Admitted { lease } = send(admit("holder"), 2) else {
            panic!("expected the holder's lease");
        };
        let refused = send(admit("peer"), 3);
        assert!(matches!(refused, Outcome::Conflict { .. }), "{refused:?}");
        let refusal = [DashboardEvent::new(
            1,
            "write_refused",
            Some("peer"),
            Some("w"),
            Some(3),
            vec!["a.rs".into()],
        )];
        let header = |send: &mut dyn FnMut(serde_json::Value, u64) -> Outcome| {
            let Outcome::Dashboard { mut dashboard } = send(json!({"op":"dashboard"}), 4) else {
                panic!("expected dashboard");
            };
            dashboard.clock_anchor = Some(ClockAnchor {
                generation: 1,
                wall_ms: 0,
                clock_ms: 0,
            });
            project(&dashboard, &refusal, |_| false, 5, None).held_recent()
        };
        assert_eq!(header(&mut send), 1);
        send(
            json!({"op":"complete","session_id":"holder","lease_id":lease.lease_id}),
            4,
        );
        assert_eq!(header(&mut send), 0);
    }
}
