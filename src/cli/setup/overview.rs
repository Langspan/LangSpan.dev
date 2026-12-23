//! Bare `langspan`: a short status once a tool is connected, else what
//! `langspan setup` would do. It asks nothing and changes no file.
use super::UserHome;
use crate::install::{self, Vendor, grok, user_install::detect};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn overview(home_option: Option<&String>) -> Result<u8, crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    let (connected, missing) = tools(&home, &state);
    #[cfg(unix)]
    let activity = activity(&state, |state| {
        Some(crate::cli::swarm_workspace(state).ok()?.workspace_id)
    })
    .unwrap_or_default();
    #[cfg(not(unix))]
    let activity: Vec<String> = Vec::new();
    if connected.is_empty() && activity.is_empty() {
        return plan(&home, &missing);
    }
    super::start_for(Some(&home), &state, Instant::now() + Duration::from_secs(5));
    let started = Instant::now();
    let root = std::env::current_dir().ok();
    let status = crate::person::status_line::run_for_output(
        &state,
        root,
        Duration::from_secs(1),
        started,
        false,
    );
    let mut lines = Vec::new();
    if matches!(status, crate::person::status_line::Answer::Unavailable) {
        lines.push(
            "LangSpan's coordinator did not answer. Run `langspan doctor` to see why.".to_owned(),
        );
    } else {
        lines.push(status.text().to_string());
        lines.extend(activity);
    }
    if !connected.is_empty() {
        lines.push(format!("Connected: {}", connected.join(", ")));
    }
    if !missing.is_empty() {
        lines.push(format!(
            "Not connected: {}. Run `langspan setup`.",
            missing.join(", ")
        ));
    }
    lines.push(
        "\nlangspan status      Sessions, tasks and open edits
langspan watch       What happens, as it happens
langspan today       What LangSpan did today
langspan swarm start --lead claude-code --with codex --goal TEXT
langspan --help      Every command\n"
            .to_owned(),
    );
    print(&mut std::io::stdout(), &lines.join("\n")).map(|_| 0)
}

/// Whether `text` was read. A reader that has gone is not an error.
fn print(out: &mut impl Write, text: &str) -> Result<bool, crate::Error> {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Ok(true),
        Err(error)
            if error.kind() == std::io::ErrorKind::BrokenPipe
                || error.raw_os_error() == Some(HUNG_UP) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

/// EIO: what a write to a terminal that has closed returns.
const HUNG_UP: i32 = 5;

/// What `langspan setup` would do, or why it cannot. A reader that has gone
/// ends it quietly.
fn plan(home: &UserHome, found: &[String]) -> Result<u8, crate::Error> {
    let mut head =
        "LangSpan is not set up yet. This is what `langspan setup` would do:\n\n".to_owned();
    if !found.is_empty() {
        head.push_str(&format!("Found: {}\n", found.join(", ")));
    }
    if !print(&mut std::io::stdout(), &head)? {
        return Ok(0);
    }
    super::preview(home).or_else(|error| {
        println!("`langspan setup` would stop here: {error}");
        Ok(0)
    })
}

/// The tools on this computer that report to this coordinator, and those
/// that do not yet.
fn tools(home: &UserHome, state: &Path) -> (Vec<String>, Vec<String>) {
    let (mut connected, mut missing) = (Vec::new(), Vec::new());
    for vendor in Vendor::ALL {
        let report = detect::inspect(vendor, home, state);
        let current = report.user_install == detect::UserInstall::Current
            || (vendor == Vendor::ClaudeCode && claude_plugin_enabled(home));
        let name = crate::hosts::display_name(report.name);
        if current {
            connected.push(name);
        } else if report.present == Some(true) {
            missing.push(name);
        }
    }
    if let Some(dir) = home.detected_grok_home() {
        let list = if grok_connected(&dir, state) {
            &mut connected
        } else {
            &mut missing
        };
        list.push(crate::hosts::display_name(crate::hosts::vendor::GROK_BUILD));
    }
    (connected, missing)
}

fn claude_plugin_enabled(home: &UserHome) -> bool {
    install::read(&home.files(Vendor::ClaudeCode).hooks)
        .ok()
        .flatten()
        .is_some_and(|settings| crate::swarm::launch::plugin_enabled(&[&settings]))
}

fn grok_connected(dir: &Path, state_dir: &Path) -> bool {
    let Ok(Some(settings)) = install::read(&grok::hooks_path(dir)) else {
        return false;
    };
    let ours = |entry: &serde_json::Value| {
        grok::registration(entry).is_some_and(|hook| {
            install::same_directory(&hook.state_dir, state_dir) && hook.executable.is_file()
        })
    };
    install::missing_events(Vendor::ClaudeCode, &settings, ours)
        .into_iter()
        .all(|event| !grok::supports_event(event))
}

/// One line for each swarm this workspace can return to, then the recent
/// refusals.
#[cfg(unix)]
fn activity(
    state: &Path,
    workspace: impl FnOnce(&Path) -> Option<String> + Send + 'static,
) -> Option<Vec<String>> {
    within(state, |state| {
        let workspace = workspace(state)?;
        let runs = crate::swarm::review_runs(state, &workspace).ok()?;
        let dashboard = crate::cli::swarm_view::dashboard(state).ok()?;
        let line = |id: String| {
            let view = (dashboard.swarms.iter()).find(|v| v.swarm.swarm_id == id);
            let said = match view {
                Some(view) if view.swarm.ended.is_some() => {
                    "The run ended; its panes are open for review.".to_owned()
                }
                Some(view) => crate::cli::swarm_view::flag(view).map_or_else(
                    || "No agent is waiting on you.".into(),
                    |said| format!("⚑ {said}."),
                ),
                None => "Running.".into(),
            };
            format!("Swarm {id}: {said} Go there: langspan swarm attach {id}")
        };
        let mut lines: Vec<String> = runs.into_iter().map(line).collect();
        lines.extend(crate::cli::swarm_view::held(
            &dashboard,
            Some(&workspace),
            None,
        ));
        Some(lines)
    })
}

#[cfg(unix)]
fn within<T: Send + 'static>(
    state: &Path,
    lookup: impl FnOnce(&Path) -> Option<T> + Send + 'static,
) -> Option<T> {
    let asked = crate::protocol::Request::new("read", langspan_core::Command::Version);
    let deadline = Instant::now() + Duration::from_millis(300);
    crate::ipc::client::call_until(state, &asked, deadline).ok()?;
    let (sent, answer) = std::sync::mpsc::channel();
    let state = state.to_owned();
    std::thread::spawn(move || {
        let _ = sent.send(lookup(&state));
    });
    answer
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()
        .flatten()
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{BufRead, BufReader, Error, ErrorKind, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    struct Gone(fn() -> Error);

    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err((self.0)())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_reader_that_has_gone_ends_the_status_quietly() {
        for gone in [(|| ErrorKind::BrokenPipe.into()) as fn() -> Error, || {
            Error::from_raw_os_error(super::HUNG_UP)
        }] {
            assert!(!super::print(&mut Gone(gone), "status").unwrap());
        }
        let full = &mut Gone(|| ErrorKind::StorageFull.into());
        assert!(super::print(full, "status").is_err());
        assert!(super::print(&mut Vec::new(), "status").unwrap());
    }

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
        let runs = super::activity(&dir, |_| Some("workspace".to_owned()));
        let took = started.elapsed();
        std::thread::sleep(Duration::from_millis(50));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(runs, None);
        assert!(took < Duration::from_secs(1), "took {took:?}");
        assert_eq!(*heard.lock().unwrap(), ["version", "dashboard"]);
    }
}
