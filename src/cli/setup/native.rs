use super::UserHome;
use crate::cli::setup::inline;
use std::path::PathBuf;

pub fn open_workspace(home_option: Option<&String>) -> Result<u8, crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    if cfg!(unix)
        && let Some((workspace, runs)) = swarms_to_return_to(&state)
        && !runs.is_empty()
    {
        let labels: Vec<_> = runs
            .iter()
            .map(|id| format!("Return to swarm {id}"))
            .collect();
        let choices: Vec<_> = labels
            .iter()
            .map(String::as_str)
            .chain(["Open LangSpan"])
            .collect();
        match inline::choice("This workspace", &choices)? {
            Some(i) if let Some(id) = runs.get(i) => {
                if let Some(command) = crate::swarm::return_to_swarm(&state, &workspace, Some(id))?
                {
                    println!("{command}");
                }
                return Ok(0);
            }
            None => return Ok(0),
            _ => {}
        }
    }
    crate::cli::setup::front::open(&home, &state)
}

fn swarms_to_return_to(state: &std::path::Path) -> Option<(String, Vec<String>)> {
    returns(state, |state| {
        Some(crate::cli::swarm_workspace(state).ok()?.workspace_id)
    })
}

fn returns(
    state: &std::path::Path,
    workspace: impl FnOnce(&std::path::Path) -> Option<String> + Send + 'static,
) -> Option<(String, Vec<String>)> {
    within(state, |state| {
        let workspace = workspace(state)?;
        let runs = crate::swarm::review_runs(state, &workspace).ok()?;
        Some((workspace, runs))
    })
}

fn within<T: Send + 'static>(
    state: &std::path::Path,
    lookup: impl FnOnce(&std::path::Path) -> Option<T> + Send + 'static,
) -> Option<T> {
    let asked = crate::protocol::Request::new("read", langspan_core::Command::Version);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    crate::ipc::client::call_until(state, &asked, deadline).ok()?;
    let (sent, answer) = std::sync::mpsc::channel();
    let state = state.to_owned();
    std::thread::spawn(move || {
        let _ = sent.send(lookup(&state));
    });
    answer
        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        .ok()
        .flatten()
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    #[test]
    fn a_coordinator_that_answers_version_then_stalls_on_the_dashboard_is_left_after_its_budget() {
        let dir = std::env::temp_dir().join(format!("ls-stall-dash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let listener = std::os::unix::net::UnixListener::bind(dir.join("daemon.sock")).unwrap();
        std::fs::set_permissions(
            dir.join("daemon.sock"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let heard: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let ops = std::sync::Arc::clone(&heard);
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for (n, stream) in listener.incoming().flatten().enumerate() {
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                let op = line
                    .split("\"op\":\"")
                    .nth(1)
                    .and_then(|s| s.split('"').next());
                ops.lock().unwrap().push(op.unwrap_or_default().to_owned());
                if n == 0 {
                    let reply = serde_json::json!({"version": crate::protocol::PROTOCOL_VERSION,
                        "request_id": request["request_id"], "replayed": false,
                        "generation": 1, "lease_valid": null,
                        "outcome": {"type": "version", "version": "0.0.0", "pid": 1}});
                    writeln!(&stream, "{reply}").unwrap();
                }
                held.push(stream);
            }
        });
        let started = Instant::now();
        let runs = super::returns(&dir, |_| Some("workspace".to_owned()));
        let took = started.elapsed();
        std::thread::sleep(Duration::from_millis(50));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(runs, None);
        assert!(took < Duration::from_secs(1), "took {took:?}");
        assert_eq!(*heard.lock().unwrap(), ["version", "dashboard"]);
    }
}
