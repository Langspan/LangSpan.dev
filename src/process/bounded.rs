//! Runs a child command in its own process group with a wall-clock timeout and
//! bounded standard output and standard error capture.

use std::{
    io::{self, Read},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

/// Result of one bounded command execution.
#[derive(Debug)]
pub(crate) enum BoundedOutput {
    /// The child exited before the timeout; `stdout` and `stderr` hold at most
    /// the caller's byte limits.
    Exited {
        status: ExitStatus,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// The timeout elapsed; the process group was killed and the child reaped.
    TimedOut,
}

/// Runs `command` in its own process group with `stdin` closed, capturing at
/// most `stdout_limit` bytes from stdout and `stderr_limit` bytes from stderr.
///
/// Both streams are drained concurrently while the child runs so a noisy child
/// cannot deadlock on a full pipe buffer. On timeout, the entire process group
/// is killed and the child is reaped before returning [`BoundedOutput::TimedOut`].
/// On normal exit, the process group is left alone so daemonized helpers (such
/// as a newly started `tmux` server) continue running.
pub(crate) fn run(
    command: &mut Command,
    timeout: Duration,
    stdout_limit: usize,
    stderr_limit: usize,
) -> io::Result<BoundedOutput> {
    command
        .stdin(Stdio::null())
        .stdout(if stdout_limit > 0 {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(if stderr_limit > 0 {
            Stdio::piped()
        } else {
            Stdio::null()
        });

    let deadline = Instant::now() + timeout;
    let (mut child, group) = super::group::spawn(command)?;

    let outcome = (|| -> io::Result<BoundedOutput> {
        let (sender, receiver) = mpsc::channel();
        let mut readers = 0usize;

        if stdout_limit > 0
            && let Some(stdout) = child.stdout.take()
        {
            let tx = sender.clone();
            std::thread::spawn(move || {
                let _ = tx.send((true, drain_capped(stdout, stdout_limit)));
            });
            readers += 1;
        }
        if stderr_limit > 0
            && let Some(stderr) = child.stderr.take()
        {
            let tx = sender.clone();
            std::thread::spawn(move || {
                let _ = tx.send((false, drain_capped(stderr, stderr_limit)));
            });
            readers += 1;
        }
        drop(sender);

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        for _ in 0..readers {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match receiver.recv_timeout(remaining) {
                Ok((true, read)) => stdout = read?,
                Ok((false, read)) => stderr = read?,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(BoundedOutput::TimedOut),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other(
                        "output reader stopped before its pipe closed",
                    ));
                }
            }
        }

        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(BoundedOutput::Exited {
                    status,
                    stdout,
                    stderr,
                });
            }
            if Instant::now() >= deadline {
                return Ok(BoundedOutput::TimedOut);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    })();

    if !matches!(outcome, Ok(BoundedOutput::Exited { .. })) {
        let _ = group.kill();
        let _ = child.kill();
    }
    let _ = child.wait();
    outcome
}

/// Reads `reader` to EOF, keeping at most `limit` leading bytes and discarding
/// any remainder so the child never blocks on a full pipe.
fn drain_capped(mut reader: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut buf = [0_u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok(kept),
            Ok(n) => {
                let room = limit.saturating_sub(kept.len());
                let take = n.min(room);
                if take > 0
                    && let Some(slice) = buf.get(..take)
                {
                    kept.extend_from_slice(slice);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_bounded_stdout_and_stderr_without_deadlocking() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            "head -c 200000 /dev/zero | tr '\\0' 'a'; head -c 200000 /dev/zero | tr '\\0' 'b' >&2",
        ]);
        let result = run(&mut cmd, Duration::from_secs(5), 4096, 4096).unwrap();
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
            BoundedOutput::TimedOut => panic!("unexpected timeout"),
        }
    }

    #[test]
    fn timeout_kills_process_group_and_returns_timed_out() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30 & wait"]);
        let started = Instant::now();
        let result = run(&mut cmd, Duration::from_millis(200), 4096, 4096).unwrap();
        assert!(matches!(result, BoundedOutput::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
