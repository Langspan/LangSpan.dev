//! Starting a coordinator on demand (issue #159). A hook or `langspan mcp`
//! that finds no coordinator for its state directory starts `langspan daemon`
//! detached in the background and goes on within its own budget.
//!
//! Exactly one coordinator per state directory: the daemon's own lock on
//! `daemon.lock` already makes a second one exit before it touches the
//! socket. This module also keeps concurrent callers from starting more than
//! one process: a caller starts one only while it holds `autostart.lock`,
//! after checking again under that lock, and records when it did. Another
//! caller waits for a start still under way, and within `RETRY_AFTER_MS` of one
//! that ended without becoming ready starts none, so a coordinator that
//! cannot start (a damaged store, a full disk) costs each hook a lock and a file read, not a process and a wait.

use crate::{
    fs::local,
    ipc::client::{held, inside_sandbox, open_lock},
    process::bounded::wait_for_deadline,
};
use std::{
    ffi::OsString,
    fs,
    io::{Read, Seek, Write},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

/// Turns the on-demand start off when set to `off`.
pub const ENV: &str = "LANGSPAN_AUTOSTART";
const LOCK: &str = "autostart.lock";
const REPLACES: &str = "LANGSPAN_REPLACES_AN_OLDER_BUILD";
const STARTED: &str = "coordinator_started_on_demand";
/// How long after a start that never became ready no caller starts another.
pub const RETRY_AFTER_MS: u64 = 30_000;
/// A log larger than this is moved to `daemon.log.1` before a start.
const LOG_LIMIT: u64 = 8 << 20;
/// The variables the started coordinator keeps from its caller's
/// environment. Everything else, such as a host's API keys, is dropped.
const KEPT_ENV: [&str; 19] = [
    "HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "PATH",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TMPDIR",
    "HOSTNAME",
    "SSH_AUTH_SOCK",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "DBUS_SESSION_BUS_ADDRESS",
    "LANGSPAN_STATE_DIR",
];
/// The variables `UserHome` reads to find directories in a home. An
/// explicit home ignores them, so a coordinator started for one gets none.
const HOME_OVERRIDES: [&str; 5] = [
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "LANGSPAN_STATE_DIR",
    "XDG_STATE_HOME",
    "XDG_CONFIG_HOME",
];

/// The environment the started coordinator gets from `vars`, its caller's:
/// the variables in `KEPT_ENV` and every `XDG_*` and `LC_*`. With
/// `home`, an explicit `--home`, `HOME` is that directory and the variables
/// in `HOME_OVERRIDES` are dropped, so the coordinator's
/// `UserHome::new(None)` finds the same directories as `UserHome::new(home)`.
/// A relative override in `hosts::HOST_DIRS` is made absolute against this
/// process's working directory, since the coordinator runs in `/`.
pub fn child_environment(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    home: Option<&Path>,
) -> Vec<(OsString, OsString)> {
    let mut kept: Vec<(OsString, OsString)> = vars
        .into_iter()
        .filter(|(name, _)| {
            name.to_str().is_some_and(|name| {
                (KEPT_ENV.contains(&name) || name.starts_with("XDG_") || name.starts_with("LC_"))
                    && !(home.is_some() && (name == "HOME" || HOME_OVERRIDES.contains(&name)))
            })
        })
        .map(|(name, value)| {
            let relative = !value.is_empty() && !Path::new(&value).is_absolute();
            if relative
                && crate::hosts::HOST_DIRS.iter().any(|dir| name == *dir)
                && let Ok(absolute) = std::path::absolute(&value)
            {
                return (name, absolute.into_os_string());
            }
            (name, value)
        })
        .collect();
    if let Some(home) = home {
        kept.push(("HOME".into(), home.as_os_str().to_owned()));
    }
    kept
}

const SETUP_ENVIRONMENT: &str = "setup-environment.json";

fn chosen_at_setup(name: &OsString) -> bool {
    name == "PATH" || crate::hosts::HOST_DIRS.iter().any(|dir| name == *dir)
}

pub(crate) fn was_set_up(state_dir: &Path) -> bool {
    state_dir.join(SETUP_ENVIRONMENT).exists()
}

pub(crate) fn remember_environment(
    state_dir: &Path,
    home: Option<&Path>,
) -> Result<(), crate::Error> {
    prepare_state_dir(state_dir)?;
    let mut chosen = std::collections::BTreeMap::new();
    for (name, value) in child_environment(std::env::vars_os(), home) {
        if let (true, Some(name), Some(value)) =
            (chosen_at_setup(&name), name.to_str(), value.to_str())
        {
            let value = match name {
                "PATH" => {
                    let absolute = value.split(':').filter(|dir| dir.starts_with('/'));
                    absolute.collect::<Vec<_>>().join(":")
                }
                _ => value.to_owned(),
            };
            chosen.insert(name.to_owned(), value);
        }
    }
    local::replace_private(state_dir, SETUP_ENVIRONMENT, &serde_json::to_vec(&chosen)?)
}

fn environment(directory: &Path, home: Option<&Path>) -> Vec<(OsString, OsString)> {
    let mut environment = child_environment(std::env::vars_os(), home);
    let chosen = local::read_private(&directory.join(SETUP_ENVIRONMENT), 64 << 10);
    let chosen = chosen.ok().flatten().and_then(|bytes| {
        serde_json::from_slice::<std::collections::BTreeMap<String, String>>(&bytes).ok()
    });
    if let Some(chosen) = chosen {
        environment.retain(|(name, _)| !chosen_at_setup(name));
        environment.extend(
            chosen
                .into_iter()
                .map(|(name, value)| (name.into(), value.into())),
        );
    }
    environment
}

/// What `ensure` found or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A coordinator accepts connections.
    Running,
    /// This call started one, with this process ID; `ready` says whether it
    /// accepted connections before the wait ended.
    Started { pid: u32, ready: bool },
    /// Not started: the reason.
    Skipped(&'static str),
    /// Starting failed: why.
    Failed(String),
}

impl Outcome {
    pub(crate) fn is_ready(&self) -> bool {
        matches!(
            self,
            Outcome::Running | Outcome::Started { ready: true, .. }
        )
    }

    /// One structured log line for stderr, or none when nothing happened.
    pub fn log_line(&self, state_dir: &Path) -> Option<serde_json::Value> {
        let line = match self {
            Outcome::Running | Outcome::Skipped("disabled") => return None,
            Outcome::Started { pid, ready } => serde_json::json!({
                "level": "info",
                "event": "coordinator_started",
                "pid": pid,
                "ready": ready,
                "state_dir": state_dir,
                "log": crate::ipc::client::log_path(state_dir),
            }),
            Outcome::Skipped(reason) => serde_json::json!({
                "level": "info",
                "event": "coordinator_not_started",
                "reason": reason,
                "state_dir": state_dir,
            }),
            Outcome::Failed(error) => serde_json::json!({
                "level": "error",
                "event": "coordinator_not_started",
                "reason": "failed",
                "message": error,
                "state_dir": state_dir,
            }),
        };
        Some(line)
    }
}

/// Whether `LANGSPAN_AUTOSTART` turns the on-demand start off.
pub fn disabled() -> bool {
    std::env::var_os(ENV).is_some_and(|value| value == "off")
}

/// Makes sure a coordinator runs for `state_dir`, starting one if none
/// accepts connections. Waits at most until `deadline`, and returns at once
/// when another caller holds the start lock past it. `executable` is the `langspan` binary to start; `home` is an
/// explicit `--home`, which the coordinator's host checks then read instead
/// of `HOME`.
pub fn ensure(
    state_dir: &Path,
    executable: &Path,
    home: Option<&Path>,
    deadline: Instant,
) -> Outcome {
    if crate::ipc::client::accepts(state_dir, probe_deadline(deadline)) {
        return Outcome::Running;
    }
    if let Some(why) = kept_from_starting(state_dir) {
        return Outcome::Skipped(why);
    }
    if Instant::now() >= deadline {
        return Outcome::Skipped("no_time_left");
    }
    match start(state_dir, executable, home, deadline) {
        Ok(outcome) => outcome,
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

/// Stops the coordinator for `state_dir`, for `uninstall` (issue #292):
/// while one holds `daemon.lock`, waits until `deadline` for it to answer,
/// asks it for its process id, sends that process SIGTERM, and waits for it
/// to free the lock. Returns false when none was running, or when the lock
/// came free before any signal; an error when one holds the lock but does
/// not answer in time.
pub fn stop(state_dir: &Path, deadline: Instant) -> Result<bool, crate::Error> {
    let mut stopped = false;
    loop {
        let ended = stop_if(state_dir, deadline, |_| true)?;
        stopped |= ended;
        if !ended && !is_a_start_under_way(state_dir) {
            break;
        }
        if Instant::now() >= deadline {
            return Err("another coordinator is starting; run this again".into());
        }
        wait_for_deadline(Instant::now() + Duration::from_millis(20));
    }
    if stopped {
        forget_the_last_start(state_dir);
    }
    Ok(stopped)
}

fn is_a_start_under_way(state_dir: &Path) -> bool {
    let last = fs::File::open(state_dir.join(LOCK)).and_then(|lock| LastStart::read(&lock));
    let pid = last
        .ok()
        .and_then(|last| last.pid.filter(|_| last.is_recent));
    pid.and_then(|pid| u32::try_from(pid).ok())
        .is_some_and(|pid| pid != 0 && !is_gone(pid))
}

fn is_gone(pid: u32) -> bool {
    let process = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw);
    process.is_none_or(|process| {
        rustix::process::test_kill_process(process) == Err(rustix::io::Errno::SRCH)
    })
}

fn is_older(protocol: u16) -> bool {
    protocol < crate::protocol::PROTOCOL_VERSION
}

pub(crate) fn take_or_replace(state_dir: &Path, lock: &fs::File) -> Result<(), crate::Error> {
    const AN_OLDER_ONE_ENDS_WITHIN: Duration = Duration::from_millis(RETRY_AFTER_MS - 5_000);
    if is_a_debug_build_in_the_persons_own(state_dir) {
        return Err("a debug build runs no coordinator here; give it a --state-dir".into());
    }
    let until = Instant::now() + AN_OLDER_ONE_ENDS_WITHIN;
    let may_replace = std::env::var_os(REPLACES).is_some();
    loop {
        let Err(taken) = take(lock, Instant::now() + Duration::from_millis(100)) else {
            return Ok(());
        };
        let soon = until.min(Instant::now() + Duration::from_secs(5));
        match may_replace.then(|| crate::ipc::client::who_answers(state_dir, soon)) {
            Some(Ok((protocol, ..))) if is_older(protocol) => {
                stop_if(state_dir, until, is_older)?;
            }
            Some(Err(_)) if Instant::now() < until => {}
            _ => {
                return Err(format!("another daemon may own this state directory: {taken}").into());
            }
        }
    }
}

/// Starts a coordinator that ends the older one by itself (`take_or_replace`).
/// `false`: it may start none here.
pub(crate) fn replace_an_older_build(
    state_dir: &Path,
    executable: &Path,
) -> Result<bool, crate::Error> {
    if kept_from_starting(state_dir).is_some() {
        return Ok(false);
    }
    let directory = fs::canonicalize(state_dir)?;
    let mut lock = local::private_file(&directory.join(LOCK), true)?;
    if lock.try_lock().is_ok() {
        let last = LastStart::read(&lock)?;
        let is_under_way = last.is_recent && last.is_of_this_protocol;
        if !is_under_way {
            spawn_daemon(&directory, executable, None, &mut lock, true)?;
        }
    }
    Ok(true)
}

pub(crate) fn is_a_debug_build_in_the_persons_own(state_dir: &Path) -> bool {
    let of_a_test = ["/tmp", "/private", "/var"];
    cfg!(debug_assertions)
        && state_dir.ends_with(".local/state/langspan")
        && !of_a_test.iter().any(|at| state_dir.starts_with(at))
}

fn kept_from_starting(state_dir: &Path) -> Option<&'static str> {
    if disabled() {
        Some("disabled")
    } else if is_a_debug_build_in_the_persons_own(state_dir) {
        Some("a_debug_build")
    } else {
        inside_sandbox().then_some("inside_a_sandbox")
    }
}

fn stop_if(
    state_dir: &Path,
    deadline: Instant,
    ends: impl Fn(u16) -> bool,
) -> Result<bool, crate::Error> {
    let Some(lock) = open_lock(state_dir)? else {
        return Ok(false);
    };
    let pid = loop {
        if !held(&lock)? {
            return Ok(false);
        }
        if crate::ipc::client::accepts(state_dir, probe_deadline(deadline))
            && let Ok((protocol, _, pid)) = crate::ipc::client::who_answers(state_dir, deadline)
        {
            if !ends(protocol) {
                return Ok(false);
            }
            break pid;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "a coordinator holds daemon.lock in {} but did not answer in time; stop it yourself and run this again",
                state_dir.display()
            )
            .into());
        }
        wait_for_deadline(Instant::now() + Duration::from_millis(20));
    };
    let own = first_before(deadline, || {
        crate::process::own_command_lines(Duration::from_secs(2))
    });
    let checked = check_that_it_is_a_daemon_of_this_user(own.as_deref(), pid, state_dir);
    if checked.is_err() && is_gone(pid) {
        return Ok(true);
    }
    checked?;
    stop_answered(&lock, pid, deadline)
}

