use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use langspan_core::{DashboardEvent, Outcome, RefusalKind};

use super::live::host_name;
use super::model::{Relation, State, Worker};
use super::motion::Palette;
use super::shell::{
    FREE_TEXT, Item, Tone, item_lines, labels, truncate_end, truncate_start, width,
};
use crate::process::bounded::{BoundedOutput, Capture, run_configured};

const SHOWN: usize = 12;
const DEADLINE: Duration = Duration::from_secs(60);
const KEPT: usize = 64 * 1024;

pub(crate) type Run = Arc<dyn Fn(&[String]) -> Item + Send + Sync>;

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Slash {
    Run(Vec<String>),
    Swarm(String),
    Say(Item),
}

fn args(words: &[&str]) -> Slash {
    Slash::Run(words.iter().map(|word| (*word).to_owned()).collect())
}

fn find(name: &str, workers: &[Worker]) -> Option<usize> {
    let wanted = name.trim().to_lowercase();
    labels(workers)
        .into_iter()
        .zip(workers)
        .position(|(label, worker)| label.to_lowercase() == wanted || worker.session == name.trim())
}

pub(crate) type Waiting = Vec<(String, String, String, Option<(String, String)>)>;

pub(crate) fn parse(
    input: &str,
    workers: &[Worker],
    waiting: &Waiting,
    columns: u16,
) -> Option<Slash> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    let Some(command) = input.strip_prefix('/') else {
        return Some(Slash::Say(Item::new(Tone::Hint, FREE_TEXT)));
    };
    let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
    let rest = rest.trim();
    let usage = |text: &str| Slash::Say(Item::new(Tone::Hint, text));
    Some(match name {
        "status" => args(&["status"]),
        "doctor" => args(&["doctor"]),
        "connect" => args(&["setup"]),
        "stop" if rest.is_empty() => args(&["swarm", "stop"]),
        "stop" => usage("Usage: /stop (stops the whole swarm; it takes no agent)"),
        "swarm" if rest.is_empty() => usage("Usage: /swarm <goal>"),
        "swarm" => Slash::Swarm(rest.to_owned()),
        "why" if rest.is_empty() => usage("Usage: /why <agent>"),
        "why" => match find(rest, workers) {
            Some(at) => Slash::Say(why(at, workers, waiting, columns)),
            None => usage(&format!("No agent named {rest}")),
        },
        _ => usage(&format!("Unknown command /{name} · {FREE_TEXT}")),
    })
}

