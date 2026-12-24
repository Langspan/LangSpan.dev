//! `langspan swarm view`: a swarm as plain text, printed once or, with
//! `--follow`, each time it changes. The swarm's own tmux window runs it with
//! `--follow`, and there it also opens the agents a lead asked for, records
//! closed panes and names the waiting agent in the window's title.

use langspan_core::{
    AgentRow, AgentState, CollisionKind, CollisionState, Command, Dashboard, DenialRow, Outcome,
    Swarm, SwarmExitReason, SwarmMember, SwarmMemberState, SwarmView, TaskState, WaitKind,
    WaitSource,
};
use std::{
    io::{IsTerminal, Write},
    path::Path,
    time::{Duration, Instant},
};

const REFRESH: Duration = Duration::from_secs(2);
const INFERRED: &str = "may be asking you (inferred)";
const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

#[derive(Default)]
struct Tasks {
    total: usize,
    done: usize,
    verified: usize,
    claimed: usize,
    blocked: usize,
}

pub(super) fn wait(state: &Path, id: Option<&str>, seen: &str) -> Result<u8, crate::Error> {
    wait::run(state, id, seen)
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
    let own_pane = id.filter(|id| controls(id, |name| std::env::var(name).ok()));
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

fn controls(id: &str, var: impl Fn(&str) -> Option<String>) -> bool {
    var("LANGSPAN_SWARM").as_deref() == Some(id) && var("LANGSPAN_SWARM_MEMBER").is_none()
}

fn one_line(error: &crate::Error) -> String {
    crate::text::clean(&error.to_string(), 240)
}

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
        Outcome::Dashboard { mut dashboard } => {
            let now = crate::time::clock::now_ms();
            without_open_calls(&mut dashboard, now, |swarm, session| {
                crate::fs::swarm_call::open(state, swarm, session).is_ok_and(|step| step.is_some())
            });
            Ok(dashboard)
        }
        _ => Err("The coordinator gave no swarms; restart it after upgrading LangSpan.".into()),
    }
}

/// A tool call that Antigravity has open runs, or stands at a prompt that is
/// told by itself: it is not idle. After ten silent minutes it may also hang.
fn without_open_calls(dashboard: &mut Dashboard, now: u64, open: impl Fn(&str, &str) -> bool) {
    let idle = |m: &SwarmMember| m.waiting.is_some_and(|w| w.kind == WaitKind::Idle);
    for view in &mut dashboard.swarms {
        let swarm = &mut view.swarm;
        for member in &mut swarm.members {
            let called = member.reservation.host == langspan_core::ANTIGRAVITY_HOST
                && idle(member)
                && open(&swarm.swarm_id, &member.reservation.session_id);
            if !called {
                continue;
            }
            if let Some(wait) = &mut member.waiting
                && now.saturating_sub(wait.since.at_ms) >= langspan_core::STILL_MS
            {
                wait.wait_source = WaitSource::Inferred;
                continue;
            }
            member.waiting = None;
            let first = &view.waiting;
            if (first.as_ref()).is_some_and(|w| w.session_id == member.reservation.session_id) {
                view.waiting = None;
            }
        }
        if view.waiting.is_none() {
            view.waiting = (swarm.members.iter()).find(|m| idle(m)).map(|m| {
                langspan_core::SwarmWaitingMember {
                    session_id: m.reservation.session_id.clone(),
                    kind: WaitKind::Idle,
                }
            });
        }
    }
}

fn ask(state: &Path, command: Command) -> Result<Outcome, crate::Error> {
    let request = crate::protocol::Request::new("read", command);
    match crate::ipc::client::call(state, &request)?.outcome {
        Outcome::Error { code, message } => Err(format!("{code}: {message}").into()),
        outcome => Ok(outcome),
    }
}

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
    let workspace = id.and_then(|id| {
        let view = dashboard.swarms.iter().find(|v| v.swarm.swarm_id == id)?;
        Some(view.swarm.workspace_id.as_str())
    });
    lines.extend(held(dashboard, workspace, None));
    lines.push(String::new());
    lines.join("\n")
}