fn stop_answered(lock: &fs::File, pid: u32, deadline: Instant) -> Result<bool, crate::Error> {
    // Checked again after the answer: a free lock means the coordinator
    // ended meanwhile, and the id may now name another process: send nothing.
    if !held(lock)? {
        return Ok(false);
    }
    terminate(pid)
        .map_err(|error| format!("cannot stop the coordinator, process {pid}: {error}"))?;
    wait_for_exit(lock, pid, deadline)?;
    Ok(true)
}

fn first_before<T>(deadline: Instant, mut ask: impl FnMut() -> Option<T>) -> Option<T> {
    loop {
        let answer = ask();
        if answer.is_some() || Instant::now() >= deadline {
            return answer;
        }
        wait_for_deadline(Instant::now() + Duration::from_millis(20));
    }
}

fn check_that_it_is_a_daemon_of_this_user(
    own: Option<&[(u32, u32, String)]>,
    pid: u32,
    state_dir: &Path,
) -> Result<(), crate::Error> {
    let place = state_dir.display();
    let Some(own) = own else {
        return Err(format!(
            "process {pid} answers as the coordinator of {place}, but the list of processes cannot be read to make sure; run this again, or stop it yourself"
        )
        .into());
    };
    let is_daemon =
        |args: &str| args.contains("langspan") && args.split(' ').any(|word| word == "daemon");
    if own
        .iter()
        .any(|(own, _, args)| *own == pid && is_daemon(args))
    {
        return Ok(());
    }
    Err(format!(
        "process {pid} answers as the coordinator of {place}, but is not a `langspan daemon` of yours; stop it yourself and run this again"
    )
    .into())
}