pub(crate) fn why(at: usize, workers: &[Worker], waiting: &Waiting, columns: u16) -> Item {
    let names = labels(workers);
    let (Some(worker), Some(name)) = (workers.get(at), names.get(at)) else {
        return Item::new(Tone::Hint, "That agent has left");
    };
    let pending = (waiting.iter()).find(|(s, ..)| *s == worker.session);
    let refused = pending.map(|(_, _, head, _)| head);
    let refused_paths: Vec<&str> = (waiting.iter())
        .filter(|(s, _, head, _)| *s == worker.session && Some(head) == refused)
        .map(|(_, path, ..)| path.as_str())
        .collect();
    let released = pending
        .and_then(|(.., holder)| holder.as_ref())
        .filter(|(peer, _)| {
            (workers.iter()).any(|w| {
                w.session == *peer
                    && w.live.live
                    && !(refused_paths.iter()).any(|path| w.live.leases.iter().any(|l| l == path))
            })
        })
        .map(|(peer, files)| (who(peer, workers), files));
    let file = worker.display_file();
    let owner = worker.wait.and_then(|wait| names.get(wait.owner));
    let semantic = match &worker.live.refusal {
        Some(Outcome::SemanticConflict {
            holder_session_id,
            symbol,
            holder_scope,
            ..
        }) => Some((who(holder_session_id, workers), symbol, holder_scope)),
        _ => None,
    };
    let label = name.as_str();
    let answer = |keep: usize| {
        let file = &truncate_start(file, keep);
        let name = &truncate_end(name, keep);
        let (head, then) = match (&semantic, worker.wait) {
            (Some((holder, symbol, scope)), _) => (
                format!(
                    "{name} is waiting: {} is changing {} in {}.",
                    truncate_end(holder, keep),
                    truncate_end(symbol, keep),
                    truncate_start(scope, keep)
                ),
                "It resumes when that change finishes.",
            ),
            (_, Some(wait)) => {
                let owner = &truncate_end(owner.map_or("another agent", String::as_str), keep);
                match wait.relation {
                    Relation::SameFile => (
                        format!("{name} is waiting: {owner} is editing {file}."),
                        "It resumes when that edit finishes.",
                    ),
                    Relation::Uses(symbol) => (
                        format!(
                            "{name} is waiting: {owner} is changing {}, which {file} uses.",
                            truncate_end(symbol, keep)
                        ),
                        "It resumes when that change finishes.",
                    ),
                }
            }
            _ if worker.state == State::Hold => (
                format!("{name} is waiting for your OK."),
                "Answer it in its own window.",
            ),
            _ if worker.state == State::Waiting => (
                format!("{name} is waiting for its turn to land."),
                "It lands when the landings ahead of it finish.",
            ),
            _ if let Some((peer, files)) = &released => (
                format!(
                    "{name} is not waiting any more: {} finished editing {}.",
                    truncate_end(peer, keep),
                    truncate_start(files, keep)
                ),
                "It resumes on its next try.",
            ),
            _ if let Some(head) = refused => {
                let mut head = match head.strip_prefix(label) {
                    Some(rest) => format!("{name}{rest}"),
                    None => head.clone(),
                };
                for path in &refused_paths {
                    head = head.replace(path, &truncate_start(path, keep));
                }
                (format!("{head}."), "")
            }
            _ if !file.is_empty() => (
                format!("{name} is not waiting; it is working on {file}."),
                "",
            ),
            _ => (format!("{name} is not waiting."), ""),
        };
        let item = Item::new(Tone::Plain, head);
        match then.is_empty() {
            true => item,
            false => item.detail(then),
        }
    };
    let mut parts = vec![name.as_str(), file, owner.map_or("", String::as_str)];
    parts.extend(&refused_paths);
    if let Some((peer, files)) = &released {
        parts.extend([peer.as_str(), files.as_str()]);
    }
    if let Some((holder, symbol, scope)) = &semantic {
        parts.extend([holder.as_str(), symbol.as_str(), scope.as_str()]);
    }
    let longest = parts.into_iter().map(width).max().unwrap_or(0);
    let rows = |item: &Item| item_lines(item, columns, Palette::no_color()).len();
    (1..=longest)
        .rev()
        .map(answer)
        .find(|item| rows(item) <= 3)
        .unwrap_or_else(|| answer(longest))
}

pub(crate) fn child(state_dir: PathBuf) -> Run {
    Arc::new(move |args| {
        let shown = format!("langspan {}", args.join(" "));
        let output = std::env::current_exe().and_then(|exe| {
            run_configured(
                exe,
                Instant::now() + DEADLINE,
                Capture::Tail(KEPT),
                Capture::Tail(KEPT),
                |command| {
                    command
                        .args(args)
                        .env("LANGSPAN_STATE_DIR", &state_dir)
                        .stdin(std::process::Stdio::null());
                },
            )
            .map_err(std::io::Error::from)
        });
        match output {
            Ok(BoundedOutput::Exited {
                status,
                stdout,
                stderr,
            }) => {
                let mut text = String::from_utf8_lossy(&stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&stderr));
                answer(&shown, status.success(), &text)
            }
            Ok(BoundedOutput::TimedOut { .. }) => Item::new(
                Tone::Bad,
                format!("{shown} gave no answer in {} seconds", DEADLINE.as_secs()),
            ),
            Err(error) => {
                Item::new(Tone::Bad, format!("{shown} could not start")).detail(error.to_string())
            }
        }
    })
}

