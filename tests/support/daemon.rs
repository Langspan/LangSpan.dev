use std::io::Write;

use super::{process::Owned, scratch::socket_fits, waits::wait_for};

/// Sets `"owner_grants"` to `on` in `state_dir/config.json`, keeping its
/// other keys, as the owner does around an owner-grant command (issue #335).
/// The coordinator reads it again for each one, so this works while it runs.
pub fn owner_grants(state_dir: &std::path::Path, on: bool) {
    let path = state_dir.join("config.json");
    let mut config = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap(),
        Err(_) => serde_json::json!({}),
    };
    config["owner_grants"] = serde_json::Value::Bool(on);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&path)
        .unwrap()
        .write_all(config.to_string().as_bytes())
        .unwrap();
}

/// How long a test waits for a coordinator it started to answer, at most
/// (issue #887): a guard against a hang, not a margin. On a machine busy
/// with other builds a start can take far longer than any fixed margin, and
/// how long it takes is not what any test checks.
pub const DAEMON_START_HANG: std::time::Duration = std::time::Duration::from_secs(150);

/// Waits for the coordinator at `state_dir` to answer a status request, up
/// to `DAEMON_START_HANG`. A socket file alone isn't enough: a killed
/// coordinator leaves one behind. With the process at hand, use
/// [`daemon_started`], which also fails at once if it exits.
#[track_caller]
pub fn daemon_ready(state_dir: &std::path::Path) {
    socket_fits(state_dir);
    let status = langspan::protocol::Request::new("read", langspan_core::Command::Status);
    wait_for(
        &format!("the coordinator at {} to answer", state_dir.display()),
        DAEMON_START_HANG,
        || {
            langspan::ipc::client::call(state_dir, &status)
                .map(drop)
                .map_err(|error| error.to_string())
        },
    );
}

/// Starts `langspan daemon` for `state_dir` with autostart off and its
/// output discarded, and returns it once it answers a status request. It is
/// killed when dropped.
#[track_caller]
pub fn coordinator(state_dir: &std::path::Path) -> Owned {
    coordinator_with(state_dir, &[])
}

/// As [`coordinator`], with `env` added to its environment.
#[track_caller]
pub fn coordinator_with(state_dir: &std::path::Path, env: &[(&str, &str)]) -> Owned {
    let mut daemon = coordinator_not_awaited(state_dir, env);
    daemon_started(state_dir, &mut daemon);
    daemon
}

#[track_caller]
pub fn coordinator_not_awaited(state_dir: &std::path::Path, env: &[(&str, &str)]) -> Owned {
    socket_fits(state_dir);
    Owned::spawn(
        super::exec::gate_command()
            .env("LANGSPAN_AUTOSTART", "off")
            .envs(env.iter().copied())
            .args(["daemon", "--state-dir"])
            .arg(state_dir)
            .stdout(std::process::Stdio::null())
            .stderr(daemon_log(state_dir)),
    )
}

#[cfg(unix)]
pub fn held_daemon_lock(state_dir: &std::path::Path) -> std::fs::File {
    let path = state_dir.join("daemon.lock");
    let lock = std::fs::File::create(&path).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    std::fs::set_permissions(&path, mode).unwrap();
    lock.try_lock().unwrap();
    lock
}

pub fn daemon_log(state_dir: &std::path::Path) -> std::fs::File {
    std::fs::File::create(daemon_stderr(state_dir)).unwrap()
}

fn daemon_stderr(state_dir: &std::path::Path) -> std::path::PathBuf {
    let mut path = state_dir.as_os_str().to_owned();
    path.push(".stderr");
    path.into()
}

