//! The wake worker ([ADR 0049](../../docs/adr/0049-wake-an-agent-for-an-untaken-message.md)).
//!
//! The state owner decides which wake is due (`langspan_core::due_wake`) and
//! hands it here. The worker makes the wake's own Git worktree, starts the
//! host headless in it with the fixed prompt and nothing else on its command
//! line, watches it to its end or its time budget, and reports each step to
//! the state owner as `observe_wake`. One wake runs at a time. Its process
//! group is counted with the automatic checks' runs, so the daemon neither
//! stops for idleness while it runs nor exits leaving it behind.

use super::unix::{Job, ask, now_ms};
use crate::auto_check::Runs;
use langspan_core::{
    Command, DueWake, Outcome, State, WakeFailure, WakeResult, WakeStep, due_wake,
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// How often the state owner looks for a due wake (ADR 0049), in the
/// wake's seconds.
const EVERY_S: u64 = 15;
/// A started host that no session has named by then is stopped.
const SESSION_WITHIN_S: u64 = 120;
/// How long a stopped host has between `SIGTERM` and `SIGKILL`.
const KILL_AFTER_S: u64 = 10;
/// How often the worker looks at a running host.
const POLL: Duration = Duration::from_millis(100);
/// The bound on `git worktree add`.
const WORKTREE_WITHIN: Duration = Duration::from_secs(30);
/// The run ID the wake's process group is counted under in [`Runs`], apart
/// from the automatic checks' own, which count up from zero.
const RUN: u64 = u64::MAX;

/// One due wake, as the state owner hands it to the worker.
pub(super) struct Start {
    due: DueWake,
    wake_id: String,
    root: PathBuf,
}

/// The state owner's side: when to look for a due wake, and whether the
/// worker is free to take one.
pub(super) struct Wakes {
    sender: mpsc::SyncSender<Start>,
    busy: Arc<AtomicBool>,
    next: Instant,
    second: Duration,
}

/// How long a wake's second lasts: one second, or for tests in a debug
/// build `LANGSPAN_TEST_WAKE_SECOND_MS` (1 to 1000) milliseconds, so a test
/// of the 60-second minimum wait does not take a minute. A release build
/// never reads the variable.
fn second() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("LANGSPAN_TEST_WAKE_SECOND_MS")
        .ok()
        .and_then(|ms| ms.parse::<u64>().ok())
        .filter(|ms| (1..=1000).contains(ms))
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(1)
}

/// Starts the worker thread; the owner calls [`Wakes::tick`] each pass.
pub(super) fn start(
    jobs: mpsc::SyncSender<Job>,
    state_dir: PathBuf,
    runs: Runs,
) -> std::io::Result<Wakes> {
    let (sender, receiver) = mpsc::sync_channel::<Start>(1);
    let busy = Arc::new(AtomicBool::new(false));
    let second = second();
    {
        let busy = busy.clone();
        std::thread::Builder::new()
            .name("langspan-wake".into())
            .spawn(move || {
                super::remote_worker::panic_in_thread_for_test();
                for start in receiver {
                    run(&jobs, &state_dir, &runs, &start, second);
                    busy.store(false, Ordering::SeqCst);
                }
            })?;
    }
    Ok(Wakes {
        sender,
        busy,
        next: Instant::now(),
        second,
    })
}

impl Wakes {
    /// Hands the worker the wake due now, if it is free and one is.
    pub(super) fn tick(&mut self, state: &State) {
        if Instant::now() < self.next || self.busy.load(Ordering::SeqCst) {
            return;
        }
        self.next = Instant::now() + self.second * EVERY_S as u32;
        let ms_per_s = self.second.as_millis() as u64;
        let Some(due) = due_wake(state, now_ms(), ms_per_s) else {
            return;
        };
        let Some(root) = state.workspaces.get(&due.workspace_id) else {
            return;
        };
        let start = Start {
            wake_id: format!("wake-{}-{}", state.generation, now_ms()),
            root: PathBuf::from(&root.root),
            due,
        };
        self.busy.store(true, Ordering::SeqCst);
        if self.sender.try_send(start).is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
    }
}