pub(crate) fn answer(shown: &str, ok: bool, output: &str) -> Item {
    let rows: Vec<String> = output
        .lines()
        .map(|row| crate::text::clean(row.trim_end(), 400))
        .filter(|row| !row.trim().is_empty())
        .collect();
    let tone = if ok { Tone::Plain } else { Tone::Bad };
    let Some((head, rest)) = rows.split_first() else {
        return Item::new(
            tone,
            format!("{shown} {}", if ok { "finished" } else { "failed" }),
        );
    };
    let mut item = Item::new(tone, head.clone());
    for row in rest.iter().take(SHOWN) {
        item = item.detail(row.clone());
    }
    if rest.len() > SHOWN {
        item = item.detail(format!(
            "… {} more lines · run `{shown}` for all of it",
            rest.len() - SHOWN
        ));
    }
    item
}

fn who(session: &str, workers: &[Worker]) -> String {
    let host = session
        .split_once('.')
        .map_or("An agent", |(host, _)| host_name(host));
    labels(workers)
        .into_iter()
        .zip(workers)
        .find(|(_, worker)| worker.session == session)
        .map_or_else(|| host.to_owned(), |(label, _)| label)
}

fn unique(event: &DashboardEvent) -> Vec<&str> {
    let mut shown: Vec<&str> = Vec::new();
    for path in &event.paths {
        if !shown.contains(&path.as_str()) {
            shown.push(path);
        }
    }
    shown
}

fn paths(event: &DashboardEvent) -> String {
    let shown = unique(event);
    match event.more_paths {
        0 => shown.join(", "),
        n => format!("{} +{n} more", shown.join(", ")),
    }
}

fn editing(event: &DashboardEvent, peer: &str, workers: &[Worker]) -> String {
    let leases = (workers.iter())
        .find(|w| w.session == peer && w.live.live)
        .map(|w| &w.live.leases);
    let asked = unique(event);
    let held: Vec<&str> = (asked.iter().copied())
        .filter(|path| leases.is_some_and(|l| l.iter().any(|held| held == path)))
        .collect();
    match (held.is_empty(), asked.len() + event.more_paths as usize) {
        (false, _) => held.join(", "),
        (true, 1) => paths(event),
        (true, _) => format!("one of {}", paths(event)),
    }
}

pub(crate) fn event_item(event: &DashboardEvent, workers: &[Worker]) -> Option<Item> {
    if event.kind == "clock_anchored" {
        return None;
    }
    let what = event.kind.replace('_', " ");
    let head = match &event.session_id {
        Some(session) => format!("{} {what}", who(session, workers)),
        None => what,
    };
    let tone = match event.kind.as_str() {
        "write_refused" => Tone::Warn,
        _ => Tone::Plain,
    };
    let item = Item::new(tone, head);
    Some(match event.paths.is_empty() {
        true => item,
        false => item.detail(paths(event)),
    })
}

