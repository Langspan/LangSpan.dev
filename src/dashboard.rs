use crate::{ipc::client, person::value, protocol::Request};

pub(crate) mod steps;
pub(crate) mod terminal;

use langspan_core::{Command, DashboardEvent, DashboardEvents, Outcome};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const DEFAULT_PORT: u16 = 7311;

pub fn retired_notice() -> &'static str {
    "The browser dashboard was retired; run `langspan` for the terminal view."
}

fn ask_coordinator(state_dir: &Path, command: Command) -> Result<Outcome, crate::Error> {
    match client::call(state_dir, &Request::new("read", command))?.outcome {
        Outcome::Error { code, message } => Err(format!("{code}: {message}").into()),
        outcome => Ok(outcome),
    }
}

fn unexpected_outcome(expected: &str) -> String {
    format!(
        "the coordinator answered with something other than {expected}; restart the daemon after upgrading LangSpan"
    )
}

const LOG_DEADLINE: Duration = Duration::from_secs(10);

pub(crate) fn value_answer(
    state_dir: &Path,
    sources: &value::Sources,
    log: &mut value::Log,
) -> serde_json::Value {
    let now_ms = crate::store::wall_now_ms();
    let queue = crate::checks::landing::queued_landings(state_dir);
    let read = value::read(sources, now_ms, queue);
    let deadline = Instant::now() + LOG_DEADLINE;
    let folded = loop {
        let cmd = Command::Events {
            after: log.next,
            limit: 1000,
        };
        match ask_coordinator(state_dir, cmd) {
            Ok(Outcome::Events { events }) if events.is_empty() => break Ok(true),
            Ok(Outcome::Events { events }) => events.iter().for_each(|event| log.add(event)),
            Ok(_) => break Err(unexpected_outcome("events")),
            Err(error) => break Err(error.to_string()),
        }
        if Instant::now() >= deadline {
            break Ok(false);
        }
    };
    value::answer(folded.map(|complete| (log, complete)), &read, now_ms)
}

fn read_snapshot(state_dir: &Path) -> Result<langspan_core::Dashboard, crate::Error> {
    match ask_coordinator(state_dir, Command::Dashboard)? {
        Outcome::Dashboard { dashboard } => Ok(dashboard),
        _ => Err(unexpected_outcome("a dashboard view").into()),
    }
}

fn feed_page(after: u64, events: &[langspan_core::RecordedEvent]) -> DashboardEvents {
    use serde_json::Value;
    let rows = events.iter().map(|recorded| {
        let value = serde_json::to_value(&recorded.event).unwrap_or_default();
        let mut queue = std::collections::VecDeque::from([&value]);
        let (mut session_id, mut workspace_id, mut at_ms) = (None, None, None);
        let mut paths = Vec::new();
        while let Some(next) = queue.pop_front() {
            match next {
                Value::Object(fields) => {
                    for (key, field) in fields {
                        match (key.as_str(), field) {
                            ("session_id", Value::String(id)) => {
                                session_id = session_id.or(Some(id.as_str()));
                            }
                            ("workspace_id", Value::String(id)) => {
                                workspace_id = workspace_id.or(Some(id.as_str()));
                            }
                            ("at_ms" | "observed_at_ms", Value::Number(ms)) => {
                                at_ms = at_ms.or_else(|| ms.as_u64());
                            }
                            ("path", Value::String(path)) => paths.push(path.clone()),
                            ("paths", Value::Array(items)) => paths
                                .extend(items.iter().filter_map(Value::as_str).map(str::to_owned)),
                            ("concurrent_holders", _) => {}
                            _ => queue.push_back(field),
                        }
                    }
                }
                Value::Array(items) => queue.extend(items),
                _ => {}
            }
        }
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        DashboardEvent::new(recorded.seq, kind, session_id, workspace_id, at_ms, paths)
            .detail(&recorded.event)
    });
    DashboardEvents::new(after, rows.collect())
}

const IGNORE_DEADLINE: Duration = Duration::from_secs(2);

fn hide_snapshot_ignored(dashboard: &langspan_core::Dashboard, rows: &mut [DashboardEvent]) {
    use std::collections::{BTreeSet, HashMap};
    let sessions: HashMap<&str, &str> = (dashboard.agents.iter())
        .filter_map(|a| Some((a.session_id.as_deref()?, a.workspace_id.as_str())))
        .collect();
    let places = workspaces_of(rows, &sessions);
    let mut asked: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for (row, workspace) in rows.iter().zip(&places) {
        let Some(workspace) = workspace else { continue };
        asked.entry(workspace).or_default().extend(
            row.paths
                .iter()
                .map(String::as_str)
                .filter(|p| !Path::new(p).is_absolute() && !p.split('/').any(|part| part == "..")),
        );
    }
    let deadline = Instant::now() + IGNORE_DEADLINE;
    let mut ignored: HashMap<String, BTreeSet<String>> = HashMap::new();
    for workspace in &dashboard.workspaces {
        let Some(paths) = asked.get(workspace.workspace_id.as_str()) else {
            continue;
        };
        let mut found = BTreeSet::new();
        for chunk in paths.iter().copied().collect::<Vec<_>>().chunks(256) {
            let args = [&["-c", "core.quotePath=false", "check-ignore", "--"], chunk].concat();
            let root = Path::new(&workspace.root);
            if let Ok((status, out)) = crate::git::run_with_env(root, &args, &[], deadline, 1 << 20)
                && status.success()
            {
                found.extend(String::from_utf8_lossy(&out).lines().map(str::to_owned));
            }
        }
        ignored.insert(workspace.workspace_id.clone(), found);
    }
    drop_paths(rows, &places, &ignored);
}