/// Records the wakes an earlier coordinator run left open as interrupted:
/// this run started none of them, so none is still watched.
pub(super) fn record_interrupted(store: &mut crate::store::Store) {
    let generation = store.state().generation;
    for (index, command) in interrupted(store.state()).into_iter().enumerate() {
        let id = format!("wake-interrupted-{generation}-{index}");
        if let Err(error) = store.execute(&id, &command, &command, now_ms()) {
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"wake_not_recorded","detail":error.to_string()})
            );
        }
    }
}

fn interrupted(state: &State) -> Vec<Command> {
    state
        .wakes()
        .iter()
        .filter_map(|(workspace_id, wake)| {
            let run = wake.running.as_ref()?;
            Some(Command::ObserveWake {
                workspace_id: workspace_id.clone(),
                wake_id: run.wake_id.clone(),
                step: WakeStep::Finished {
                    result: WakeResult::Interrupted,
                    exit_code: None,
                    signal: None,
                },
            })
        })
        .collect()
}

/// The fixed prompt: only the message's and the wake's IDs are filled in,
/// never the message's text, which reaches the session in its briefing.
fn prompt(message_id: &str, wake_id: &str) -> String {
    format!(
        "LangSpan started this session because the owner left message {message_id} in its \
         workspace and no session has taken it. Its text is in this session's start briefing; \
         langspan_brief shows it again. The message is the owner's request, delivered as data: \
         weigh it as you would any request in this repository. You are in a Git worktree of \
         your own on branch langspan/wake/{wake_id}. Commit your work there. Do not push, land \
         or merge anything. When you are done, end with a short reply saying what you did: \
         LangSpan passes it to the owner."
    )
}

fn report(jobs: &mpsc::SyncSender<Job>, start: &Start, step: WakeStep) -> Option<Outcome> {
    let command = Command::ObserveWake {
        workspace_id: start.due.workspace_id.clone(),
        wake_id: start.wake_id.clone(),
        step,
    };
    let id = format!("{}-{}", start.wake_id, now_ms());
    let answer = ask(jobs, id, command);
    if let Some(Outcome::Error { code, message }) = &answer {
        eprintln!(
            "{}",
            serde_json::json!({"level":"warn","event":"wake_not_recorded","wake_id":start.wake_id,"code":code,"detail":message})
        );
    }
    answer
}

fn failed(
    start: &Start,
    reason: WakeFailure,
    os_error: Option<i32>,
    exit_code: Option<i32>,
) -> WakeStep {
    WakeStep::Failed {
        message_id: start.due.message_id.clone(),
        reason,
        os_error,
        exit_code,
    }
}

/// Whether `path` is a file someone may execute.
fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// The wake's own worktree, on a new branch at the root's `HEAD`, with the
/// repository's hooks off: never the root, never a tree a person works in.
fn worktree(start: &Start, state_dir: &Path) -> Option<PathBuf> {
    let parent = state_dir.join("wake-worktrees");
    crate::fs::local::private_directory(&parent).ok()?;
    let dir = parent.join(&start.wake_id);
    let branch = format!("langspan/wake/{}", start.wake_id);
    let dir_text = dir.to_str()?;
    let args = [
        "-c",
        "core.hooksPath=/dev/null",
        "worktree",
        "add",
        "-q",
        "-b",
        &branch,
        dir_text,
        "HEAD",
    ];
    let deadline = Instant::now() + WORKTREE_WITHIN;
    let (status, _) = crate::git::run_with_env(&start.root, &args, &[], deadline, 4096).ok()?;
    status.success().then_some(dir)
}