pub(crate) fn story_item(
    event: &DashboardEvent,
    workers: &[Worker],
    waiting: &mut Waiting,
) -> Option<Item> {
    if let Some(landing) = &event.landing {
        return Some(Item::new(Tone::Good, format!("Landed on {}", landing.onto)));
    }
    let session = event.session_id.as_deref()?;
    let whole = matches!(
        event.refusal,
        Some(RefusalKind::LandingHeld | RefusalKind::CommitHeld)
    );
    if event.paths.is_empty() && event.more_paths == 0 && !whole {
        return (event.kind == "session_registered")
            .then(|| Item::new(Tone::Plain, format!("{} joined", who(session, workers))));
    }
    let name = who(session, workers);
    let held = |(who, path, ..): &(String, String, String, _)| {
        who == session && event.paths.contains(path)
    };
    let waited = waiting.iter().position(held);
    match event.kind.as_str() {
        "session_registered" => Some(Item::new(Tone::Plain, format!("{name} joined"))),
        "write_refused" => {
            let files = paths(event);
            let peer = event.peer_session_id.as_deref().map(|p| who(p, workers));
            let other = peer.as_deref().unwrap_or("another agent");
            let mut holder = None;
            let (tone, head, resumes) = match (event.refusal, &peer) {
                (Some(RefusalKind::StaleBase), _) => (
                    Tone::Plain,
                    format!("{name} must reread {files}: it changed since its last read"),
                    true,
                ),
                (Some(RefusalKind::UnreadLines), _) => (
                    Tone::Plain,
                    format!("{name} must reread {files}: {other} changed lines it has not read"),
                    true,
                ),
                (Some(RefusalKind::LandingHeld), _) => (
                    Tone::Warn,
                    format!("{name}'s landing is held: the integration branch is red"),
                    false,
                ),
                (Some(RefusalKind::RenameHeld), _) => (
                    Tone::Warn,
                    format!("{name}'s rename in {files} is held: {other} still uses that name"),
                    false,
                ),
                (Some(RefusalKind::CommitHeld), _) => (
                    Tone::Warn,
                    format!("{name}'s commit is held: it would take {other}'s changes"),
                    false,
                ),
                (_, Some(peer)) => {
                    let sid = event.peer_session_id.clone().unwrap_or_default();
                    let files = editing(event, &sid, workers);
                    let head = format!("{name} is waiting: {peer} is editing {files}");
                    holder = Some((sid, files));
                    (Tone::Warn, head, true)
                }
                _ => (
                    Tone::Warn,
                    format!("{name} is waiting: another agent is editing {files}"),
                    true,
                ),
            };
            if resumes {
                let same = |path: &String| {
                    waiting
                        .iter()
                        .any(|(s, p, h, _)| s == session && p == path && *h == head)
                };
                if event.paths.iter().all(same) && !event.paths.is_empty() {
                    return None;
                }
                waiting.retain(|entry| !held(entry));
                waiting.extend(
                    (event.paths.iter())
                        .map(|p| (session.to_owned(), p.clone(), head.clone(), holder.clone())),
                );
            }
            Some(Item::new(tone, head))
        }
        "lease_granted" => Some(match waited {
            Some(_) => {
                waiting.retain(|entry| !held(entry));
                Item::new(Tone::Good, format!("{name} resumed on {}", paths(event)))
            }
            None => Item::new(Tone::Plain, format!("{name} working on {}", paths(event))),
        }),
        _ => None,
    }
}

pub(crate) type Open = Arc<dyn Fn(&str, &str) -> Item + Send + Sync>;

pub(crate) fn focus(state_dir: PathBuf) -> Open {
    Arc::new(move |swarm, pane| {
        match crate::swarm::control(&state_dir, swarm).and_then(|c| c.focus(pane)) {
            Ok(true) => Item::new(Tone::Good, "Opened its pane"),
            Ok(false) => Item::new(Tone::Warn, "Its pane is not tagged for this swarm"),
            Err(error) => Item::new(Tone::Bad, "Could not open its pane").detail(error.to_string()),
        }
    })
}

pub(crate) fn needs_you(label: &str, pane: bool, first: bool) -> Item {
    let how = match (pane, first) {
        (true, true) => format!("↑ then Enter opens {label}"),
        (true, false) => format!("↑ then ← → to {label}, Enter opens it"),
        (false, _) => format!("Answer it in {label}'s own window"),
    };
    Item::new(Tone::Alert, "Needs you")
        .detail(format!("{label} is waiting for your OK"))
        .detail(format!("{how} · /why {label} shows why"))
}

pub(crate) fn choices(input: &str, workers: &[Worker]) -> Vec<(String, &'static str)> {
    if let Some(rest) = input.strip_prefix("/why ") {
        let wanted = rest.trim_start().to_lowercase();
        return labels(workers)
            .into_iter()
            .filter(|label| label.to_lowercase().starts_with(&wanted))
            .map(|label| (format!("/why {label}"), ""))
            .collect();
    }
    if !input.starts_with('/') || input.contains(' ') {
        return Vec::new();
    }
    super::shell::COMMANDS
        .iter()
        .filter(|(name, _)| name.starts_with(input))
        .map(|(name, what)| ((*name).to_owned(), *what))
        .collect()
}