/// Waits for the coordinator `daemon` started at `state_dir` to answer a
/// status request, for as long as its process runs (issue #887): on a
/// machine busy with other builds its start can take well over any fixed
/// margin, and how long it takes is not what any test checks. It fails at
/// once if the process exits, and after `DAEMON_START_HANG` if it never
/// answers.
#[track_caller]
pub fn daemon_started(state_dir: &std::path::Path, daemon: &mut Owned) {
    socket_fits(state_dir);
    let status = langspan::protocol::Request::new("read", langspan_core::Command::Status);
    wait_for(
        &format!("the coordinator at {} to answer", state_dir.display()),
        DAEMON_START_HANG,
        || {
            if let Ok(Some(exit)) = daemon.child().try_wait() {
                panic!(
                    "the coordinator at {} exited before it answered: {exit}\n{}",
                    state_dir.display(),
                    std::fs::read_to_string(daemon_stderr(state_dir))
                        .unwrap_or_else(|error| format!("its output was not kept: {error}"))
                );
            }
            langspan::ipc::client::call(state_dir, &status)
                .map(drop)
                .map_err(|error| error.to_string())
        },
    );
    let _ = std::fs::remove_file(daemon_stderr(state_dir));
}

/// Waits up to 30 s for the coordinator at `state_dir` to record an event
/// that `matches`, and returns it.
#[track_caller]
pub fn event_recorded(
    state_dir: &std::path::Path,
    what: &str,
    mut matches: impl FnMut(&langspan_core::Event) -> bool,
) -> langspan_core::RecordedEvent {
    let mut after = 0;
    wait_for(
        &format!("the event {what}"),
        std::time::Duration::from_secs(30),
        || {
            let page = langspan::protocol::Request::new(
                "events",
                langspan_core::Command::Events { after, limit: 1000 },
            );
            let events = match langspan::ipc::client::call(state_dir, &page)
                .map_err(|error| error.to_string())?
                .outcome
            {
                langspan_core::Outcome::Events { events } => events,
                other => return Err(format!("{other:?}")),
            };
            after = events.last().map_or(after, |event| event.seq);
            events
                .into_iter()
                .find(|recorded| matches(&recorded.event))
                .ok_or_else(|| format!("no such event up to sequence {after}"))
        },
    )
}

/// The files and branches seen to change after event `after`, and the last
/// complete scan.
pub fn scanned(
    database: &std::path::Path,
    workspace: &str,
    after: u64,
) -> (
    Vec<langspan_core::RecordedEvent>,
    Option<langspan::git::observer::Snapshot>,
) {
    let connection = rusqlite::Connection::open(database).unwrap();
    connection
        .busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    let rows = |sql: &str, bound: &[&dyn rusqlite::ToSql]| -> Vec<(i64, String)> {
        let mut statement = connection.prepare(sql).unwrap();
        let rows = statement.query_map(bound, |row| Ok((row.get(0)?, row.get(1)?)));
        rows.unwrap().map(Result::unwrap).collect()
    };
    let after = i64::try_from(after).unwrap();
    let seen = "SELECT seq, event_json FROM events WHERE seq > ?1
        AND json_extract(event_json, '$.type') IN ('disk_observed', 'branch_observed')
        AND json_extract(event_json, '$.observation.workspace_id') = ?2 ORDER BY seq";
    let events = rows(seen, &[&after, &workspace])
        .into_iter()
        .map(|(seq, event)| langspan_core::RecordedEvent {
            seq: u64::try_from(seq).unwrap(),
            event: serde_json::from_str(&event).unwrap(),
        })
        .collect();
    let scans = "SELECT rowid, snapshot_json FROM git_snapshots
        WHERE workspace_id = ?1 OR workspace_id LIKE ?1 || '/%' ORDER BY workspace_id";
    let mut stored = rows(scans, &[&workspace]).into_iter().map(|(_, json)| json);
    let scan = stored.next().map(|row| {
        let mut scan: langspan::git::observer::Snapshot = serde_json::from_str(&row).unwrap();
        for part in stored {
            let files: std::collections::BTreeMap<String, _> = serde_json::from_str(&part).unwrap();
            scan.coverage.omitted -= files.len() as u64;
            scan.files.extend(files);
        }
        scan
    });
    (events, scan)
}