/// Stops process `pid` with SIGTERM.
fn terminate(pid: u32) -> std::io::Result<()> {
    let process = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .ok_or(std::io::ErrorKind::InvalidInput)?;
    match rustix::process::kill_process(process, rustix::process::Signal::TERM) {
        Err(rustix::io::Errno::SRCH) => Ok(()),
        sent => Ok(sent?),
    }
}

/// Waits until `deadline` for the coordinator, process `pid`, to end. It
/// holds `daemon.lock` until then; the next one may take the lock at once. A
/// connect that fails is no proof: one bounded by a past deadline fails too.
fn wait_for_exit(lock: &fs::File, pid: u32, deadline: Instant) -> Result<(), crate::Error> {
    loop {
        let soon = deadline.min(Instant::now() + Duration::from_millis(50));
        match take(lock, soon) {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::Error(error)) => {
                return Err(format!(
                    "cannot tell whether the coordinator, process {pid}, stopped: {error}"
                )
                .into());
            }
            Err(fs::TryLockError::WouldBlock) if is_gone(pid) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) if Instant::now() >= deadline => {
                return Err(format!(
                    "the coordinator, process {pid}, did not stop in time; run `kill {pid}` and run this again"
                )
                .into());
            }
            Err(fs::TryLockError::WouldBlock) => {}
        }
    }
}

