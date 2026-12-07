//! A bounded terminal view of the browser dashboard's snapshot and event feed.

use super::steps::{self, Lane, Step};
use super::{hide_snapshot_ignored, read_events, read_snapshot};
use crate::text::clean;
use langspan_core::DashboardEvent;
use std::collections::HashMap;
use std::path::Path;

/// Events kept: enough for the Lanes section's recent work and the
/// activity list, read once and then only the new ones each refresh.
const ROWS: u32 = 400;
/// Activity rows listed, newest first.
const LISTED: usize = 120;
/// The window the web view counts working agents and held writes in.
const RECENT_MS: u64 = 10 * 60 * 1000;
/// Lines the inspector shows from an agent's message or note.
const QUOTE: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    /// Opaque identity for preserving focus. Display only the label.
    pub(crate) key: String,
    pub(crate) label: String,
    /// When it happened or began, in wall-clock milliseconds, when known.
    pub(crate) at_ms: Option<u64>,
    /// What `y` copies: a path, a session, or the command that fixes it.
    pub(crate) copy: Option<String>,
    /// More the coordinator knows about it, one fact a line, for the inspector.
    pub(crate) facts: Vec<String>,
}

impl Row {
    pub(crate) fn new(key: String, label: String) -> Self {
        Self {
            key,
            label: clean(&label, 360),
            ..Self::default()
        }
    }

    fn at(mut self, at_ms: Option<u64>) -> Self {
        self.at_ms = at_ms;
        self
    }

    fn copy(mut self, text: &str) -> Self {
        self.copy = Some(text.to_owned());
        self
    }

