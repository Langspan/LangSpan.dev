use langspan::ipc::client;
use langspan_core::{Lease, LeaseStatus, State};
use serde::Serialize;
use serde_json::json;
use std::path::Path;

fn state(state_dir: &Path) -> Result<State, langspan::Error> {
    let (state, summary) = client::status_from(state_dir, &["intents"])?;
    if summary.omitted_sessions > 0 || summary.omitted_open > 0 {
        return Ok(client::full_state(state_dir)?);
    }
    Ok(state)
}

fn live<'a>(state: &'a State, session: &'a str) -> impl Iterator<Item = &'a Lease> {
    state.leases().values().filter(move |lease| {
        lease.session_id == session
            && lease.generation == state.generation()
            && lease.status == LeaseStatus::Active
    })
}

#[derive(Serialize)]
struct SessionRow<'a> {
    session_id: &'a str,
    workspace_id: &'a str,
    harness: &'a str,
    generation: &'static str,
    live_lease_count: usize,
}

impl SessionRow<'_> {
    fn print(&self) {
        println!(
            "{} {} {} {} ({} live leases)",
            self.session_id,
            self.workspace_id,
            self.harness,
            self.generation,
            self.live_lease_count
        );
    }
}

fn session_row<'a>(state: &State, s: &'a langspan_core::Session) -> SessionRow<'a> {
    SessionRow {
        session_id: s.session_id.as_str(),
        workspace_id: &s.workspace_id,
        harness: s.session_id.split('.').next().unwrap_or(&s.session_id),
        generation: if s.generation == state.generation() {
            "current"
        } else {
            "earlier"
        },
        live_lease_count: live(&state, &s.session_id).count(),
    }
}

pub(super) fn sessions(
    state_dir: &Path,
    id: Option<&str>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let state = state(state_dir)?;
    if let Some(id) = id {
        let session = state
            .sessions()
            .get(id)
            .ok_or_else(|| format!("unknown session {id}"))?;
        let row = session_row(&state, session);
        let summary = state
            .intents()
            .values()
            .find(|i| i.session_id == id)
            .map(|i| i.summary.as_str());
        if json {
            let mut value = serde_json::to_value(row)?;
            value["intent_summary"] = json!(summary);
            value["leases"] = json!(live(&state, id).map(|l| json!({"lease_id": l.lease_id, "paths": l.paths, "expires_at_ms": l.expires_at_ms})).collect::<Vec<_>>());
            println!("{value}");
        } else {
            row.print();
            if let Some(summary) = summary {
                println!("intent: {summary}");
            }
            for l in live(&state, id) {
                println!(
                    "{} {} expires at {}",
                    l.lease_id,
                    l.paths.join(", "),
                    l.expires_at_ms
                );
            }
        }
    } else {
        let rows = state.sessions().values().map(|s| session_row(&state, s));
        if json {
            println!("{}", json!({"sessions": rows.collect::<Vec<_>>()}));
        } else {
            for row in rows {
                row.print();
            }
        }
    }
    Ok(0)
}

pub(super) fn release(
    state_dir: &Path,
    session: &str,
    paths: &[&str],
    json: bool,
) -> Result<u8, langspan::Error> {
    let state = state(state_dir)?;
    let mut released = Vec::new();
    for lease in
        live(&state, session).filter(|l| l.paths.iter().any(|p| paths.contains(&p.as_str())))
    {
        let id = &lease.lease_id;
        let command = langspan_core::Command::Complete {
            session_id: session.into(),
            lease_id: id.clone(),
        };
        let result = langspan::cli::ask(
            state_dir,
            langspan::hook::wire_id("release", &[session, id]),
            command,
        )
        .map_err(|e| {
            format!(
                "could not release lease {id} ({} already released): {e}",
                released.len()
            )
        })?;
        if !matches!(result, langspan_core::Outcome::Completed { lease_id } if lease_id == *id) {
            return Err(format!("unexpected response completing lease {id}").into());
        }
        if !json {
            let extra: Vec<_> = lease
                .paths
                .iter()
                .map(String::as_str)
                .filter(|p| !paths.contains(p))
                .collect();
            if extra.is_empty() {
                println!("released lease {id}");
            } else {
                println!("released lease {id} (also covered: {})", extra.join(", "));
            }
        }
        released.push(json!({"lease_id":id, "paths":lease.paths}));
    }
    if released.is_empty() {
        return Err(format!("no lease of {session} covers {}", paths.join(", ")).into());
    }
    if json {
        println!("{}", json!({"released":released}));
    }
    Ok(0)
}