const KEPT: usize = 3;

pub(super) fn held(
    dashboard: &Dashboard,
    workspace: Option<&str>,
    only: Option<&str>,
) -> Vec<String> {
    let asked = |session: &str| only.is_none_or(|only| only == session);
    let here = |session: &str| {
        asked(session)
            && workspace.is_none_or(|workspace| {
                (dashboard.agents.iter()).any(|agent| {
                    agent.workspace_id == workspace && agent.session_id.as_deref() == Some(session)
                })
            })
    };
    let (mut refused, mut reread, mut landings) = (Vec::new(), Vec::new(), Vec::new());
    let mut commits = Vec::new();
    let mut read_again = std::collections::BTreeSet::new();
    for item in &dashboard.collisions.items {
        let Some(session) = item.sessions.first() else {
            continue;
        };
        if item.state != CollisionState::Open
            || !asked(session)
            || workspace.is_some_and(|workspace| workspace != item.workspace_id)
        {
            continue;
        }
        let paths = item.paths.join(", ");
        match item.kind {
            CollisionKind::Conflict => {}
            CollisionKind::Stale => {
                read_again.insert((session.as_str(), item.paths.clone()));
                reread.push(format!(
                    "{session} must reread {paths}: it changed since its last read"
                ));
            }
            CollisionKind::UnreadLines => reread.push(format!(
                "{session} must reread {paths}: it contains changed lines"
            )),
            CollisionKind::Landing => landings.push(format!(
                "{session}'s landing is held: changes to {paths} could not be combined"
            )),
            CollisionKind::Commit => commits.push(format!(
                "{session}'s commit is held: it would take another agent's changes to {paths}"
            )),
        }
    }
    if let Some(denials) = &dashboard.denials {
        let plain = denials.conflicts.iter().filter(|c| c.semantic.is_none());
        refused.extend(
            (denials.semantic_conflicts.iter().chain(plain))
                .filter(|row| here(&row.session_id))
                .map(refusal),
        );
        reread.extend(
            (denials.stale_refusals.iter())
                .filter(|row| {
                    here(&row.session_id)
                        && !read_again.contains(&(row.session_id.as_str(), row.paths.clone()))
                })
                .map(|row| {
                    let paths = row.paths.join(", ");
                    format!(
                        "{} had to reread {paths}: it had changed{}",
                        row.session_id,
                        ago(row.age_ms)
                    )
                }),
        );
    }
    for turn in &dashboard.push_turns {
        if workspace.is_some_and(|workspace| workspace != turn.workspace_id) {
            continue;
        }
        let ahead = turn.holder_session.as_deref().unwrap_or("your terminal");
        landings.extend((turn.waiting.iter()).filter(|q| {
            only.is_none() || q.session_id.as_deref() == only
        }).map(|queued| {
            format!(
                "{} is waiting for its turn to land on {}: number {} in line, {ahead} is landing now",
                queued.session_id.as_deref().unwrap_or("Your terminal"),
                turn.onto,
                queued.position
            )
        }));
    }
    [refused, reread, commits, landings]
        .into_iter()
        .flat_map(|lines| {
            let more = lines.len().saturating_sub(KEPT);
            let rest = (more > 0).then(|| format!("  and {more} more like it"));
            (lines.into_iter().take(KEPT))
                .map(|line| crate::text::clean(&line, 400))
                .chain(rest)
        })
        .collect()
}

fn ago(age_ms: Option<u64>) -> String {
    age_ms.map_or_else(String::new, |age| {
        format!(" ({} ago)", crate::text::age(age))
    })
}

fn refusal(row: &DenialRow) -> String {
    let holders = row.holders.join(", ");
    let held = match &row.semantic {
        Some(s) => format!(
            "refused {}: {holders} was changing {} in {}",
            s.requested_scope, s.symbol, s.holder_scope
        ),
        None => format!("refused {}: {holders} was editing it", row.paths.join(", ")),
    };
    format!("{} {held}{}", row.session_id, ago(row.age_ms))
}

