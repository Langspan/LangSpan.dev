use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use langspan_core::DashboardEvent;

use super::model::Worker;
use super::shell::{FREE_TEXT, Item, Tone, labels};
use crate::process::bounded::{BoundedOutput, Capture, run_configured};

const SHOWN: usize = 12;
const DEADLINE: Duration = Duration::from_secs(60);
const KEPT: usize = 64 * 1024;
static ASKED: AtomicU64 = AtomicU64::new(0);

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

fn find(name: &str, workers: &[Worker]) -> Option<String> {
    let wanted = name.trim().to_lowercase();
    labels(workers)
        .into_iter()
        .zip(workers)
        .find(|(label, worker)| label.to_lowercase() == wanted || worker.session == name.trim())
        .map(|(_, worker)| worker.session.clone())
}

pub(crate) fn parse(input: &str, workers: &[Worker]) -> Option<Slash> {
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
            Some(session) => why(session),
            None => usage(&format!("No agent named {rest}")),
        },
        _ => usage(&format!("Unknown command /{name} · {FREE_TEXT}")),
    })
}

pub(crate) fn why(session: String) -> Slash {
    Slash::Run(vec![
        "brief".to_owned(),
        session,
        "--request-id".to_owned(),
        format!(
            "tui-why-{}-{}-{}",
            std::process::id(),
            crate::time::clock::now_ms(),
            ASKED.fetch_add(1, Ordering::Relaxed)
        ),
    ])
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
    labels(workers)
        .into_iter()
        .zip(workers)
        .find(|(_, worker)| worker.session == session)
        .map_or_else(|| session.to_owned(), |(label, _)| label)
}

pub(crate) fn event_item(event: &DashboardEvent, workers: &[Worker]) -> Option<Item> {
    if matches!(
        event.kind.as_str(),
        "session_liveness_observed" | "clock_anchored"
    ) {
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
    let mut item = Item::new(tone, head);
    if !event.paths.is_empty() {
        let more = match event.more_paths {
            0 => String::new(),
            n => format!(" +{n} more"),
        };
        item = item.detail(format!("{}{more}", event.paths.join(", ")));
    }
    Some(item)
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
