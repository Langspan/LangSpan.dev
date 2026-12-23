//! `langspan swarm view`: a swarm as plain text, printed once or, with
//! `--follow`, each time it changes. The swarm's own tmux window runs it with
//! `--follow`, and there it also opens the agents a lead asked for, records
//! closed panes and names the waiting agent in the window's title.

use langspan_core::{
    AgentRow, AgentState, Command, Dashboard, Outcome, Swarm, SwarmExitReason, SwarmMember,
    SwarmMemberState, SwarmView, TaskState, WaitKind,
};
use std::{
    io::{IsTerminal, Write},
    path::Path,
    time::{Duration, Instant},
};

const REFRESH: Duration = Duration::from_secs(2);
const INFERRED: &str = "may be asking you (inferred)";
const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

/// How many of the swarm's tasks are in each state.
#[derive(Default)]
struct Tasks {
    total: usize,
    done: usize,
    verified: usize,
    claimed: usize,
    blocked: usize,
}

pub(super) fn run(state: &Path, id: Option<&str>, follow: bool) -> Result<u8, crate::Error> {
    if follow {
        return watch(state, id);
    }
    let (_, text) = read(state, id)?;
    std::io::stdout().write_all(text.as_bytes())?;
    Ok(0)
}

fn watch(state: &Path, id: Option<&str>) -> Result<u8, crate::Error> {
    let mut out = std::io::stdout();
    let own_pane = id.filter(|id| std::env::var("LANGSPAN_SWARM").as_deref() == Ok(id));
    let clear = if out.is_terminal() { CLEAR } else { "" };
    let (mut last, mut shown, mut title) = (String::new(), String::new(), String::new());
    #[cfg(unix)]
    let mut watchers = std::collections::BTreeMap::new();
    loop {
        let next = Instant::now() + REFRESH;
        let text = match read(state, id) {
            Ok((dashboard, text)) => {
                last.clone_from(&text);
                if let Some(id) = own_pane {
                    #[cfg(unix)]
                    let refreshed = refresh(state, id, &dashboard, &mut watchers);
                    #[cfg(not(unix))]
                    let refreshed: Result<(), crate::Error> = Ok(());
                    let now = window_title(&dashboard, id);
                    if now != title {
                        let name = window_name(&dashboard, id);
                        let _ = crate::swarm::control(state, id).and_then(|c| c.flag(&name, &now));
                        title = now;
                    }
                    match refreshed {
                        Ok(()) => text,
                        Err(error) => {
                            format!(
                                "{text}Could not refresh the swarm panes: {}\n",
                                one_line(&error)
                            )
                        }
                    }
                } else {
                    text
                }
            }
            Err(error) if last.is_empty() && own_pane.is_none() => return Err(error),
            Err(error) => format!("{last}Not up to date: {}\n", one_line(&error)),
        };
        if text != shown {
            if write!(out, "{clear}{text}")
                .and_then(|()| out.flush())
                .is_err()
            {
                return Ok(0);
            }
            shown = text;
        }
        crate::process::bounded::wait_for_deadline(next);
    }
}

fn one_line(error: &crate::Error) -> String {
    crate::text::clean(&error.to_string(), 240)
}

/// The panes of the swarm this process is the control pane of.
#[cfg(unix)]
fn refresh(
    state: &Path,
    id: &str,
    dashboard: &Dashboard,
    watchers: &mut std::collections::BTreeMap<String, crate::swarm::inferred::Watcher>,
) -> Result<(), crate::Error> {
    let workspace = match dashboard.swarms.iter().find(|v| v.swarm.swarm_id == id) {
        Some(view) => view.swarm.workspace_id.clone(),
        None if dashboard.more_swarms > 0 => super::swarm_workspace(state)?.workspace_id,
        None => return Ok(()),
    };
    crate::swarm::refresh_panes(state, &workspace, id, watchers)
}

fn read(state: &Path, id: Option<&str>) -> Result<(Dashboard, String), crate::Error> {
    let dashboard = dashboard(state)?;
    let text = render(&dashboard, id, |swarm| tasks(state, swarm));
    Ok((dashboard, text))
}

