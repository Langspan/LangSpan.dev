// Adapter only: each input line is an array of [owner, disposition] pairs.
// It exposes actual public status output, without expected values or assertions.
use langspan_core::{Command, State, decide};
use serde_json::{Value, json};
use std::io::{self, BufRead};

fn main() {
    for line in io::stdin().lock().lines() {
        let rows: Vec<(u16, String)> = serde_json::from_str(&line.unwrap()).unwrap();
        let mut state = State {
            generation: 1,
            ..Default::default()
        };
        state.workspaces.insert(
            "w".into(),
            serde_json::from_value(json!({
                "workspace_id": "w", "root": "/fixture"
            }))
            .unwrap(),
        );
        for (i, (owner, disposition)) in rows.into_iter().enumerate() {
            let name = format!("s{owner}");
            state.sessions.entry(name.clone()).or_insert_with(|| {
                serde_json::from_value(json!({
                    "session_id": name, "workspace_id":"w", "generation":1
                }))
                .unwrap()
            });
            let key = format!("item{i}");
            state.leases.insert(
                key.clone(),
                serde_json::from_value(json!({
                    "lease_id":key, "session_id":name, "workspace_id":"w","generation":1,
                    "expires_at_ms":1000, "paths":[format!("{i}.rs")], "status":disposition
                }))
                .unwrap(),
            );
        }
        let result = decide(&state, &Command::Status, "read", 100);
        let wire: Value = serde_json::to_value(result.outcome).unwrap();
        println!("{}", json!({"events":result.events.len(),"outcome":wire}));
    }
}
