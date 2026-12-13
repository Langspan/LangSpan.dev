use langspan::ipc::client;
use langspan_core::{Lease, LeaseStatus, State};
use serde::Serialize;
use serde_json::json;
use std::path::Path;

pub(super) fn run(
    state_dir: &Path,
    words: &[&str],
    no_command: bool,
    options: &mut std::collections::BTreeMap<String, String>,
    json: bool,
) -> Result<Option<u8>, langspan::Error> {
    use langspan::cli::options::no_unused_options;

    let code = match words {
        ["gate", "status", rev @ ..] if rev.len() <= 1 && no_command => {
            let root = crate::local::root_dir(options)?;
            no_unused_options(options)?;
            gate(
                state_dir,
                &root,
                rev.first().copied().unwrap_or("HEAD"),
                json,
            )?
        }
        ["release", paths @ ..] if !paths.is_empty() => {
            let session = options
                .remove("--session")
                .ok_or("release requires --session ID")?;
            no_unused_options(options)?;
            release(state_dir, &session, paths, json)?
        }
        ["session", "list"] | ["session", "show", _] => {
            no_unused_options(options)?;
            sessions(state_dir, words.get(2).copied(), json)?
        }
        _ => return Ok(None),
    };
    Ok(Some(code))
}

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

#[derive(Serialize)]
struct SessionDetail<'a> {
    #[serde(flatten)]
    row: SessionRow<'a>,
    intent_summary: Option<&'a str>,
    leases: Vec<serde_json::Value>,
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
        live_lease_count: live(state, &s.session_id).count(),
    }
}

fn sessions(state_dir: &Path, id: Option<&str>, json: bool) -> Result<u8, langspan::Error> {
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
            let leases = live(&state, id)
                .map(|lease| {
                    json!({
                        "lease_id": lease.lease_id,
                        "paths": lease.paths,
                        "expires_at_ms": lease.expires_at_ms,
                    })
                })
                .collect();
            let detail = SessionDetail {
                row,
                intent_summary: summary,
                leases,
            };
            println!("{}", serde_json::to_value(detail)?);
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

fn release(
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

fn gate(state_dir: &Path, dir: &Path, rev: &str, json: bool) -> Result<u8, langspan::Error> {
    use langspan::protocol::Request;
    use langspan_core::{CheckResult, Command, Outcome};
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(5);
    let root = langspan::git::identity(dir, deadline)?.root;
    let resolve = |object: &str, kind: &str| -> Result<String, langspan::Error> {
        let spec = format!("{object}^{{{kind}}}");
        let bytes = langspan::git::output(
            &root,
            &["rev-parse", "--verify", "--end-of-options", &spec],
            deadline,
            128,
        )
        .map_err(|e| format!("cannot resolve {object:?} to a {kind}: {e}"))?;
        Ok(std::str::from_utf8(&bytes)?.trim().to_owned())
    };
    let oid = resolve(rev, "commit")?;
    let tree_oid = resolve(&oid, "tree")?;
    let given = dir.to_string_lossy();
    let path = Path::new(given.as_ref());
    let resolved = (given.len() <= 4096)
        .then(|| std::fs::canonicalize(path).or_else(|_| std::path::absolute(path)))
        .and_then(Result::ok);
    let command = Command::StatusLine {
        root: resolved.map_or_else(|| given.into_owned(), |path| path.to_string_lossy().into()),
        from_ms: 0,
    };
    let request = Request::new("read", command);
    let Ok(Outcome::StatusLine { line }) =
        client::call_until(state_dir, &request, deadline).map(|response| response.outcome)
    else {
        return Err("cannot read workspace from coordinator".into());
    };
    let workspace_id = line
        .workspace_id
        .unwrap_or_else(|| langspan::hook::user_workspace_id(&root));
    let command = Command::CheckStatus {
        workspace_id,
        tree_oid: Some(tree_oid.clone()),
    };
    let Outcome::Checks { checks } = langspan::cli::ask(state_dir, "read".into(), command)? else {
        return Err("unexpected reply to check status".into());
    };
    let mut verdict = "none";
    let mut receipts = Vec::new();
    for record in checks
        .into_iter()
        .map(|c| c.record)
        .filter(|r| r.tree_oid == tree_oid)
    {
        let result = match record.result {
            CheckResult::Passed {} => {
                if verdict != "fail" {
                    verdict = "pass";
                }
                "pass"
            }
            CheckResult::Failed { .. } => {
                verdict = "fail";
                "fail"
            }
            CheckResult::Inconclusive {} => "inconclusive",
        };
        if !json {
            println!(
                "{} {} {} {}",
                record.name, result, record.recorded_ms, record.command
            );
        }
        receipts.push(json!({"name":record.name, "result":result, "recorded_ms":record.recorded_ms, "command":record.command}));
    }
    if json {
        println!(
            "{}",
            json!({"oid":oid, "tree_oid":tree_oid, "receipts":receipts,"verdict":verdict})
        );
    } else {
        println!("verdict {verdict}");
    }
    Ok(0)
}
