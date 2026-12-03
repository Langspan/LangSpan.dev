//! A bounded terminal view of the browser dashboard's snapshot and event feed.

use super::{hide_snapshot_ignored, read_events, read_snapshot};
use crate::text::clean;
use langspan_core::DashboardEvent;
use std::path::Path;

const ROWS: u32 = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Opaque identity for preserving focus. Display only the label.
    pub(crate) key: String,
    pub(crate) label: String,
}

impl Row {
    fn new(key: String, label: String) -> Self {
        Self {
            key,
            label: clean(&label, 360),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Live {
    pub(crate) active_agents: u32,
    pub(crate) agents: Vec<Row>,
    pub(crate) workspaces: Vec<Row>,
    pub(crate) held_writes: Vec<Row>,
    pub(crate) blocked_writes: Vec<Row>,
    pub(crate) landing_queue: Vec<Row>,
    /// Most recent first.
    pub(crate) activity: Vec<Row>,
}

/// One reader per coordinator connection. Keep its cursor between refreshes.
#[derive(Default)]
pub(crate) struct Reader {
    generation: Option<u64>,
    after: u64,
    events: Vec<DashboardEvent>,
}

impl Reader {
    pub(crate) fn read(&mut self, state_dir: &Path) -> Result<Live, crate::Error> {
        let snapshot = read_snapshot(state_dir)?;
        if self.generation != Some(snapshot.generation) {
            *self = Self {
                generation: Some(snapshot.generation),
                ..Self::default()
            };
        }

        // Seek over a long backlog instead of transferring it to render a screen.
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
        // Pages also have a byte cap. Read up to the upper edge of the chosen
        // window even when a large record makes its page shorter than ROWS.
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
        // Keep the window for events people read; heartbeats would fill it.
        additions.retain(|e| e.kind != "session_liveness_observed");
        if start > self.after {
            self.events.clear();
        }
        self.events.extend(additions);
        self.events
            .drain(..self.events.len().saturating_sub(ROWS as usize));
        self.after = cursor;

        Ok(project(&snapshot, &self.events))
    }
}

/// A session as people read it: the host and the first 8 characters of its ID,
/// the same form the agents list uses.
fn who(session: &str) -> String {
    match session.split_once('.') {
        Some((host, id)) => format!("{host} {}", id.chars().take(8).collect::<String>()),
        None => session.chars().take(24).collect(),
    }
}

/// A refusal as people scan it: the file, who was refused, who holds it.
fn refusal(
    e: &DashboardEvent,
    session: Option<String>,
    reason: langspan_core::RefusalKind,
) -> String {
    let mut brief = e.paths.first().map_or("Write", String::as_str).to_owned();
    if let Some(session) = session {
        brief.push_str(&format!(" · {session} refused"));
    }
    if let Some(peer) = &e.peer_session_id {
        let role = if reason == langspan_core::RefusalKind::Conflict {
            "held by"
        } else {
            "peer"
        };
        brief.push_str(&format!(" · {role} {}", who(peer)));
    }
    brief.push_str(&format!(" · {}", reason.name().replace('_', " ")));
    brief
}

fn project(snapshot: &langspan_core::Dashboard, events: &[DashboardEvent]) -> Live {
    let agents = snapshot
        .agents
        .iter()
        .map(|a| {
            let status = match a.state {
                langspan_core::AgentState::Editing => "editing",
                langspan_core::AgentState::Active => "active",
                langspan_core::AgentState::Published => "published",
                langspan_core::AgentState::Idle => "idle",
                langspan_core::AgentState::Unheard => "unheard",
                langspan_core::AgentState::Ended => "ended",
                langspan_core::AgentState::Exited => "exited",
                langspan_core::AgentState::EarlierRun => "earlier run",
            };
            let mut row = format!("{} {} · {}", a.host, a.session, status);
            let branch = a
                .branch_ref
                .as_deref()
                .map(|b| b.trim_start_matches("refs/heads/").to_owned());
            for detail in [
                a.machine.as_ref(),
                branch.as_ref(),
                a.task.as_ref().or(a.intent.as_ref()),
                a.editing.first(),
            ]
            .into_iter()
            .flatten()
            {
                row.push_str(" · ");
                row.push_str(detail);
            }
            let key =
                a.id.clone()
                    .or_else(|| a.session_id.clone())
                    .unwrap_or_else(|| {
                        format!("{:?}", (&a.workspace_id, &a.machine, &a.host, &a.session))
                    });
            Row::new(key, row)
        })
        .collect();
    let workspaces = snapshot
        .workspaces
        .iter()
        .map(|w| {
            let mut row = w.root.clone();
            if let Some(branch) = &w.branch_ref {
                row.push_str(" · ");
                row.push_str(branch);
            }
            Row::new(w.workspace_id.clone(), row)
        })
        .collect();
    let held_writes = snapshot
        .editing
        .iter()
        .map(|e| {
            Row::new(
                format!("{:?}", (&e.workspace_id, &e.path, &e.session_id)),
                format!(
                    "{} · held by {} · {}s left",
                    e.path,
                    who(&e.session_id),
                    e.expires_in_ms / 1000
                ),
            )
        })
        .collect();
    let mut landing_queue = Vec::new();
    for target in &snapshot.push_turns {
        if let Some(id) = &target.holder {
            landing_queue.push(Row::new(
                format!("{:?}", (&target.workspace_id, &target.onto, id)),
                format!(
                    "{} · turn held by {}",
                    target.onto,
                    target
                        .holder_session
                        .as_deref()
                        .map_or("terminal".into(), who)
                ),
            ));
        }
        for waiter in &target.waiting {
            landing_queue.push(Row::new(
                format!("{:?}", (&target.workspace_id, &target.onto, &waiter.ticket)),
                format!(
                    "{} · waiting #{} · {}",
                    target.onto,
                    waiter.position,
                    waiter.session_id.as_deref().map_or("terminal".into(), who)
                ),
            ));
        }
    }
    let mut activity = Vec::new();
    let mut blocked_writes = Vec::new();
    for e in events.iter().rev() {
        // Heartbeats say a session is alive; the agents list already shows that.
        if e.kind == "session_liveness_observed" {
            continue;
        }
        let mut label = e.kind.replace('_', " ");
        if let Some(kind) = e.refusal {
            label.push_str(" · ");
            label.push_str(&kind.name().replace('_', " "));
        }
        let session = e.session_id.as_deref().map(who);
        for detail in [session.as_ref(), e.tool.as_ref(), e.paths.first()]
            .into_iter()
            .flatten()
        {
            label.push_str(" · ");
            label.push_str(detail);
        }
        if let Some(peer) = &e.peer_session_id {
            label.push_str(if e.refusal == Some(langspan_core::RefusalKind::Conflict) {
                " · held by "
            } else {
                " · peer "
            });
            label.push_str(&who(peer));
        }
        label.push_str(&format!(" · #{}", e.seq));
        let row = Row::new(e.seq.to_string(), label);
        if let Some(reason) = e.refusal {
            blocked_writes.push(Row::new(row.key.clone(), refusal(e, session, reason)));
        }
        activity.push(row);
    }
    Live {
        active_agents: snapshot.active_agents,
        agents,
        workspaces,
        held_writes,
        blocked_writes,
        landing_queue,
        activity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::{Command, EditRow, Outcome, State, decide};

    #[test]
    fn queue_focus_follows_a_ticket_and_display_text_is_one_line() {
        let Outcome::Dashboard { mut dashboard } =
            decide(&State::default(), &Command::Dashboard, "read", 0).outcome
        else {
            panic!("expected dashboard");
        };
        dashboard.editing.push(EditRow {
            workspace_id: "one".into(),
            path: "line\nbreak".into(),
            session_id: "codex.owner".into(),
            expires_in_ms: 50,
            base_unknown: false,
        });
        dashboard.push_turns = serde_json::from_value(serde_json::json!([{
            "workspace_id": "one", "onto": "main", "waiting": [{
                "ticket": "ticket", "session_id": "codex.owner", "position": 1,
                "waited_ms": 10, "wait_left_ms": 30
            }], "more_waiting": 0
        }]))
        .unwrap();
        let mut refusal = DashboardEvent::new(
            7,
            "write_refused",
            Some("codex.writer"),
            Some("one"),
            None,
            vec!["f".into()],
        );
        refusal.refusal = Some(langspan_core::RefusalKind::Conflict);
        refusal.peer_session_id = Some("codex.owner".into());
        let waiting = project(&dashboard, &[refusal]);
        assert_eq!(waiting.blocked_writes[0].key, waiting.activity[0].key);
        assert!(
            waiting.blocked_writes[0]
                .label
                .starts_with("f · codex writer refused · held by codex owner")
        );
        let held = &waiting.held_writes[0].label;
        assert!(held.contains("line break") && held.contains("held by codex owner"));
        let target = &mut dashboard.push_turns[0];
        target.waiting.clear();
        target.holder = Some("ticket".into());
        target.holder_session = Some("codex.owner".into());
        let holding = project(&dashboard, &[]);
        assert_eq!(waiting.landing_queue[0].key, holding.landing_queue[0].key);
        assert_ne!(
            waiting.landing_queue[0].label,
            holding.landing_queue[0].label
        );
    }
}