pub(super) fn dashboard(state: &Path) -> Result<Dashboard, crate::Error> {
    match ask(state, Command::Dashboard)? {
        Outcome::Dashboard { dashboard } => Ok(dashboard),
        _ => Err("The coordinator gave no swarms; restart it after upgrading LangSpan.".into()),
    }
}

fn ask(state: &Path, command: Command) -> Result<Outcome, crate::Error> {
    let request = crate::protocol::Request::new("read", command);
    match crate::ipc::client::call(state, &request)?.outcome {
        Outcome::Error { code, message } => Err(format!("{code}: {message}").into()),
        outcome => Ok(outcome),
    }
}

/// The ledger's progress, read the way `langspan task list --session` reads
/// it: as a joined member, the lead first.
fn tasks(state: &Path, swarm: &Swarm) -> Option<Tasks> {
    let reader = lanes(swarm)
        .into_iter()
        .find(|m| m.state == SwarmMemberState::Joined)?;
    let mut counts = Tasks::default();
    let mut after = None;
    for _ in 0..8 {
        let command = Command::TaskList {
            session_id: reader.reservation.session_id.clone(),
            after: after.take(),
        };
        let Ok(Outcome::TaskLedger { tasks, next }) = ask(state, command) else {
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
            break;
        }
    }
    Some(counts)
}

/// The members, lead first.
fn lanes(swarm: &Swarm) -> Vec<&SwarmMember> {
    let mut lanes: Vec<_> = swarm.members.iter().collect();
    lanes.sort_by_key(|m| !m.reservation.lead);
    lanes
}

fn render(
    dashboard: &Dashboard,
    id: Option<&str>,
    tasks: impl Fn(&Swarm) -> Option<Tasks>,
) -> String {
    let mut lines = Vec::new();
    for view in &dashboard.swarms {
        let swarm = &view.swarm;
        if id.is_none_or(|id| id == swarm.swarm_id) {
            lines.push(format!("Swarm {}", swarm.swarm_id));
            lines.extend(swarm_lines(dashboard, view));
            if swarm.ended.is_none() {
                lines.push(progress(tasks(swarm)));
            }
        }
    }
    if lines.is_empty() {
        lines.push("No swarm is running here. Start one: langspan swarm start --lead HOST".into());
    }
    if dashboard.more_swarms > 0 {
        lines.push(format!(
            "{} more swarms are running; name one with langspan swarm view ID",
            dashboard.more_swarms
        ));
    }
    lines.extend(refusals(dashboard));
    lines.push(String::new());
    lines.join("\n")
}

/// The newest refusals: who was refused which file, and because of whom.
pub(super) fn refusals(dashboard: &Dashboard) -> Vec<String> {
    let Some(denials) = &dashboard.denials else {
        return Vec::new();
    };
    let plain = denials.conflicts.iter().filter(|c| c.semantic.is_none());
    (denials.semantic_conflicts.iter())
        .chain(plain)
        .take(3)
        .map(|row| {
            let holders = row.holders.join(", ");
            let held = match &row.semantic {
                Some(s) => format!(
                    "refused {}: {holders} was changing {} in {}",
                    s.requested_scope, s.symbol, s.holder_scope
                ),
                None => format!("refused {}: {holders} was editing it", row.paths.join(", ")),
            };
            let age = row.age_ms.map_or_else(String::new, |age| {
                format!(" ({} ago)", crate::text::age(age))
            });
            crate::text::clean(&format!("{} {held}{age}", row.session_id), 400)
        })
        .collect()
}