pub(crate) fn take(lock: &fs::File, deadline: Instant) -> Result<(), fs::TryLockError> {
    const FOR_THOSE_WHO_ONLY_ASK: Duration = Duration::from_secs(5);
    loop {
        match lock.try_lock() {
            Err(fs::TryLockError::WouldBlock)
                if Instant::now() < deadline
                    || Instant::now() < deadline + FOR_THOSE_WHO_ONLY_ASK && only_asked(lock) =>
            {
                wait_for_deadline(Instant::now() + Duration::from_millis(20));
            }
            taken => return taken,
        }
    }
}

fn only_asked(lock: &fs::File) -> bool {
    lock.try_lock_shared().is_ok() && lock.unlock().is_ok()
}

pub(crate) fn forget_the_last_start(directory: &Path) {
    let _ = fs::File::options()
        .write(true)
        .truncate(true)
        .open(directory.join(LOCK));
}

/// A connect bounded to a small part of the caller's wait.
fn probe_deadline(deadline: Instant) -> Instant {
    deadline.min(Instant::now() + Duration::from_millis(100))
}

/// Only bash reads a descriptor of two digits here.
const WITHOUT_OTHER_FILES: &str = r#"for f in /dev/fd/*; do f=${f##*/}
case $f in [0-2] | *[!0-9]*) ;; ?) eval "exec $f>&-" ;; *) [ -z "$BASH_VERSION" ] || eval "exec $f>&-" ;; esac; done
"#;
#[cfg(target_os = "macos")]
const WITHOUT_THROTTLE: &str = r#"background=4
[ "$(/bin/ps -o pri= -p $$)" -gt $background ] || [ ! -x /usr/bin/perl ] ||
exec /usr/bin/perl -e 'my $PRIO_DARWIN_PROCESS = 4; setpriority($PRIO_DARWIN_PROCESS, 0, 0); exec @ARGV' /usr/sbin/taskpolicy -a "$0" "$@"
"#;
#[cfg(not(target_os = "macos"))]
const WITHOUT_THROTTLE: &str = "";