pub(super) struct Named {
    pub(super) name: String,
    pub(super) session_id: String,
    pub(super) pane_id: Option<String>,
}

pub(super) fn swarm<'a>(
    dashboard: &'a Dashboard,
    workspace: &str,
    id: Option<&str>,
) -> Result<&'a SwarmView, crate::Error> {
    let mut ours = (dashboard.swarms.iter()).filter(|v| v.swarm.workspace_id == workspace);
    match id {
        Some(id) => ours.find(|v| v.swarm.swarm_id == id),
        None => ours.find(|v| v.swarm.ended.is_none()),
    }
    .ok_or_else(|| "No such swarm is running in this workspace.".into())
}

pub(super) fn named(
    dashboard: &Dashboard,
    view: &SwarmView,
    name: &str,
) -> Result<Named, crate::Error> {
    let members = &view.swarm.members;
    if let Some(member) =
        (members.iter()).find(|m| m.reservation.name == name || m.reservation.session_id == name)
    {
        return Ok(Named {
            name: member.reservation.name.clone(),
            session_id: member.reservation.session_id.clone(),
            pane_id: member.pane.as_ref().map(|pane| pane.pane_id.clone()),
        });
    }
    if dashboard.agents.iter().any(|agent| {
        agent.workspace_id == view.swarm.workspace_id && agent.session_id.as_deref() == Some(name)
    }) {
        return Ok(Named {
            name: name.to_owned(),
            session_id: name.to_owned(),
            pane_id: None,
        });
    }
    let names: Vec<_> = members
        .iter()
        .map(|m| m.reservation.name.as_str())
        .collect();
    Err(format!(
        "No member is named {}. This swarm has {}.",
        crate::text::clean(name, 120),
        names.join(", ")
    )
    .into())
}

fn details(dashboard: &Dashboard, view: &SwarmView, who: &Named) -> String {
    let member = (view.swarm.members.iter()).find(|m| m.reservation.session_id == who.session_id);
    let row = (dashboard.agents.iter()).find(|a| a.session_id.as_ref() == Some(&who.session_id));
    let mut lines = vec![who.name.clone()];
    match member {
        Some(member) => {
            let role = if member.reservation.lead {
                "lead"
            } else {
                "agent"
            };
            lines.push(format!("{role} · {}", status(&view.swarm, member, row)));
        }
        None => lines.push("Outside the swarm: coordinated, with no pane here.".into()),
    }
    lines.push(format!("Session    {}", who.session_id));
    lines.push(format!("Workspace  {}", view.swarm.workspace_id));
    lines.push(format!("Swarm      {}", view.swarm.swarm_id));
    if let Some(row) = row {
        for (label, said) in [("Task      ", &row.task), ("Intent    ", &row.intent)] {
            lines.extend(said.as_ref().map(|said| format!("{label} {said}")));
        }
        if !row.editing.is_empty() {
            lines.push(format!("Editing    {}", row.editing.join(", ")));
        }
    }
    lines.extend(held(
        dashboard,
        Some(&view.swarm.workspace_id),
        Some(&who.session_id),
    ));
    lines.push(format!(
        "Message it: langspan swarm message TEXT --to {}",
        who.name
    ));
    if who.pane_id.is_some() {
        lines.push(format!(
            "Go there: langspan swarm attach {} --member {}",
            view.swarm.swarm_id, who.name
        ));
    }
    let lines: Vec<_> = lines
        .iter()
        .map(|line| crate::text::clean(line, 400))
        .collect();
    lines.join("\n") + "\n"
}

