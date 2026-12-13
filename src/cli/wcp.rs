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