struct LastStart {
    is_recent: bool,
    pid: Option<i32>,
    is_of_this_protocol: bool,
}

impl LastStart {
    fn read(lock: &fs::File) -> std::io::Result<Self> {
        let now = crate::time::clock::now_ms();
        let mut recorded = String::new();
        lock.take(64).read_to_string(&mut recorded)?;
        let mut words = recorded.split(' ');
        let mut next = || words.next().unwrap_or_default();
        let (last, pid, protocol) = (next().parse::<u64>(), next(), next());
        Ok(Self {
            is_recent: last.is_ok_and(|last| last <= now && now - last < RETRY_AFTER_MS),
            pid: pid.parse().ok(),
            is_of_this_protocol: protocol == crate::protocol::PROTOCOL_VERSION.to_string(),
        })
    }
}

fn spawn_daemon(
    directory: &Path,
    executable: &Path,
    home: Option<&Path>,
    lock: &mut fs::File,
    replaces: bool,
) -> Result<u32, crate::Error> {
    lock.set_len(0)?;
    lock.rewind()?;
    lock.write_all(crate::time::clock::now_ms().to_string().as_bytes())?;
    let log = open_log(directory)?;
    let mut note = log.try_clone()?;
    let child = crate::process::group::GroupCommand::configured("/bin/sh".as_ref(), |command| {
        command
            .arg("-c")
            .arg([WITHOUT_OTHER_FILES, WITHOUT_THROTTLE, r#"exec "$0" "$@""#].concat())
            .arg(executable)
            .arg("daemon")
            .arg("--state-dir")
            .arg(directory)
            .env_clear()
            .envs(environment(directory, home))
            .envs(replaces.then_some((REPLACES, "1")))
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
    })
    .spawn_detached();
    let pid = child.as_ref().map_or(0, std::process::Child::id);
    let protocol = crate::protocol::PROTOCOL_VERSION;
    lock.write_all(format!(" {pid} {protocol}").as_bytes())?;
    let child = child.map_err(|error| format!("cannot start {}: {error}", executable.display()))?;
    // It may outlive this process, which then leaves it to init.
    let _ = std::thread::Builder::new().spawn(move || {
        let mut child = child;
        child.wait()
    });
    let _ = writeln!(
        note,
        "{}",
        serde_json::json!({"level":"info","event":STARTED,"pid":pid,"by":std::process::id()})
    );
    Ok(pid)
}

fn start(
    state_dir: &Path,
    executable: &Path,
    home: Option<&Path>,
    deadline: Instant,
) -> Result<Outcome, crate::Error> {
    local::check_socket_fits(state_dir)?;
    local::private_directory(state_dir)?;
    let directory = fs::canonicalize(state_dir)?;
    let mut lock = local::private_file(&directory.join(LOCK), true)?;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Ok(Outcome::Skipped("another_caller_starting"));
                }
                wait_for_deadline(Instant::now() + Duration::from_millis(5));
            }
            Err(fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    if crate::ipc::client::accepts(&directory, probe_deadline(deadline)) {
        return Ok(Outcome::Running);
    }
    let last = LastStart::read(&lock)?;
    let starting = last.pid.filter(|_| last.is_recent);
    let starting = starting.and_then(rustix::process::Pid::from_raw);
    loop {
        let under_way = starting.is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok());
        let coordinator = open_lock(&directory)?;
        if !under_way && !coordinator.as_ref().map_or(Ok(false), held)? {
            break;
        }
        if crate::ipc::client::accepts(&directory, probe_deadline(deadline)) {
            return Ok(Outcome::Running);
        }
        if Instant::now() >= deadline {
            return Ok(Outcome::Skipped("another_coordinator_holds_the_lock"));
        }
        wait_for_deadline(Instant::now() + Duration::from_millis(10));
    }
    if last.is_recent && last.is_of_this_protocol {
        return Ok(Outcome::Skipped("started_recently"));
    }
    let pid = spawn_daemon(&directory, executable, home, &mut lock, false)?;
    let ready = loop {
        if crate::ipc::client::accepts(&directory, probe_deadline(deadline)) {
            break true;
        }
        if Instant::now() >= deadline || is_gone(pid) {
            break false;
        }
        let next_probe = Instant::now() + Duration::from_millis(10);
        wait_for_deadline(next_probe.min(deadline));
    };
    Ok(Outcome::Started { pid, ready })
}

