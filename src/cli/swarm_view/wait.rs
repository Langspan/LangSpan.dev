//! `swarm view --wait`: ends as soon as the person is needed or the run is
//! over, so that the tool that runs it in the background can tell them where
//! they are.
use super::{Dashboard, SwarmMember, SwarmMemberState, SwarmView, WaitKind, WaitSource, why};
use crate::install::{quote, user_install::detect};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long the coordinator may be away, as while it restarts.
const AWAY: Duration = Duration::from_secs(60);
/// The key of a coordinator that does not answer. Once told, it is told
/// again only after half an hour.
const SILENT: &str = "coordinator:silent";
const STILL_AWAY: Duration = Duration::from_secs(30 * 60);
/// How often it asks whether the swarm's tmux still runs: when that was
/// killed, nothing else reports it.
const TMUX: Duration = Duration::from_secs(20);

pub(in crate::cli) struct Need {
    pub(super) member: String,
    pub(super) key: String,
    pub(super) says: String,
    /// It has no pane to go to, or none worth going to.
    pub(super) left: bool,
}

/// Everything the person has to know, each under a key that names the reason
/// and when it began, so that it is told once and a later one is told again:
/// - a member that waits for them, or that left;
/// - when no member can go on by itself, the idle lead, or without one every
///   idle member. The key then has the start of the newest wait: each time
///   the work comes to a stop is a new reason.
pub(super) fn needs(view: &SwarmView) -> Vec<Need> {
    use SwarmMemberState::{Exited, Unstarted};
    let members = &view.swarm.members;
    let gone = |m: &SwarmMember| matches!(m.state, Exited | Unstarted);
    let idle = |m: &SwarmMember| m.waiting.is_some_and(|w| w.kind == WaitKind::Idle);
    let failed = |m: &SwarmMember| view.failures.contains_key(&m.reservation.name);
    let stuck = |m: &SwarmMember| {
        m.waiting.is_some() && (failed(m) || !super::quiet(m) && !super::inferred(m))
    };
    let silent = (members.iter().filter(|m| idle(m))).any(|m| {
        m.waiting
            .is_some_and(|w| w.wait_source == WaitSource::Unknown)
    });
    let stopped = members.iter().all(|m| gone(m) || stuck(m));
    let since = (members.iter().filter(|m| !gone(m)))
        .filter_map(|m| m.waiting)
        .map(|w| (w.since.generation, w.since.at_ms))
        .max();
    let leads = members
        .iter()
        .any(|m| m.reservation.lead && idle(m) && !failed(m));
    let need = |m: &SwarmMember| {
        let member = crate::text::clean(&m.reservation.name, 120);
        if gone(m) {
            return Some(left(&member, m.state == Unstarted));
        }
        let wait = m.waiting?;
        let own = (wait.since.generation, wait.since.at_ms);
        let (at, says) = match wait.kind {
            _ if failed(m) => {
                let why = super::failure(view.failures.get(&m.reservation.name)?);
                (own, format!("{member} {why}."))
            }
            WaitKind::Idle if super::quiet(m) => (own, super::asks(m)?),
            WaitKind::Idle if stopped && (m.reservation.lead || !leads) => (
                since?,
                match silent {
                    true => format!("{member} may be idle, and no agent seems to go on by itself."),
                    false => format!("{member} is idle, and no agent can go on by itself."),
                },
            ),
            WaitKind::Idle => return None,
            _ => (own, super::asks(m)?),
        };
        let kind = match wait.kind {
            _ if failed(m) => "failed".to_owned(),
            WaitKind::Idle if super::quiet(m) => "quiet".to_owned(),
            kind => why(kind).replace(' ', "-"),
        };
        let key = format!("{member}:{kind}:{}.{}", at.0, at.1);
        Some(Need {
            member,
            key,
            says,
            left: false,
        })
    };
    let hidden = view.left.iter();
    let hidden = hidden.map(|name| left(&crate::text::clean(name, 120), false));
    let mut needs: Vec<_> = members.iter().filter_map(need).chain(hidden).collect();
    needs.sort_by(|a, b| a.key.cmp(&b.key));
    needs
}

fn left(member: &str, unstarted: bool) -> Need {
    let says = match unstarted {
        true => "did not start.",
        false => "has left the swarm: its session or its pane was closed.",
    };
    Need {
        member: member.to_owned(),
        key: format!("{member}:gone"),
        says: format!("{member} {says}"),
        left: true,
    }
}

pub(in crate::cli) fn command(
    state: &Path,
    id: &str,
    seen: &[Need],
) -> Result<String, crate::Error> {
    let keys: Vec<_> = seen.iter().map(|need| need.key.as_str()).collect();
    watch(state, id, &keys.join(","))
}

