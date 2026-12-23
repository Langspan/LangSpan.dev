//! Runs a process group to a deadline, draining both pipes concurrently.

use super::group::ProcessGroup;
use std::{
    io::{self, Read},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub(crate) use tokio::time::sleep_until as wait_for_deadline_async;

#[derive(Debug)]
pub(crate) enum BoundedOutput {
    Exited {
        status: ExitStatus,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    TimedOut {
        stderr: Vec<u8>,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum Capture {
    Prefix(usize),
    Tail(usize),
    Complete(usize),
}

impl Capture {
    fn stdio(self) -> Stdio {
        match self {
            Self::Prefix(0) => Stdio::null(),
            _ => Stdio::piped(),
        }
    }

    fn append(self, kept: &mut Vec<u8>, chunk: &[u8]) -> Result<(), RunError> {
        match self {
            Self::Prefix(limit) => kept.extend_from_slice(
                chunk
                    .split_at(chunk.len().min(limit.saturating_sub(kept.len())))
                    .0,
            ),
            Self::Tail(limit) => {
                kept.extend_from_slice(chunk);
                kept.drain(..kept.len().saturating_sub(limit));
            }
            Self::Complete(limit) => {
                if chunk.len() > limit.saturating_sub(kept.len()) {
                    return Err(RunError::Overflow);
                }
                kept.extend_from_slice(chunk);
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) enum RunError {
    Spawn(io::Error),
    Read(io::Error),
    Wait(io::Error),
    Overflow,
}

impl From<RunError> for io::Error {
    fn from(error: RunError) -> Self {
        match error {
            RunError::Spawn(e) | RunError::Read(e) | RunError::Wait(e) => e,
            RunError::Overflow => io::Error::other("command output exceeded its size bound"),
        }
    }
}

fn buffer(bytes: &Mutex<Vec<u8>>) -> Result<std::sync::MutexGuard<'_, Vec<u8>>, RunError> {
    bytes
        .lock()
        .map_err(|_| RunError::Read(io::Error::other("output reader failed")))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadPolicy {
    ReadToEnd,
    SingleReadBestEffort,
}

/// Keeps the bytes read so far available to the caller at its deadline.
fn read_pipe(
    pipe: Option<impl Read + Send + 'static>,
    limit: Capture,
    policy: ReadPolicy,
    done: mpsc::Sender<Result<(), RunError>>,
) -> Arc<Mutex<Vec<u8>>> {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    if let Some(mut pipe) = pipe {
        let kept = Arc::clone(&bytes);
        std::thread::spawn(move || {
            let mut buf = [0; 8192];
            let result = loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break Ok(()),
                    Ok(n) => {
                        let chunk = buf.split_at(n).0;
                        if let Err(e) =
                            buffer(&kept).and_then(|mut bytes| limit.append(&mut bytes, chunk))
                        {
                            break Err(e);
                        }
                        if policy == ReadPolicy::SingleReadBestEffort
                            || Arc::strong_count(&kept) == 1
                        {
                            break Ok(());
                        }
                    }
                    Err(_) if policy == ReadPolicy::SingleReadBestEffort => break Ok(()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => break Err(RunError::Read(e)),
                }
            };
            let _ = done.send(result);
        });
    }
    bytes
}

fn wait_until(child: &mut Child, deadline: Instant) -> Result<Option<ExitStatus>, RunError> {
    poll_until(deadline, Duration::from_millis(1), || child.try_wait()).map_err(RunError::Wait)
}

pub(crate) fn run_hook_executable(
    path: &std::path::Path,
    root: &std::path::Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    timeout: Duration,
) -> io::Result<Option<ExitStatus>> {
    run_to_stderr(
        Command::new(path)
            .current_dir(root)
            .args(args)
            .envs(env.iter().copied()),
        timeout,
    )
}

pub(crate) fn run_to_stderr(
    command: &mut Command,
    timeout: Duration,
) -> io::Result<Option<ExitStatus>> {
    #[cfg(unix)]
    let stdout = std::os::fd::AsFd::as_fd(&io::stderr()).try_clone_to_owned()?;
    #[cfg(windows)]
    let stdout = std::os::windows::io::AsHandle::as_handle(&io::stderr()).try_clone_to_owned()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::inherit());
    let (mut child, group) = super::group::spawn(command)?;
    let result = poll_until(Instant::now() + timeout, Duration::from_millis(20), || {
        child.try_wait()
    });
    if !matches!(&result, Ok(Some(status)) if status.code().is_some()) {
        stop(child, &group)?;
    }
    result
}

/// Maximum time `stop` waits for a killed child to exit before returning.
const STOP_WAIT: Duration = Duration::from_secs(1);

fn stop(child: Child, group: &super::group::ProcessGroup) -> io::Result<()> {
    stop_with(child, |child| {
        let _ = group.kill();
        let _ = child.kill();
    })
}

fn stop_with(mut child: Child, kill: impl FnOnce(&mut Child)) -> io::Result<()> {
    kill(&mut child);
    if poll_until(Instant::now() + STOP_WAIT, Duration::from_millis(5), || {
        child.try_wait()
    })?
    .is_none()
    {
        let pid = child.id();
        crate::text::log_line::log_json(&serde_json::json!({
            "level": "warn",
            "event": "child_reap_deferred",
            "pid": pid,
            "wait_ms": u64::try_from(STOP_WAIT.as_millis()).unwrap_or(u64::MAX),
        }));
        let _ = std::thread::Builder::new()
            .name("langspan-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn exchange<T: Send + 'static>(
    program: &std::path::Path,
    configure: impl FnOnce(&mut Command),
    deadline: Instant,
    interact: impl FnOnce(
        std::process::ChildStdin,
        std::process::ChildStdout,
    ) -> Result<T, crate::Error>
    + Send
    + 'static,
) -> Result<T, crate::Error> {
    let mut command = Command::new(program);
    configure(&mut command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (mut child, group) = super::group::spawn(&mut command)?;
    let (tx, rx) = mpsc::channel();
    let result = (|| {
        let (stdin, stdout) = child
            .stdin
            .take()
            .zip(child.stdout.take())
            .ok_or("Missing inspection pipe.")?;
        std::thread::Builder::new().spawn(move || {
            let _ = tx.send(interact(stdin, stdout));
        })?;
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))?
    })();
    if result.is_err() || !matches!(wait_until(&mut child, deadline), Ok(Some(_))) {
        stop(child, &group)?;
    }
    result
}

pub(crate) fn poll_until<T>(
    deadline: Instant,
    interval: Duration,
    poll: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    poll_until_cancelled(deadline, interval, None, poll)
}

fn poll_until_cancelled<T>(
    deadline: Instant,
    interval: Duration,
    cancel: Option<&AtomicBool>,
    mut poll: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    loop {
        if let Some(value) = poll()? {
            return Ok(Some(value));
        }
        let now = Instant::now();
        if now >= deadline || cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Ok(None);
        }
        wait_for_deadline(now + interval.min(deadline - now));
    }
}

pub(crate) fn wait_for_deadline(deadline: Instant) {
    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
}

#[derive(Default)]
pub(crate) struct Environment<'a> {
    pub(crate) clear: bool,
    pub(crate) set: &'a [(&'a str, &'a str)],
}

pub(crate) fn run_program(
    program: impl AsRef<std::ffi::OsStr>,
    args: &[impl AsRef<std::ffi::OsStr>],
    environment: Environment<'_>,
    deadline: Instant,
    stdout: Capture,
    stderr: Capture,
) -> Result<BoundedOutput, RunError> {
    run_configured(program, deadline, stdout, stderr, |command| {
        if environment.clear {
            command.env_clear();
        }
        command.args(args).envs(environment.set.iter().copied());
    })
}

pub(crate) fn run_configured(
    program: impl AsRef<std::ffi::OsStr>,
    deadline: Instant,
    stdout: Capture,
    stderr: Capture,
    configure: impl FnOnce(&mut Command),
) -> Result<BoundedOutput, RunError> {
    let mut command = Command::new(program);
    configure(&mut command);
    run(&mut command, deadline, stdout, stderr)
}

pub(crate) fn run_configured_cancellable(
    program: impl AsRef<std::ffi::OsStr>,
    deadline: Instant,
    stdout: Capture,
    stderr: Capture,
    cancel: &AtomicBool,
    configure: impl FnOnce(&mut Command),
) -> Result<BoundedOutput, RunError> {
    let mut command = Command::new(program);
    configure(&mut command);
    execute(&mut command, deadline, stdout, stderr, false, Some(cancel))
}

/// Drains both pipes concurrently, keeping the caller's prefix, tail or complete output.
pub(crate) fn run(
    command: &mut Command,
    deadline: Instant,
    stdout: Capture,
    stderr: Capture,
) -> Result<BoundedOutput, RunError> {
    execute(command, deadline, stdout, stderr, false, None)
}

/// Runs `command`, handing each part of its standard output to `each` as it
/// comes: at most five parts of 64 KiB are held, however long the output is.
pub(crate) fn stream(
    command: &mut Command,
    deadline: Instant,
    stderr: Capture,
    mut each: impl FnMut(&[u8]),
) -> Result<BoundedOutput, RunError> {
    const PART: usize = 64 * 1024;
    let timed_out = || BoundedOutput::TimedOut { stderr: Vec::new() };
    let left = || deadline.saturating_duration_since(Instant::now());
    if left().is_zero() {
        return Ok(timed_out());
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(stderr.stdio());
    let (mut child, group) = super::group::spawn(command).map_err(RunError::Spawn)?;
    let result = (|| {
        let (parts, received) = mpsc::sync_channel(4);
        if let Some(mut pipe) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut part = vec![0; PART];
                loop {
                    let read = match pipe.read(&mut part) {
                        Ok(0) => return,
                        Ok(count) => Ok(part.split_at(count).0.to_vec()),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => Err(RunError::Read(e)),
                    };
                    let failed = read.is_err();
                    if parts.send(read).is_err() || failed {
                        return;
                    }
                }
            });
        }
        let (done, ended) = mpsc::channel();
        let errors = read_pipe(child.stderr.take(), stderr, ReadPolicy::ReadToEnd, done);
        loop {
            match received.recv_timeout(left()) {
                Ok(part) => each(&part?),
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(timed_out()),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        match ended.recv_timeout(left()) {
            Ok(read) => read?,
            Err(mpsc::RecvTimeoutError::Timeout) => return Ok(timed_out()),
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
        Ok(match wait_until(&mut child, deadline)? {
            Some(status) => BoundedOutput::Exited {
                status,
                stdout: Vec::new(),
                stderr: std::mem::take(&mut *buffer(&errors)?),
            },
            None => timed_out(),
        })
    })();
    if !matches!(result, Ok(BoundedOutput::Exited { .. })) {
        stop(child, &group).map_err(RunError::Wait)?;
    }
    result
}

/// Reads one prefix per selected pipe after the host exits. A helper may
/// still hold the pipe open after the host has answered.
pub(crate) fn probe_cancellable(
    mut command: super::group::GroupCommand,
    deadline: Instant,
    stdout: usize,
    stderr: usize,
    cancel: Option<&AtomicBool>,
) -> io::Result<BoundedOutput> {
    execute(
        &mut command.0,
        deadline,
        Capture::Prefix(stdout),
        Capture::Prefix(stderr),
        true,
        cancel,
    )
    .map_err(io::Error::from)
}

fn execute(
    command: &mut Command,
    deadline: Instant,
    stdout_limit: Capture,
    stderr_limit: Capture,
    after_exit: bool,
    cancel: Option<&AtomicBool>,
) -> Result<BoundedOutput, RunError> {
    if Instant::now() >= deadline || cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Ok(BoundedOutput::TimedOut { stderr: Vec::new() });
    }
    command
        .stdin(Stdio::null())
        .stdout(stdout_limit.stdio())
        .stderr(stderr_limit.stdio());
    #[cfg(unix)]
    let (mut child, group, _watch) = if cancel.is_some() {
        parent_watch::ParentWatch::spawn(command)
            .map(|(child, group, watch)| (child, group, Some(watch)))
    } else {
        super::group::spawn(command).map(|(child, group)| (child, group, None))
    }
    .map_err(RunError::Spawn)?;
    #[cfg(windows)]
    let (mut child, group) = super::group::spawn(command).map_err(RunError::Spawn)?;
    let result = (|| {
        let mut status = None;
        if after_exit {
            status = poll_until_cancelled(deadline, Duration::from_millis(1), cancel, || {
                child.try_wait()
            })
            .map_err(RunError::Wait)?;
            if status.is_none() {
                return Ok(BoundedOutput::TimedOut { stderr: Vec::new() });
            }
        }
        let pipes = usize::from(child.stdout.is_some()) + usize::from(child.stderr.is_some());
        let (tx, rx) = mpsc::channel();
        let policy = if after_exit {
            ReadPolicy::SingleReadBestEffort
        } else {
            ReadPolicy::ReadToEnd
        };
        let stdout = read_pipe(child.stdout.take(), stdout_limit, policy, tx.clone());
        let stderr = read_pipe(child.stderr.take(), stderr_limit, policy, tx);
        for _ in 0..pipes {
            let read = if cancel.is_some() {
                poll_until_cancelled(deadline, Duration::from_millis(1), cancel, || {
                    match rx.try_recv() {
                        Ok(value) => Ok(Some(Ok(value))),
                        Err(mpsc::TryRecvError::Empty) => Ok(None),
                        Err(mpsc::TryRecvError::Disconnected) => {
                            Ok(Some(Err(mpsc::RecvTimeoutError::Disconnected)))
                        }
                    }
                })
                .map_err(RunError::Read)?
                .unwrap_or(Err(mpsc::RecvTimeoutError::Timeout))
            } else {
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            };
            match read {
                Ok(read) => read?,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Ok(BoundedOutput::TimedOut {
                        stderr: std::mem::take(&mut *buffer(&stderr)?),
                    });
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(RunError::Read(io::Error::other(
                        "output reader stopped before its pipe closed",
                    )));
                }
            }
        }
        let stderr = std::mem::take(&mut *buffer(&stderr)?);
        let status = match status {
            Some(status) => Some(status),
            None => poll_until_cancelled(deadline, Duration::from_millis(1), cancel, || {
                child.try_wait()
            })
            .map_err(RunError::Wait)?,
        };
        Ok(match status {
            Some(status) => BoundedOutput::Exited {
                status,
                stdout: std::mem::take(&mut *buffer(&stdout)?),
                stderr,
            },
            None => BoundedOutput::TimedOut { stderr },
        })
    })();

    // Successful helpers (a private tmux server or Git credential cache) may outlive the client.
    if !matches!(result, Ok(BoundedOutput::Exited { .. })) {
        stop(child, &group).map_err(RunError::Wait)?;
    }
    result
}

pub(super) struct OwnedChild {
    child: Child,
    group: Option<ProcessGroup>,
    #[cfg(unix)]
    _parent_watch: parent_watch::ParentWatch,
}

impl OwnedChild {
    pub(super) fn start(
        program: impl AsRef<std::ffi::OsStr>,
        configure: impl FnOnce(&mut Command),
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        configure(&mut command);
        #[cfg(unix)]
        let (child, group, watch) = parent_watch::ParentWatch::spawn(&mut command)?;
        #[cfg(windows)]
        let (child, group) = super::group::spawn(&mut command)?;
        Ok(Self {
            child,
            group: Some(group),
            #[cfg(unix)]
            _parent_watch: watch,
        })
    }

    pub(super) fn take_pipes(
        &mut self,
    ) -> Option<(std::process::ChildStdin, std::process::ChildStdout)> {
        Some((self.child.stdin.take()?, self.child.stdout.take()?))
    }

    pub(super) fn has_exited(&mut self) -> io::Result<bool> {
        #[cfg(unix)]
        {
            use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
            let observe = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
            Ok(waitid(WaitId::Pid(Pid::from_child(&self.child)), observe)?.is_some())
        }
        #[cfg(windows)]
        {
            Ok(self.child.try_wait()?.is_some())
        }
    }

    pub(super) fn stop_and_reap(&mut self) -> io::Result<std::process::ExitStatus> {
        self.cancel();
        self.child.wait()
    }

    pub(super) fn cancel(&mut self) {
        if let Some(group) = self.group.take() {
            let _ = group.kill();
            let _ = self.child.kill();
        }
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.stop_and_reap();
    }
}

#[cfg(unix)]
mod parent_watch {
    use crate::process::group::{ProcessGroup, spawn};
    use rustix::process::Pid;
    use std::{
        io,
        os::unix::process::CommandExt,
        process::{Child, Command, Stdio},
    };

    pub(super) struct ParentWatch {
        monitor: Child,
        group_leader: Child,
    }

    impl ParentWatch {
        pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, ProcessGroup, Self)> {
            let (until_monitor_exits, keep_group_alive) = io::pipe()?;
            let (mut group_leader, group) = spawn(
                Command::new("/bin/cat")
                    .env_clear()
                    .stdin(until_monitor_exits)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null()),
            )?;
            let monitor = Command::new("/bin/sh")
                .env_clear()
                .args([
                    "-c",
                    "read -r end; kill -9 \"-$1\"",
                    "langspan-parent-watch",
                ])
                .arg(group_leader.id().to_string())
                .stdin(Stdio::piped())
                .stdout(keep_group_alive)
                .stderr(Stdio::null())
                .process_group(0)
                .spawn();
            let monitor = match monitor {
                Ok(monitor) => monitor,
                Err(error) => {
                    let _ = group_leader.wait();
                    return Err(error);
                }
            };
            let watch = Self {
                monitor,
                group_leader,
            };
            let child = command
                .process_group(Pid::from_child(&watch.group_leader).as_raw_pid())
                .spawn()?;
            Ok((child, group, watch))
        }
    }

    impl Drop for ParentWatch {
        fn drop(&mut self) {
            let _ = self.monitor.wait();
            let _ = self.group_leader.wait();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A swarm host's probe has answered once the host exits, even while a
    /// helper it started still holds its stdout.
    #[test]
    fn a_finished_probe_does_not_wait_for_a_helper_holding_stdout() {
        let command =
            crate::process::group::GroupCommand::configured("/bin/sh".as_ref(), |command| {
                command.args(["-c", "sleep 30 & echo $!"]);
            });
        let deadline = Instant::now() + Duration::from_secs(15);
        let BoundedOutput::Exited { status, stdout, .. } =
            probe_cancellable(command, deadline, 512, 0, None).unwrap()
        else {
            panic!("the probe exited and wrote its reply");
        };
        assert!(status.success());
        let pid = String::from_utf8(stdout).unwrap().trim().parse().unwrap();
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        rustix::process::kill_process(pid, rustix::process::Signal::KILL).unwrap();
    }

    #[test]
    fn cancelling_a_probe_stops_the_child_and_grandchild() {
        use crate::process::group::GroupCommand;
        use rustix::process::{Pid, test_kill_process};
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = std::env::temp_dir().join(format!("langspan-probe-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let marker = dir.join("pids");
        let command = GroupCommand::configured("/bin/sh".as_ref(), |cmd| {
            cmd.args(["-c", "sleep 30 & echo $$ $! > \"$1\"; wait", "probe"])
                .arg(&marker);
        });
        let cancel = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(6);
        std::thread::scope(|scope| {
            let worker =
                scope.spawn(|| probe_cancellable(command, deadline, 0, 0, Some(&cancel)).unwrap());
            let pids = poll_until(deadline, Duration::from_millis(5), || {
                Ok(std::fs::read_to_string(&marker)
                    .ok()
                    .filter(|s| s.ends_with('\n')))
            })
            .unwrap()
            .expect("probe did not record its processes");
            let pids: Vec<_> = pids
                .split_whitespace()
                .map(|s| Pid::from_raw(s.parse().unwrap()).unwrap())
                .collect();
            assert_eq!(pids.len(), 2);
            assert!(pids.iter().all(|pid| test_kill_process(*pid).is_ok()));
            let started = Instant::now();
            cancel.store(true, Ordering::Release);
            assert!(matches!(
                worker.join().unwrap(),
                BoundedOutput::TimedOut { .. }
            ));
            let elapsed = started.elapsed();
            std::fs::remove_dir_all(dir).unwrap();
            assert!(elapsed < Duration::from_secs(2), "cancel took {elapsed:?}");
            assert!(
                poll_until(
                    started + Duration::from_secs(2),
                    Duration::from_millis(5),
                    || {
                        Ok(pids
                            .iter()
                            .all(|pid| test_kill_process(*pid) == Err(rustix::io::Errno::SRCH))
                            .then_some(()))
                    }
                )
                .unwrap()
                .is_some(),
                "probe process survived cancellation"
            );
        });
    }

    #[test]
    fn captures_bounded_stdout_and_stderr_without_deadlocking() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "head -c 200000 /dev/zero | tr '\\0' 'a'; head -c 200000 /dev/zero | tr '\\0' 'b' >&2",
        ]);
        let result = run(
            &mut cmd,
            Instant::now() + Duration::from_secs(5),
            Capture::Prefix(4096),
            Capture::Prefix(4096),
        )
        .unwrap();
        match result {
            BoundedOutput::Exited {
                status,
                stdout,
                stderr,
            } => {
                assert!(status.success(), "{status:?}");
                assert_eq!(stdout.len(), 4096);
                assert!(stdout.iter().all(|b| *b == b'a'));
                assert_eq!(stderr.len(), 4096);
                assert!(stderr.iter().all(|b| *b == b'b'));
            }
            BoundedOutput::TimedOut { .. } => panic!("unexpected timeout"),
        }
    }

    #[test]
    fn timeout_kills_process_group_and_returns_timed_out() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30 & wait"]);
        let started = Instant::now();
        let result = run(
            &mut cmd,
            Instant::now() + Duration::from_millis(200),
            Capture::Prefix(4096),
            Capture::Prefix(4096),
        )
        .unwrap();
        assert!(matches!(result, BoundedOutput::TimedOut { .. }));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn stop_returns_within_bound_when_child_does_not_exit() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = rustix::process::Pid::from_child(&child);
        let (done_tx, done_rx) = mpsc::channel();
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            let result = stop_with(child, |_| {});
            let _ = done_tx.send(result.is_ok());
        });
        let finished = done_rx.recv_timeout(Duration::from_secs(3));
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        handle.join().unwrap();
        assert_eq!(
            finished,
            Ok(true),
            "stop waited unboundedly after {:?}",
            started.elapsed()
        );
        assert!(
            poll_until(
                Instant::now() + Duration::from_secs(2),
                Duration::from_millis(5),
                || Ok(
                    (rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH))
                        .then_some(())
                ),
            )
            .unwrap()
            .is_some(),
            "deferred reaper did not reap the child after it exited"
        );
    }
}