pub(crate) fn why_the_last_start_ended(directory: &Path) -> Option<String> {
    const LAST: u64 = 64 << 10;
    #[derive(serde::Deserialize)]
    struct Record {
        level: String,
        message: Option<String>,
        detail: Option<String>,
    }
    let mut log = fs::File::open(crate::ipc::client::log_path(directory)).ok()?;
    let from = log.metadata().ok()?.len().saturating_sub(LAST);
    log.seek(std::io::SeekFrom::Start(from)).ok()?;
    let mut text = Vec::new();
    log.take(LAST).read_to_end(&mut text).ok()?;
    let text = String::from_utf8_lossy(&text);
    let since_the_start = text
        .lines()
        .rev()
        .take_while(|line| !line.contains(STARTED));
    let mut records = since_the_start.filter_map(|line| serde_json::from_str::<Record>(line).ok());
    let error = records.find(|record| record.level == "error")?;
    error.message.or(error.detail)
}

/// `daemon.log` in `directory`, owner-only, opened to append. One that has
/// grown past `LOG_LIMIT` is moved aside first, so it stays bounded across
/// starts.
pub fn open_log(directory: &Path) -> Result<fs::File, crate::Error> {
    let path = crate::ipc::client::log_path(directory);
    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.len() > LOG_LIMIT) {
        fs::rename(&path, path.with_added_extension("1"))?;
    }
    local::open_to_append(&path)
}