fn watch(state: &Path, id: &str, seen: &str) -> Result<String, crate::Error> {
    let seen = match seen.is_empty() {
        true => String::new(),
        false => format!(" --seen {}", quote(seen)),
    };
    scoped(state, &format!("langspan swarm view {id} --wait{seen}"))
}

fn scoped(state: &Path, command: &str) -> Result<String, crate::Error> {
    let scope = detect::scope(&detect::UserHome::new(None)?, state);
    Ok(detect::program_in(&format!("{command}{scope}")))
}

fn go_there(
    state: &Path,
    id: &str,
    member: &str,
    root: &Path,
) -> Result<Vec<String>, crate::Error> {
    let attach = scoped(
        state,
        &format!("langspan swarm attach {id} --member {member}"),
    )?;
    let mut lines = vec![format!("Go to {member}: {attach}")];
    #[cfg(unix)]
    if let Some(open) = crate::swarm::requirements::window(&attach, root) {
        lines.push(format!("Or open it in a new window: {open}"));
    }
    #[cfg(not(unix))]
    let _ = root;
    Ok(lines)
}

fn report(
    state: &Path,
    dashboard: &Dashboard,
    view: &SwarmView,
    root: &Path,
) -> Result<String, crate::Error> {
    let id = &view.swarm.swarm_id;
    let mut text = super::render(dashboard, Some(id), |swarm| super::tasks(state, swarm));
    if view.swarm.ended.is_some() {
        return Ok(text);
    }
    let needs = needs(view);
    for need in &needs {
        text.push_str(&format!("⚑ {}\n", need.says));
        if need.left {
            continue;
        }
        for line in go_there(state, id, &need.member, root)? {
            text.push_str(&format!("{line}\n"));
        }
    }
    text.push_str(&format!("Keep watching: {}\n", command(state, id, &needs)?));
    Ok(text)
}

/// What it says when it cannot tell: silence would read as "nobody needs you".
fn blind(state: &Path, id: &str, seen: &str, error: &crate::Error) -> Result<String, crate::Error> {
    let why = super::one_line(error);
    let seen = [seen, SILENT].join(",");
    let watch = watch(state, id, seen.trim_matches(','))?;
    Ok(format!(
        "LangSpan's coordinator doesn't answer ({why}), so nobody can say whether an agent needs you. The agents may still be running.\nKeep watching: {watch}\n"
    ))
}

const OVER: &str = "The swarm is over: it was stopped, or its tmux was closed. What the agents wrote is still in the checkout.";

/// `AWAY`, or for tests only `LANGSPAN_TEST_AWAY_MS`, which can only shorten it.
fn grace() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = crate::text::test_setting::var("LANGSPAN_TEST_AWAY_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
    {
        return Duration::from_millis(ms).min(AWAY);
    }
    AWAY
}

/// Ends with something to tell the person, whatever happened. A need counts
/// from the second look on: a session that starts afresh in its pane has left
/// for a moment.
pub(super) fn run(state: &Path, id: Option<&str>, seen: &str) -> Result<u8, crate::Error> {
    let here = super::super::swarm_workspace(state)?;
    let told = seen;
    let seen: BTreeSet<&str> = told.split(',').collect();
    let mut id = id.map(str::to_owned);
    let mut answered = Instant::now();
    let away = match told.split(',').any(|key| key == SILENT) {
        true => STILL_AWAY,
        false => grace(),
    };
    let mut looked: Option<Instant> = None;
    let mut before = BTreeSet::new();
    loop {
        let next = Instant::now() + super::REFRESH;
        match super::dashboard(state) {
            Ok(dashboard) => {
                answered = Instant::now();
                let view = match super::swarm(&dashboard, &here.workspace_id, id.as_deref()) {
                    Ok(view) => view,
                    Err(error) if id.is_none() => return Err(error),
                    Err(_) => {
                        println!("{OVER}");
                        return Ok(0);
                    }
                };
                let new: BTreeSet<_> = (needs(view).into_iter())
                    .map(|need| need.key)
                    .filter(|key| !seen.contains(key.as_str()))
                    .collect();
                if !new.is_disjoint(&before) || view.swarm.ended.is_some() {
                    print!("{}", report(state, &dashboard, view, &here.root)?);
                    return Ok(0);
                }
                before = new;
                id = Some(view.swarm.swarm_id.clone());
                if looked.is_none_or(|at| at.elapsed() > TMUX) {
                    looked = Some(Instant::now());
                    let _the_next_look_says_it_is_over = view
                        .swarm
                        .terminal
                        .as_ref()
                        .map(|_| crate::swarm::control(state, &view.swarm.swarm_id));
                }
            }
            Err(error) if answered.elapsed() > away => {
                print!(
                    "{}",
                    blind(state, id.as_deref().unwrap_or_default(), told, &error)?
                );
                return Ok(1);
            }
            Err(_) => {}
        }
        crate::process::bounded::wait_for_deadline(next);
    }
}