    fn facts(mut self, facts: Vec<String>) -> Self {
        self.facts = facts;
        self
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Live {
    pub(crate) active_agents: u32,
    pub(crate) agents: Vec<Row>,
    /// The swarms shown: the one asked for, or every running one.
    pub(crate) swarms: Vec<SwarmLive>,
    /// Running swarms the snapshot left out.
    pub(crate) more_swarms: u32,
    pub(crate) workspaces: Vec<Row>,
    pub(crate) held_writes: Vec<Row>,
    pub(crate) blocked_writes: Vec<Row>,
    pub(crate) landing_queue: Vec<Row>,
    /// Most recent first.
    pub(crate) activity: Vec<Row>,
    /// What keeps work from being coordinated, each with the command that fixes it.
    pub(crate) attention: Vec<Row>,
    /// Each session's recent work in words, the web Live view's lanes.
    pub(crate) lanes: Vec<Lane>,
    /// Wall-clock milliseconds when this was read.
    pub(crate) now_ms: u64,
    /// Sessions with a recorded step in the last 10 minutes.
    pub(crate) working: usize,
    /// Writes held in the last 10 minutes.
    pub(crate) held_recent: usize,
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
    /// `edits` says whether a host tool changes files, for the lanes.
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

        let mut live = project(
            &snapshot,
            &self.events,
            state_dir,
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

/// A session as people read it: the host and the first 8 characters of its ID,
/// the same form the agents list uses.
fn who(session: &str) -> String {
    match session.split_once('.') {
        Some((host, id)) => format!("{host} {}", id.chars().take(8).collect::<String>()),
        None => session.chars().take(24).collect(),
    }
}

/// What an event records, in words, as the web view's cards say it where
/// they can; any other type in its own words.
fn verb(e: &DashboardEvent, edits: fn(&str) -> bool) -> String {
    use langspan_core::{SourceOrigin, ToolResult};
    let said = match (e.kind.as_str(), e.origin, e.result) {
        ("source_observed", Some(SourceOrigin::Read), _) => "Read",
        ("source_observed", Some(SourceOrigin::Write), _) => "Wrote",
        ("source_observed", Some(SourceOrigin::Refused), _) => "Told of a change to",
        ("operation_observed", _, Some(ToolResult::Failed)) => "Failed",
        ("operation_observed", _, Some(ToolResult::Interrupted)) => "Interrupted",
        ("operation_observed", ..) if e.tool.as_deref().is_some_and(edits) => "Edited",
        ("operation_observed", ..) => "Ran",
        ("write_refused", ..) => "Write held",
        ("lease_granted", ..) => "Hold granted",
        ("lease_completed", ..) => "Hold released",
        ("lease_expired", ..) => "Hold expired",
        ("briefing_delivered", ..) => "Briefed",
        ("context_added", ..) => "Context added",
        ("session_started", ..) => "Session started",
        ("session_ended", ..) => "Session ended",
        ("disk_observed", ..) => "Changed on disk",
        ("interface_changed", ..) => "Interface changed",
        ("message_sent", ..) => "Message sent",
        ("message_acknowledged", ..) => "Message received",
        ("clock_anchored", ..) => "Clock anchored",
        (other, ..) => {
            let words = other.replace('_', " ");
            let mut chars = words.chars();
            return chars
                .next()
                .map_or(words.clone(), |c| c.to_uppercase().chain(chars).collect());
        }
    };
    said.to_owned()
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

/// Everything the coordinator says about one file, one fact a line: who
/// holds it, who touched it, its interface notices, refused edits and the
/// messages and notes about it, as the web view's "More about this file".
fn about(snapshot: &langspan_core::Dashboard, path: &str) -> Vec<String> {
    let mut facts = Vec::new();
    for e in snapshot.editing.iter().filter(|e| e.path == path) {
        let base = if e.base_unknown {
            " · started without a recorded version"
        } else {
            ""
        };
        facts.push(format!(
            "Held by {} for {}s more{base}",
            who(&e.session_id),
            e.expires_in_ms / 1000
        ));
    }
    for o in snapshot.overlaps.iter().filter(|o| o.path == path) {
        let now = if o.editing {
            ", one editing it now"
        } else {
            ""
        };
        facts.push(format!("Touched by {}{now}", o.agents.join(", ")));
    }
    for n in snapshot.interface_changes.iter().filter(|n| n.path == path) {
        let by = n.by_session.as_deref().map(who).unwrap_or("someone".into());
        let changes: Vec<String> = n
            .changes
            .iter()
            .map(|c| format!("{} {} {}", c.kind, c.name, c.change))
            .collect();
        facts.push(format!("Interface changed by {by}: {}", changes.join("; ")));
        if !n.dependents.is_empty() {
            facts.push(format!("Files that use it: {}", n.dependents.join(", ")));
        }
    }
    if let Some(denials) = &snapshot.denials {
        for d in denials
            .conflicts
            .iter()
            .filter(|d| d.paths.iter().any(|p| p == path))
        {
            let holders: Vec<String> = d.holders.iter().map(|h| who(h)).collect();
            facts.push(format!(
                "Edit refused for {} · held by {}",
                who(&d.session_id),
                holders.join(", ")
            ));
        }
        for d in (denials.stale_refusals.iter()).filter(|d| d.paths.iter().any(|p| p == path)) {
            facts.push(format!(
                "Edit refused for {} · changed since it read the file",
                who(&d.session_id)
            ));
        }
    }
    // Agents' words are data: labelled, cut and kept to one line.
    for m in snapshot
        .messages
        .iter()
        .filter(|m| m.paths.iter().any(|p| p == path))
    {
        let from = m.from.as_deref().map(who).unwrap_or("the owner".into());
        facts.push(format!("Message from {from}: “{}”", clean(&m.text, QUOTE)));
    }
    for n in snapshot
        .notes
        .iter()
        .filter(|n| n.paths.iter().any(|p| p == path))
    {
        let by = n.author.as_deref().map(who).unwrap_or("the owner".into());
        facts.push(format!("Note by {by}: “{}”", clean(&n.text, QUOTE)));
    }
    facts.iter().map(|f| clean(f, 360)).collect()
}

/// What keeps work here from being coordinated, each with its fix to copy:
/// an agent host without hooks, a checkout whose hooks were turned away, and
/// a workspace whose scan failed.
fn attention(snapshot: &langspan_core::Dashboard, state_dir: &Path) -> Vec<Row> {
    let mut rows = Vec::new();
    for host in &snapshot.uninstalled_hosts {
        let command = crate::install::user_install::detect::preview_command(host, state_dir);
        rows.push(
            Row::new(
                format!("host {host}"),
                format!(
                    "{} has no LangSpan hooks · its sessions aren't coordinated · preview the install: {command}",
                    steps::agent(host)
                ),
            )
            .copy(&format!("{command} --apply"))
            .facts(vec![
                format!("Preview: {command}"),
                "Then run it again with --apply.".into(),
            ]),
        );
    }
    for r in &snapshot.refused_roots {
        let command = format!(
            "langspan workspace move {} {}",
            crate::install::quote(&r.workspace_id),
            crate::install::quote(&r.root)
        );
        rows.push(
            Row::new(
                format!("refused {}", r.root),
                format!(
                    "Hooks turned away at {} · its workspace ID is registered at {} · {} turned away · move it: {command}",
                    r.root, r.registered_root, r.refusals
                ),
            )
            .copy(&command)
            .facts(vec![
                "No session there is counted, briefed or admitted.".into(),
                "If this checkout isn't a replacement, reinstall its hooks with an ID of its own."
                    .into(),
            ]),
        );
    }
    for w in &snapshot.workspaces {
        if let Some(failure) = &w.scan_failure {
            rows.push(
                Row::new(
                    format!("scan {}", w.workspace_id),
                    format!("Scan failed in {} · {}", w.root, failure.detail),
                )
                .copy(&w.root),
            );
        }
    }
    rows
}

fn agent_rows(snapshot: &langspan_core::Dashboard, now_ms: u64) -> Vec<Row> {
    snapshot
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
            let mut facts: Vec<String> = a.editing.iter().map(|p| format!("Editing {p}")).collect();
            facts.extend(a.recent.iter().map(|f| match f.age_ms {
                Some(age) => format!("Touched {} {} ago", f.path, ago(age)),
                None => format!("Touched {}", f.path),
            }));
            if a.more_files > 0 {
                facts.push(format!("{} more files", a.more_files));
            }
            if let Some(by) = &a.adopted_by {
                facts.push(format!("Its uncommitted work went to {}", who(by)));
            }
            if !a.adopted.is_empty() {
                let from: Vec<String> = a.adopted.iter().map(|s| who(s)).collect();
                facts.push(format!("Took over the work of {}", from.join(", ")));
            }
            let age = a.active_age_ms.or(a.heard_age_ms);
            Row::new(key, row)
                .at(age.map(|age| now_ms.saturating_sub(age)))
                .copy(a.session_id.as_deref().unwrap_or(&a.session))
                .facts(facts.iter().map(|f| clean(f, 360)).collect())
        })
        .collect()
}

/// A duration as a short age: `12s`, `4m`, `3h`, `2d`.
pub(crate) fn ago(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// Each local session's branch or workspace, and its host, for its lane.
fn lane_names(snapshot: &langspan_core::Dashboard) -> HashMap<String, (String, String)> {
    let roots: HashMap<&str, &str> = (snapshot.workspaces.iter())
        .map(|w| (w.workspace_id.as_str(), w.root.as_str()))
        .collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    snapshot
        .agents
        .iter()
        .filter(|a| a.local)
        .filter_map(|a| {
            let branch = a
                .branch_ref
                .as_deref()
                .map(|b| b.trim_start_matches("refs/heads/").to_owned());
            let workspace = roots.get(a.workspace_id.as_str()).map(|root| {
                Path::new(root)
                    .file_name()
                    .map_or((*root).to_owned(), |n| n.to_string_lossy().into_owned())
            });
            let name = branch
                .or(workspace)
                .unwrap_or_else(|| a.workspace_id.clone());
            let session = a.session_id.clone()?;
            *seen.entry(name.clone()).or_default() += 1;
            Some((session, name, a.host.clone()))
        })
        .collect::<Vec<_>>()
        .into_iter()
        // Sessions on one branch are told apart by the session as the
        // other sections name it, where the web view numbers them.
        .map(|(session, name, host)| {
            let name = if seen.get(&name).is_some_and(|n| *n > 1) {
                format!(
                    "{name} · {}",
                    who(&session).rsplit(' ').next().unwrap_or("")
                )
            } else {
                name
            };
            (session, (name, host))
        })
        .collect()
}

fn queue_rows(snapshot: &langspan_core::Dashboard, now_ms: u64) -> Vec<Row> {
    let mut landing_queue = Vec::new();
    for target in &snapshot.push_turns {
        if let Some(id) = &target.holder {
            let holder = target
                .holder_session
                .as_deref()
                .map_or("terminal".into(), who);
            landing_queue.push(
                Row::new(
                    format!("{:?}", (&target.workspace_id, &target.onto, id)),
                    format!("{} · turn held by {holder}", target.onto),
                )
                .at(target.held_ms.map(|ms| now_ms.saturating_sub(ms)))
                .copy(&target.onto),
            );
        }
        for waiter in &target.waiting {
            landing_queue.push(
                Row::new(
                    format!("{:?}", (&target.workspace_id, &target.onto, &waiter.ticket)),
                    format!(
                        "{} · waiting #{} · {}",
                        target.onto,
                        waiter.position,
                        waiter.session_id.as_deref().map_or("terminal".into(), who)
                    ),
                )
                .at(Some(now_ms.saturating_sub(waiter.waited_ms)))
                .copy(&waiter.ticket)
                .facts(vec![format!(
                    "Waited {} · about {} left",
                    ago(waiter.waited_ms),
                    ago(waiter.wait_left_ms)
                )]),
            );
        }
    }
    landing_queue
}

fn project(
    snapshot: &langspan_core::Dashboard,
    events: &[DashboardEvent],
    state_dir: &Path,
    edits: fn(&str) -> bool,
    now_ms: u64,
    swarm_id: Option<&str>,
) -> Live {
    let wall = clock(snapshot, events);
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
                .copy(&w.root)
                .facts(vec![format!("{} sessions this run", w.sessions)])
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
            .copy(&e.path)
            .facts(about(snapshot, &e.path))
        })
        .collect();
    let mut activity = Vec::new();
    let mut blocked_writes = Vec::new();
    for e in events.iter().rev() {
        // Heartbeats say a session is alive; the agents list already shows that.
        if e.kind == "session_liveness_observed" {
            continue;
        }
        let mut label = verb(e, edits);
        if let Some(path) = e.paths.first() {
            label.push(' ');
            label.push_str(path);
            if e.paths.len() > 1 {
                label.push_str(&format!(" +{}", e.paths.len() - 1));
            }
        }
        if let Some(kind) = e.refusal {
            label.push_str(" · ");
            label.push_str(&kind.name().replace('_', " "));
        }
        let session = e.session_id.as_deref().map(who);
        for detail in [session.as_ref(), e.tool.as_ref()].into_iter().flatten() {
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
        let facts = e
            .paths
            .first()
            .map(|p| about(snapshot, p))
            .unwrap_or_default();
        let mut row = Row::new(e.seq.to_string(), label).at(wall(e)).facts(facts);
        if let Some(path) = e.paths.first() {
            row = row.copy(path);
        }
        if let Some(reason) = e.refusal {
            blocked_writes.push(Row {
                label: clean(&refusal(e, session, reason), 360),
                ..row.clone()
            });
        }
        if activity.len() < LISTED {
            activity.push(row);
        }
    }
    let lanes = steps::lanes(events, edits, &wall, &lane_names(snapshot));
    let recent = |ms: u64| ms + RECENT_MS > now_ms;
    let working = (lanes.iter())
        .filter(|l| l.cards.iter().any(|c| recent(c.last_ms)))
        .count();
    let held_recent = (lanes.iter().flat_map(|l| &l.cards))
        .filter(|c| c.step == Step::Held && recent(c.first_ms))
        .count();
    Live {
        swarms: swarms(snapshot, swarm_id),
        more_swarms: snapshot.more_swarms,
        active_agents: snapshot.active_agents,
        agents: agent_rows(snapshot, now_ms),
        workspaces,
        held_writes,
        blocked_writes,
        landing_queue: queue_rows(snapshot, now_ms),
        activity,
        attention: attention(snapshot, state_dir),
        lanes,
        now_ms,
        working,
        held_recent,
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
                inferred: m
                    .waiting
                    .is_some_and(|w| w.wait_source == langspan_core::WaitSource::Inferred),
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
        // A stable sort: the lead first, the rest as reserved.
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
    // The ledger holds at most 64 tasks, 16 to a page.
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
        let waiting = project(
            &dashboard,
            &[refusal],
            Path::new("/state"),
            |_| false,
            0,
            None,
        );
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
        let holding = project(&dashboard, &[], Path::new("/state"), |_| false, 0, None);
        assert_eq!(waiting.landing_queue[0].key, holding.landing_queue[0].key);
        assert_ne!(
            waiting.landing_queue[0].label,
            holding.landing_queue[0].label
        );
    }
}