fn workspaces_of(
    rows: &[DashboardEvent],
    sessions: &std::collections::HashMap<&str, &str>,
) -> Vec<Option<String>> {
    let mut seen: std::collections::HashMap<&str, &str> = sessions.clone();
    for row in rows {
        if let (Some(session), Some(workspace)) = (&row.session_id, &row.workspace_id) {
            seen.insert(session, workspace);
        }
    }
    let session = |row: &DashboardEvent| row.session_id.as_deref().and_then(|s| seen.get(s));
    (rows.iter())
        .map(|row| {
            row.workspace_id
                .clone()
                .or_else(|| session(row).map(|w| (*w).to_owned()))
        })
        .collect()
}

fn drop_paths(
    rows: &mut [DashboardEvent],
    places: &[Option<String>],
    ignored: &std::collections::HashMap<String, std::collections::BTreeSet<String>>,
) {
    for (row, place) in rows.iter_mut().zip(places) {
        if let Some(gone) = place.as_ref().and_then(|w| ignored.get(w)) {
            row.paths.retain(|p| !gone.contains(p));
        }
    }
}

fn read_events(state_dir: &Path, after: u64, limit: u32) -> Result<DashboardEvents, crate::Error> {
    match ask_coordinator(state_dir, Command::Events { after, limit })? {
        Outcome::Events { events } => Ok(feed_page(after, &events)),
        _ => Err(unexpected_outcome("events").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_paths_leave_only_their_workspaces_rows() {
        let row = |session: &str, workspace: Option<&str>| {
            DashboardEvent::new(
                1,
                "operation_observed",
                Some(session),
                workspace,
                Some(5),
                vec!["target/out.md".into(), "src/a.rs".into()],
            )
        };
        let mut rows = [
            row("s1", Some("work")),
            row("s2", Some("other")),
            row("s1", None),
            row("s3", None),
            row("s4", None),
        ];
        let known = [("s3", "work")].into();
        let places = workspaces_of(&rows, &known);
        assert_eq!(
            places,
            [
                Some("work"),
                Some("other"),
                Some("work"),
                Some("work"),
                None
            ]
            .map(|w| w.map(str::to_owned))
        );
        let ignored = [("work".to_owned(), ["target/out.md".to_owned()].into())].into();
        drop_paths(&mut rows, &places, &ignored);
        let kept: Vec<usize> = rows.iter().map(|r| r.paths.len()).collect();
        assert_eq!(kept, [1, 2, 1, 1, 2]);
        assert_eq!(rows[0].paths, ["src/a.rs"]);
    }

    fn feed_json(
        after: u64,
        events: impl IntoIterator<Item = serde_json::Value>,
    ) -> serde_json::Value {
        let recorded: Vec<langspan_core::RecordedEvent> = events
            .into_iter()
            .zip(after + 1..)
            .map(|(event, seq)| langspan_core::RecordedEvent {
                seq,
                event: serde_json::from_value(event).unwrap(),
            })
            .collect();
        serde_json::to_value(feed_page(after, &recorded)).unwrap()
    }

    #[test]
    fn the_event_feed_keeps_ids_times_and_paths_and_drops_every_text() {
        use langspan_core::{DASHBOARD_PATHS, DASHBOARD_TEXT};
        let long = "d/".repeat(DASHBOARD_TEXT);
        let many: Vec<String> = (0..DASHBOARD_PATHS + 2)
            .map(|n| format!("f{n}.rs"))
            .collect();
        let mut leased = many.clone();
        leased[0] = long.clone();
        let page = feed_json(
            40,
            [
                serde_json::json!({"type": "session_prompted", "session_id": "s1",
                    "summary": "SECRET-PROMPT", "at_ms": 5, "generation": 1}),
                serde_json::json!({"type": "message_sent", "at_ms": 6, "message": {
                    "message_id": "m1", "workspace_id": "work", "from": "s1",
                    "to": {"kind": "everyone"}, "text": "SECRET-MESSAGE", "paths": ["a.rs"]}}),
                serde_json::json!({"type": "remote_published", "workspace_id": "work", "sequence": 1,
                    "signature": "SECRET-SIGNATURE", "payload": "SECRET-PAYLOAD", "published_at_ms": 7}),
                serde_json::json!({"type": "intent_set", "intent": {"session_id": "s1",
                    "workspace_id": "work", "paths": ["b.rs"], "summary": "SECRET-TASK", "generation": 1}}),
                serde_json::json!({"type": "lease_granted", "lease": {"lease_id": "l1",
                    "session_id": "s1", "workspace_id": "work", "paths": leased,
                    "generation": 1, "expires_at_ms": 9, "status": "active"}}),
                serde_json::json!({"type": "booted", "generation": 2}),
                serde_json::json!({"type": "write_refused", "session_id": "s2", "workspace_id": "work",
                    "kind": "stale_base", "paths": ["b.rs"], "peer_session_id": "s1",
                    "input_digest": "SECRET-DIGEST", "at_ms": 10, "generation": 2}),
                serde_json::json!({"type": "operation_observed", "observation": {
                    "observation_id": "o1", "session_id": "s2", "workspace_id": "work",
                    "operation_id": "op1", "source": "codex", "tool": "Edit", "paths": ["b.rs"],
                    "result": "succeeded", "lease_id": "l2", "lease_relation": "current",
                    "concurrent_holders": [{"lease_id": "l1", "session_id": "s1", "paths": ["c.rs"]}],
                    "observed_at_ms": 11, "generation": 2}}),
            ],
        );
        let mut clipped: String = long.chars().take(DASHBOARD_TEXT - 1).collect();
        clipped.push('…');
        let mut shown: Vec<String> = many[..DASHBOARD_PATHS].to_vec();
        shown[0] = clipped;
        assert_eq!(
            page,
            serde_json::json!({"version": 2, "next": 48, "events": [
                {"seq": 41, "type": "session_prompted", "session_id": "s1", "at_ms": 5,
                 "paths": [], "more_paths": 0},
                {"seq": 42, "type": "message_sent", "session_id": "s1", "workspace_id": "work",
                 "at_ms": 6, "paths": ["a.rs"], "more_paths": 0, "message_id": "m1"},
                {"seq": 43, "type": "remote_published", "workspace_id": "work",
                 "paths": [], "more_paths": 0},
                {"seq": 44, "type": "intent_set", "session_id": "s1", "workspace_id": "work",
                 "paths": ["b.rs"], "more_paths": 0},
                {"seq": 45, "type": "lease_granted", "session_id": "s1", "workspace_id": "work",
                 "paths": shown, "more_paths": 2},
                {"seq": 46, "type": "booted", "paths": [], "more_paths": 0},
                {"seq": 47, "type": "write_refused", "session_id": "s2", "workspace_id": "work",
                 "at_ms": 10, "paths": ["b.rs"], "more_paths": 0,
                 "peer_session_id": "s1", "refusal": "stale_base"},
                {"seq": 48, "type": "operation_observed", "session_id": "s2",
                 "workspace_id": "work", "at_ms": 11, "paths": ["b.rs"], "more_paths": 0,
                 "tool": "Edit", "result": "succeeded"},
            ]})
        );
        assert!(!page.to_string().contains("SECRET"), "{page}");
        assert_eq!(
            feed_json(46, []),
            serde_json::json!({"version": 2, "next": 46, "events": []})
        );
    }

    #[test]
    fn a_message_row_names_its_sender_and_its_id_but_never_its_text() {
        let page = feed_json(
            0,
            [
                serde_json::json!({"type": "message_sent", "at_ms": 6, "message": {
                    "message_id": "m1", "workspace_id": "work", "from": "s1",
                    "to": {"kind": "session", "session_id": "s2"}, "text": "SECRET-MESSAGE",
                    "paths": ["a.rs"]}}),
                serde_json::json!({"type": "message_acknowledged", "workspace_id": "work",
                    "message_id": "m1", "session_id": "s2", "via": "briefing", "at_ms": 9}),
                serde_json::json!({"type": "message_sent", "message": {"message_id": "m2",
                    "workspace_id": "work", "from": null, "to": {"kind": "everyone"},
                    "text": "SECRET-OWNER", "paths": []}}),
            ],
        );
        let rows = &page["events"];
        assert_eq!(
            (&rows[0]["session_id"], &rows[0]["message_id"]),
            (&serde_json::json!("s1"), &serde_json::json!("m1"))
        );
        assert_eq!(
            (
                &rows[1]["session_id"],
                &rows[1]["message_id"],
                &rows[1]["via"]
            ),
            (
                &serde_json::json!("s2"),
                &serde_json::json!("m1"),
                &serde_json::json!("briefing")
            )
        );
        assert_eq!(rows[2].get("session_id"), None);
        assert!(!page.to_string().contains("SECRET"), "{page}");
    }
}