fn swarm_lines(dashboard: &Dashboard, view: &SwarmView) -> Vec<String> {
    let swarm = &view.swarm;
    let agent = |session: &str| {
        (dashboard.agents.iter()).find(|a| a.session_id.as_deref() == Some(session))
    };
    let mut lines = Vec::new();
    if let Some(end) = &swarm.ended {
        lines.push(format!("Run ended: {}", reason(end.reason)));
        if let Some(summary) = &end.summary {
            lines.push(format!(
                "Lead summary: {}",
                crate::text::clean(summary, 400)
            ));
        }
    }
    lines.push(flag(view).map_or_else(
        || "✓ No agent is waiting on you".into(),
        |said| format!("⚑ {said}"),
    ));
    let lanes = lanes(swarm);
    let width = (lanes.iter())
        .map(|m| m.reservation.name.chars().count())
        .max()
        .unwrap_or(0);
    for member in lanes {
        let row = agent(&member.reservation.session_id);
        let name = crate::text::clean(&member.reservation.name, 120);
        let role = if member.reservation.lead {
            "lead "
        } else {
            "agent"
        };
        let mut line = format!("  {name:<width$}  {role}  {}", status(swarm, member, row));
        if member.reservation.lead && view.notice_count > 0 {
            let noun = if view.notice_count == 1 {
                "notice"
            } else {
                "notices"
            };
            line.push_str(&format!(" · {} {noun} waiting", view.notice_count));
        }
        let work = row.into_iter().flat_map(|a| {
            let task = a.task.as_deref().or(a.intent.as_deref());
            task.into_iter()
                .chain(a.editing.first().map(String::as_str))
        });
        for said in work {
            line.push_str(&format!(" · {}", crate::text::clean(said, 120)));
        }
        lines.push(line);
    }
    let outside = outside(dashboard, swarm);
    if !outside.is_empty() {
        lines.push("Outside the swarm".into());
        lines.extend(outside);
    }
    lines
}

/// Sessions working in the workspace that are not members.
fn outside(dashboard: &Dashboard, swarm: &Swarm) -> Vec<String> {
    (dashboard.agents.iter())
        .filter(|a| {
            a.workspace_id == swarm.workspace_id
                && !matches!(
                    a.state,
                    AgentState::Ended | AgentState::Exited | AgentState::EarlierRun
                )
                && a.session_id.as_ref().is_some_and(|session| {
                    !swarm
                        .members
                        .iter()
                        .any(|m| &m.reservation.session_id == session)
                })
        })
        .map(|a| {
            let task = a.task.as_ref().or(a.intent.as_ref());
            let task = task.map_or_else(String::new, |task| format!(" · {task}"));
            let label = format!("{} {}{task}", a.host, a.session);
            format!("  {}", crate::text::clean(&label, 240))
        })
        .collect()
}

fn reason(reason: SwarmExitReason) -> &'static str {
    match reason {
        SwarmExitReason::AllLeft => "all_left",
        SwarmExitReason::LeadEnded => "lead_ended",
        SwarmExitReason::OwnerEnded => "owner_ended",
        SwarmExitReason::ServerGone => "server_gone",
        SwarmExitReason::PaneClosed => "pane_closed",
        SwarmExitReason::SessionEnded => "session_ended",
    }
}

/// Why a member waits, in words.
fn why(kind: WaitKind) -> &'static str {
    match kind {
        WaitKind::Permission => "permission prompt",
        WaitKind::Question => "question",
        WaitKind::NotJoined => "not joined",
        WaitKind::Idle => "idle at its input",
    }
}

fn inferred(member: &SwarmMember) -> bool {
    member.waiting.is_some_and(crate::protocol::inferred_wait)
}