/// Refuses a state directory too long for the coordinator's socket, before
/// anything is changed for it.
pub(crate) fn check_state_dir(state_dir: &Path) -> Result<(), crate::Error> {
    local::check_socket_fits(state_dir)
}

/// Creates `state_dir` owner-only if it is missing, and refuses one that is
/// not owner-only.
pub fn prepare_state_dir(state_dir: &Path) -> Result<(), crate::Error> {
    local::private_directory(state_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debug_build_starts_no_coordinator_in_the_persons_own_folder() {
        let own = Path::new("/nonexistent/person/.local/state/langspan");
        let program = Path::new("/usr/bin/false");
        let started = ensure(own, program, None, Instant::now() + Duration::from_secs(1));
        assert_eq!(started, Outcome::Skipped("a_debug_build"));
        let free = unnamed_lock();
        let typed = take_or_replace(own, &free).unwrap_err().to_string();
        assert!(typed.contains("debug build"), "{typed}");
    }

    fn unnamed_lock() -> fs::File {
        let path = std::env::temp_dir().join(format!("ls-lock-{:?}", Instant::now()));
        let lock = fs::File::create_new(&path).unwrap();
        fs::remove_file(path).unwrap();
        lock
    }

    #[test]
    fn released_lock_skips_signaling_the_answering_pid() {
        let lock = unnamed_lock();
        assert!(!stop_answered(&lock, 0, Instant::now()).unwrap());
    }

    #[test]
    fn a_process_that_is_gone_has_ended_although_the_next_one_holds_the_lock() {
        let mut gone = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        gone.wait().unwrap();
        terminate(gone.id()).unwrap();
        let path = std::env::temp_dir().join(format!("ls-next-{}", gone.id()));
        let of_the_next = fs::File::create_new(&path).unwrap();
        let ours = fs::File::open(&path).unwrap();
        fs::remove_file(path).unwrap();
        of_the_next.lock().unwrap();
        let soon = Instant::now() + Duration::from_millis(100);
        wait_for_exit(&ours, gone.id(), soon).unwrap();
    }

    #[test]
    fn a_process_list_that_comes_late_is_waited_for() {
        let mut asked = 0;
        let mut late = || {
            asked += 1;
            (asked == 3).then_some("the list")
        };
        let soon = Instant::now() + Duration::from_secs(10);
        assert_eq!(first_before(soon, &mut late), Some("the list"));
        assert_eq!(first_before(Instant::now(), late), None);
    }

    #[test]
    fn an_unreadable_process_list_is_not_called_a_foreign_process() {
        let of = |own| check_that_it_is_a_daemon_of_this_user(own, 7, Path::new("/state"));
        assert!(of(None).unwrap_err().to_string().contains("cannot be read"));
        let daemon = [(7, 1, "/bin/langspan daemon --state-dir /state".to_owned())];
        assert!(of(Some(&daemon)).is_ok());
        let other = [
            (7, 1, "/bin/other work".to_owned()),
            (8, 1, "langspan daemon".into()),
        ];
        let why = of(Some(&other)).unwrap_err().to_string();
        assert!(why.contains("is not a `langspan"), "{why}");
    }

    fn caller() -> Vec<(OsString, OsString)> {
        [
            ("HOME", "/home/u"),
            ("PATH", "/home/u/.cargo/bin:/usr/bin"),
            ("CLAUDE_CONFIG_DIR", "/cfg/claude"),
            ("CODEX_HOME", "/cfg/codex"),
            ("XDG_STATE_HOME", "/home/u/state"),
            ("XDG_RUNTIME_DIR", "/run/user/1"),
            ("ANTHROPIC_API_KEY", "secret"),
            ("OPENAI_API_KEY", "secret"),
        ]
        .into_iter()
        .map(|(name, value)| (name.into(), value.into()))
        .collect()
    }

    fn value<'a>(env: &'a [(OsString, OsString)], name: &str) -> Option<&'a str> {
        env.iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.to_str())
    }

    /// Issue #292: a coordinator that outlives the wait, here one that still
    /// holds `daemon.lock`, is reported as not stopped; a wait whose
    /// deadline passed before it started reports the same, never success.
    /// A free lock means it stopped.
    #[test]
    fn the_wait_for_the_coordinator_to_stop_ends_in_an_error_at_its_deadline() {
        let directory = std::env::temp_dir().join(format!("ls-stop-wait-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("daemon.lock");
        let held = local::private_file(&path, true).unwrap();
        held.try_lock().unwrap();
        let waiting = local::private_file(&path, true).unwrap();
        let alive = std::process::id();
        let start = Instant::now();
        for deadline in [start + Duration::from_millis(300), start] {
            let error = wait_for_exit(&waiting, alive, deadline)
                .unwrap_err()
                .to_string();
            assert!(error.contains("did not stop in time"), "{error}");
            assert!(error.contains(&format!("kill {alive}")), "{error}");
        }
        assert!(start.elapsed() >= Duration::from_millis(300));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                wait_for_deadline(Instant::now() + Duration::from_millis(50));
                held.unlock().unwrap();
            });
            take(&waiting, Instant::now() + Duration::from_secs(10)).unwrap();
        });
        waiting.unlock().unwrap();
        wait_for_exit(&waiting, alive, start).unwrap();
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn the_coordinator_keeps_host_configuration_directories_and_drops_keys() {
        let env = child_environment(caller(), None);
        assert_eq!(value(&env, "HOME"), Some("/home/u"));
        for (name, dir) in [
            ("CLAUDE_CONFIG_DIR", "/cfg/claude"),
            ("CODEX_HOME", "/cfg/codex"),
        ] {
            assert_eq!(value(&env, name), Some(dir), "{name}");
        }
        assert_eq!(value(&env, "XDG_STATE_HOME"), Some("/home/u/state"));
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), None);
        assert_eq!(value(&env, "OPENAI_API_KEY"), None);
    }

    #[test]
    fn a_relative_host_directory_resolves_against_the_callers_directory() {
        let mut vars = caller();
        vars.retain(|(name, _)| name != "CODEX_HOME" && name != "CLAUDE_CONFIG_DIR");
        vars.push(("CODEX_HOME".into(), "./config/codex".into()));
        vars.push(("CLAUDE_CONFIG_DIR".into(), "".into()));
        let env = child_environment(vars, None);
        let expected = std::path::absolute("./config/codex").unwrap();
        assert!(expected.is_absolute());
        assert_eq!(value(&env, "CODEX_HOME"), expected.to_str());
        assert_eq!(value(&env, "CLAUDE_CONFIG_DIR"), Some(""));
    }

    #[test]
    fn an_explicit_home_replaces_home_and_drops_its_overrides() {
        let env = child_environment(caller(), Some(Path::new("/spare")));
        assert_eq!(value(&env, "HOME"), Some("/spare"));
        assert_eq!(env.iter().filter(|(key, _)| key == "HOME").count(), 1);
        for name in HOME_OVERRIDES {
            assert_eq!(value(&env, name), None, "{name}");
        }
        assert_eq!(value(&env, "PATH"), Some("/home/u/.cargo/bin:/usr/bin"));
        assert_eq!(value(&env, "XDG_RUNTIME_DIR"), Some("/run/user/1"));
        assert_eq!(value(&env, "ANTHROPIC_API_KEY"), None);
    }
}
