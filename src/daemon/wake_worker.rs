//! Wake worker ([ADR 0049](../../docs/adr/0049-wake-an-agent-for-an-untaken-message.md)):
//! runs one due wake at a time in its own Git worktree, monitors it to
//! completion or time budget, and reports each step as `observe_wake`.

use super::unix::{Job, ask, now_ms};
use crate::checks::auto_check::Runs;
use langspan_core::{
    Command, DueWake, Outcome, State, WakeFailure, WakeResult, WakeStep, due_wake,
};
use std::{
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const EVERY_S: u64 = 15;
const SESSION_WITHIN_S: u64 = 120;
const KILL_AFTER_S: u64 = 10;
const POLL: Duration = Duration::from_millis(100);
const WORKTREE_WITHIN: Duration = Duration::from_secs(30);
/// Distinct from automatic check run IDs, which count up from zero.
const RUN: u64 = u64::MAX;

struct Start {
    due: DueWake,
    wake_id: String,
    root: PathBuf,
}

/// Schedules due wakes for the worker thread.
pub(super) struct Wakes {
    sender: mpsc::SyncSender<Start>,
    busy: Arc<AtomicBool>,
    next: Instant,
    second: Duration,
}

/// One second, or `LANGSPAN_TEST_WAKE_SECOND_MS` (1..=1000) in debug builds.
fn second() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = crate::text::test_setting::var("LANGSPAN_TEST_WAKE_SECOND_MS")
        .ok()
        .and_then(|ms| ms.parse::<u64>().ok())
        .filter(|ms| (1..=1000).contains(ms))
    {
        return Duration::from_millis(ms);
    }
    Duration::from_secs(1)
}

pub(super) fn start(
    jobs: mpsc::SyncSender<Job>,
    state_dir: PathBuf,
    runs: Runs,
) -> std::io::Result<Wakes> {
    let (sender, receiver) = mpsc::sync_channel::<Start>(1);
    let busy = Arc::new(AtomicBool::new(false));
    let worker_busy = busy.clone();
    let second = second();
    std::thread::Builder::new()
        .name("langspan-wake".into())
        .spawn(move || {
            super::remote_worker::panic_in_thread_for_test();
            for start in receiver {
                run(&jobs, &state_dir, &runs, &start, second);
                worker_busy.store(false, Ordering::SeqCst);
            }
        })?;
    Ok(Wakes {
        sender,
        busy,
        next: Instant::now(),
        second,
    })
}

impl Wakes {
    pub(super) fn tick(&mut self, state: &State) {
        if Instant::now() < self.next || self.busy.load(Ordering::SeqCst) {
            return;
        }
        self.next = Instant::now() + self.second * EVERY_S as u32;
        let Some(due) = due_wake(state, now_ms(), self.second.as_millis() as u64) else {
            return;
        };
        let Some(root) = state.workspaces().get(&due.workspace_id) else {
            return;
        };
        let start = Start {
            wake_id: super::internal_request_id("wake", state.generation(), now_ms()),
            root: PathBuf::from(&root.root),
            due,
        };
        self.busy.store(true, Ordering::SeqCst);
        if self.sender.try_send(start).is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
    }
}

/// Marks wakes left open by an earlier coordinator run as interrupted.
pub(super) fn record_interrupted(store: &mut crate::store::Store) {
    let generation = store.state().generation();
    let commands: Vec<_> = store
        .state()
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
        .collect();
    for command in commands {
        let id = super::internal_request_id("wake-interrupted", generation, now_ms());
        if let Err(error) = store.execute(&id, &command, &command, now_ms()) {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"warn","event":"wake_not_recorded","detail":error.to_string()}),
            );
        }
    }
}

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
    let answer = ask(
        jobs,
        super::wake_step_request_id(&start.wake_id, now_ms()),
        command,
    );
    if let Some(Outcome::Error { code, message }) = &answer {
        crate::text::log_line::log_json(
            &serde_json::json!({"level":"warn","event":"wake_not_recorded","wake_id":start.wake_id,"code":code,"detail":message}),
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

/// Creates a dedicated worktree on a new branch at `HEAD` with repo hooks off.
fn worktree(start: &Start, state_dir: &Path) -> Option<PathBuf> {
    let parent = state_dir.join("wake-worktrees");
    crate::fs::local::private_directory(&parent).ok()?;
    let dir = parent.join(&start.wake_id);
    let branch = format!("langspan/wake/{}", start.wake_id);
    let args = [
        "-c",
        "core.hooksPath=/dev/null",
        "worktree",
        "add",
        "-q",
        "-b",
        &branch,
        dir.to_str()?,
        "HEAD",
    ];
    let (status, _) = crate::git::run_with_env(
        &start.root,
        &args,
        &[],
        Instant::now() + WORKTREE_WITHIN,
        4096,
    )
    .ok()?;
    status.success().then_some(dir)
}

fn session_named(jobs: &mpsc::SyncSender<Job>, start: &Start) -> bool {
    let read = |command| {
        ask(jobs, "read".into(), command)
            .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
    };
    crate::ipc::client::status_with(read, &["wakes"]).is_ok_and(|(state, _)| {
        state
            .wakes()
            .get(&start.due.workspace_id)
            .and_then(|wake| wake.running.as_ref())
            .is_some_and(|run| run.wake_id == start.wake_id && run.session_id.is_some())
    })
}

fn spawn_wake(
    start: &Start,
    state_dir: &Path,
) -> Result<(Child, crate::process::group::ProcessGroup), WakeStep> {
    let path = PathBuf::from(&start.due.setting.path);
    if !executable(&path) {
        return Err(failed(start, WakeFailure::HostMissing, None, None));
    }
    let dir = worktree(start, state_dir)
        .ok_or_else(|| failed(start, WakeFailure::WorktreeFailed, None, None))?;
    crate::process::group::GroupCommand::configured(&path, |command| {
        command
            .arg("-p")
            .arg(prompt(&start.due.message_id, &start.wake_id))
            .current_dir(&dir)
            .env(crate::hosts::wake::WAKE_ID_ENV, &start.wake_id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    })
    .spawn()
    .map_err(|e| failed(start, WakeFailure::SpawnFailed, e.raw_os_error(), None))
}

fn run(
    jobs: &mpsc::SyncSender<Job>,
    state_dir: &Path,
    runs: &Runs,
    start: &Start,
    second: Duration,
) {
    let (mut child, group) = match spawn_wake(start, state_dir) {
        Ok(started) => started,
        Err(step) => {
            report(jobs, start, step);
            return;
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let _entered = runs.enter_group(RUN, cancel.clone(), group.clone());
    let started = WakeStep::Started {
        message_id: start.due.message_id.clone(),
        pid: child.id(),
    };
    if !matches!(report(jobs, start, started), Some(Outcome::Wake { .. })) {
        let _ = group.kill();
        let _ = child.wait();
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
        crate::process::bounded::wait_for_deadline(Instant::now() + POLL);
    }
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