/// A member's state: its mark and words.
fn status(swarm: &Swarm, member: &SwarmMember, agent: Option<&AgentRow>) -> String {
    if swarm.ended.is_some() && member.state == SwarmMemberState::Joined {
        return "◇ open for review".into();
    }
    match (member.waiting.map(|w| w.kind), member.state) {
        (Some(WaitKind::Question), SwarmMemberState::Exited) if member.reservation.lead => {
            "⚑ The lead has left".into()
        }
        (Some(WaitKind::NotJoined), _) => "⚑ hasn't joined".into(),
        (Some(WaitKind::Permission), _) if inferred(member) => format!("⚑ {INFERRED}"),
        (Some(WaitKind::Idle), _) => "◇ idle at its input".into(),
        (Some(kind), _) => format!("⚑ waiting: {}", why(kind)),
        (None, SwarmMemberState::Joined)
            if member.reservation.host == langspan_core::ANTIGRAVITY_HOST =>
        {
            agent.and_then(|a| a.active_age_ms).map_or_else(
                || "● last activity unknown".into(),
                |age| format!("● last activity {}", crate::text::age(age)),
            )
        }
        (None, SwarmMemberState::Joined) => "● working".into(),
        (None, SwarmMemberState::Started) => "◌ starting".into(),
        (None, SwarmMemberState::Requested) => "◌ requested".into(),
        (None, SwarmMemberState::Unstarted) => "✗ did not start".into(),
        (None, SwarmMemberState::Reserved) => "◌ reserved".into(),
        (None, SwarmMemberState::Exited) => "✗ exited".into(),
    }
}

fn progress(tasks: Option<Tasks>) -> String {
    let Some(t) = tasks else {
        return "Tasks · not read yet; a joined member's list shows them".into();
    };
    if t.total == 0 {
        return "Tasks · none yet; the lead adds them with langspan task add".into();
    }
    let mut said = format!("Tasks · {} of {} done", t.done, t.total);
    for (n, word) in [
        (t.verified, "verified"),
        (t.claimed, "claimed"),
        (t.blocked, "blocked"),
    ] {
        if n > 0 {
            said.push_str(&format!(" · {n} {word}"));
        }
    }
    said
}

/// The member waiting on the owner first, by the coordinator's ranking.
pub(super) fn waiting(view: &SwarmView) -> Option<&SwarmMember> {
    let session = &view.waiting.as_ref()?.session_id;
    (view.swarm.members.iter()).find(|m| &m.reservation.session_id == session)
}

/// Who waits on the owner and why.
pub(super) fn flag(view: &SwarmView) -> Option<String> {
    let member = waiting(view)?;
    if member.reservation.lead && member.state == SwarmMemberState::Exited {
        return Some("The lead has left".into());
    }
    let name = crate::text::clean(&member.reservation.name, 24);
    Some(match member.waiting?.kind {
        WaitKind::Permission if inferred(member) => format!("{name} {INFERRED}"),
        WaitKind::NotJoined if member.reservation.session_id.starts_with("antigravity.") => {
            format!(
                "{name} hasn't joined. Its project hooks may not be loaded. Check /hooks for the {} group.",
                crate::install::ANTIGRAVITY_PROJECT_GROUP
            )
        }
        WaitKind::NotJoined => format!(
            "{name} hasn't joined; it may be asking you to trust this folder or to sign in."
        ),
        kind => format!("{name} is waiting on you: {}", why(kind)),
    })
}

/// The window title: who waits and why, then how many work.
fn window_title(dashboard: &Dashboard, id: &str) -> String {
    let Some(view) = dashboard.swarms.iter().find(|v| v.swarm.swarm_id == id) else {
        return "LangSpan".into();
    };
    let working = (view.swarm.members.iter())
        .filter(|m| {
            view.swarm.ended.is_none() && m.waiting.is_none() && m.state == SwarmMemberState::Joined
        })
        .count();
    let waiting = waiting(view).and_then(|m| {
        let why = if inferred(m) {
            INFERRED
        } else {
            why(m.waiting?.kind)
        };
        Some(format!(" · ⚑ {} waiting: {why}", m.reservation.name))
    });
    let title = format!(
        "LangSpan{} · {working} working",
        waiting.unwrap_or_default()
    );
    title.chars().filter(|c| !c.is_control()).collect()
}

/// The window's short name in a tmux window list.
fn window_name(dashboard: &Dashboard, id: &str) -> String {
    let name = (dashboard.swarms.iter())
        .find(|v| v.swarm.swarm_id == id)
        .and_then(waiting)
        .map_or_else(
            || "LangSpan".into(),
            |m| format!("LangSpan ⚑ {}", m.reservation.name),
        );
    name.chars().filter(|c| !c.is_control()).take(40).collect()
}

#[cfg(test)]
mod tests;