pub(super) fn show_member(state: &Path, id: Option<&str>, name: &str) -> Result<u8, crate::Error> {
    let dashboard = dashboard(state)?;
    let view = swarm(&dashboard, &super::swarm_workspace(state)?.workspace_id, id)?;
    let text = details(&dashboard, view, &named(&dashboard, view, name)?);
    std::io::stdout().write_all(text.as_bytes())?;
    Ok(0)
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
    lines.push(attention(view));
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
            let label = match &a.session_id {
                Some(id) => format!("{id}{task}"),
                None => format!("{} {}{task}", a.host, a.session),
            };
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

fn why(kind: WaitKind) -> &'static str {
    match kind {
        WaitKind::Permission => "permission prompt",
        WaitKind::Question => "question",
        WaitKind::NotJoined => "not joined",
        WaitKind::Idle => "idle at its input",
    }
}

fn inferred(member: &SwarmMember) -> bool {
    (member.waiting)
        .is_some_and(|w| w.kind != WaitKind::Idle && w.wait_source == WaitSource::Inferred)
}

/// Silent for long, from a tool that would have said that its reply ended, or
/// in an open call.
fn quiet(member: &SwarmMember) -> bool {
    let ends = member.reservation.host != langspan_core::ANTIGRAVITY_HOST;
    (member.waiting).is_some_and(|w| match w.wait_source {
        WaitSource::Hooks => false,
        WaitSource::Inferred => w.kind == WaitKind::Idle,
        WaitSource::Unknown => w.kind == WaitKind::Idle && ends,
    })
}

/// Why its last reply failed, in the person's words.
fn failure(kind: &str) -> String {
    match kind {
        "rate_limit" => "reached its usage limit".into(),
        "authentication_failed" => "is no longer signed in".into(),
        kind => format!(
            "stopped on an error of its service ({})",
            crate::text::clean(kind, 40)
        ),
    }
}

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
        (Some(WaitKind::Idle), _) if quiet(member) => "◇ nothing heard for ten minutes".into(),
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

pub(super) fn waiting(view: &SwarmView) -> Option<&SwarmMember> {
    let session = &view.waiting.as_ref()?.session_id;
    (view.swarm.members.iter()).find(|m| &m.reservation.session_id == session)
}

/// Who waits for the person. While a member has not joined, nothing can say
/// that nobody does: it may stand at a question LangSpan does not see.
pub(super) fn attention(view: &SwarmView) -> String {
    let lead_left = |m: &SwarmMember| m.reservation.lead && m.state == SwarmMemberState::Exited;
    if view.swarm.ended.is_none() && view.swarm.members.iter().any(lead_left) {
        return "⚑ The lead has left".into();
    }
    if let Some(said) = waiting(view).and_then(asks) {
        return format!("⚑ {said}");
    }
    let absent: Vec<_> = (view.swarm.members.iter())
        .filter(|m| {
            view.swarm.ended.is_none()
                && matches!(
                    m.state,
                    SwarmMemberState::Reserved | SwarmMemberState::Started
                )
        })
        .map(|m| crate::text::clean(&m.reservation.name, 24))
        .collect();
    if absent.is_empty() {
        return "✓ No agent is waiting on you".into();
    }
    format!(
        "◌ Not joined yet: {}. Whether you are needed shows once they have.",
        absent.join(", ")
    )
}

fn asks(member: &SwarmMember) -> Option<String> {
    let name = crate::text::clean(&member.reservation.name, 24);
    let antigravity = member.reservation.host == langspan_core::ANTIGRAVITY_HOST;
    Some(match member.waiting?.kind {
        WaitKind::Permission if inferred(member) => format!("{name} {INFERRED}"),
        WaitKind::Idle if quiet(member) => {
            format!(
                "nothing was heard from {name} for ten minutes: it may have stopped, or run one long command"
            )
        }
        WaitKind::Idle if antigravity => {
            format!("{name} may be idle: nothing was heard from it for two minutes")
        }
        WaitKind::NotJoined if member.state == SwarmMemberState::Reserved => {
            format!("{name} was never opened: the start of the swarm was interrupted")
        }
        WaitKind::NotJoined if antigravity => {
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
pub(super) mod wait;