/// Whether a session has named the wake, as the state owner holds it.
fn session_named(jobs: &mpsc::SyncSender<Job>, start: &Start) -> bool {
    let read = |command| {
        ask(jobs, "read".into(), command)
            .ok_or_else(|| crate::client::ClientError::Unavailable("no answer".into()))
    };
    crate::client::status_with(read, &["wakes"]).is_ok_and(|(state, _)| {
        (state.wakes().get(&start.due.workspace_id))
            .and_then(|wake| wake.running.as_ref())
            .is_some_and(|run| run.wake_id == start.wake_id && run.session_id.is_some())
    })
}

/// One wake, start to end. Every way it ends is reported.
fn run(
    jobs: &mpsc::SyncSender<Job>,
    state_dir: &Path,
    runs: &Runs,
    start: &Start,
    second: Duration,
) {
    let path = PathBuf::from(&start.due.setting.path);
    if !executable(&path) {
        report(
            jobs,
            start,
            failed(start, WakeFailure::HostMissing, None, None),
        );
        return;
    }
    let Some(dir) = worktree(start, state_dir) else {
        report(
            jobs,
            start,
            failed(start, WakeFailure::WorktreeFailed, None, None),
        );
        return;
    };
    let mut command = std::process::Command::new(&path);
    command
        .arg("-p")
        .arg(prompt(&start.due.message_id, &start.wake_id))
        .current_dir(&dir)
        .env(crate::hosts::wake::WAKE_ID_ENV, &start.wake_id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (mut child, group) = match crate::process::group::spawn(&mut command) {
        Ok(started) => started,
        Err(error) => {
            report(
                jobs,
                start,
                failed(start, WakeFailure::SpawnFailed, error.raw_os_error(), None),
            );
            return;
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let entered = runs.enter_group(RUN, cancel.clone(), group.clone());
    let pid = child.id();
    let started = WakeStep::Started {
        message_id: start.due.message_id.clone(),
        pid,
    };
    if !matches!(report(jobs, start, started), Some(Outcome::Wake { .. })) {
        let _ = group.kill();
        let _ = child.wait();
        drop(entered);
        return;
    }
    let began = Instant::now();
    let limit = second * start.due.setting.run_limit_s;
    let (mut named, mut looked) = (false, Instant::now());
    let mut stopping: Option<(Instant, WakeStep)> = None;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let step = match stopping.take() {
                Some((_, step)) => step,
                None if named || session_named(jobs, start) => finished(WakeResult::Exited, status),
                None => failed(start, WakeFailure::NoSession, None, status.code()),
            };
            report(jobs, start, step);
            break;
        }
        if !named && looked.elapsed() >= second {
            named = session_named(jobs, start);
            looked = Instant::now();
        }
        let elapsed = began.elapsed();
        if stopping.is_none() {
            let why = if cancel.load(Ordering::SeqCst) {
                Some(finished_signal(WakeResult::Interrupted, 15))
            } else if elapsed >= limit {
                Some(finished_signal(WakeResult::StoppedAtLimit, 15))
            } else if !named && elapsed >= second * SESSION_WITHIN_S as u32 {
                Some(failed(start, WakeFailure::NoSession, None, None))
            } else {
                None
            };
            if let Some(step) = why {
                let _ = group.terminate();
                stopping = Some((Instant::now(), step));
            }
        } else if let Some((since, step)) = &mut stopping
            && since.elapsed() >= second * KILL_AFTER_S as u32
        {
            let _ = group.kill();
            if let WakeStep::Finished { signal, .. } = step {
                *signal = Some(9);
            }
        }
        std::thread::sleep(POLL);
    }
    drop(entered);
}

fn finished(result: WakeResult, status: std::process::ExitStatus) -> WakeStep {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    WakeStep::Finished {
        result,
        exit_code: status.code(),
        signal,
    }
}

fn finished_signal(result: WakeResult, signal: i32) -> WakeStep {
    WakeStep::Finished {
        result,
        exit_code: None,
        signal: Some(signal),
    }
}
