//! A host event read from stdin, bounded in size and time.
use crate::hosts::port::Reply;
use std::{
    io::{self, Read},
    time::Instant,
};

pub const MAX_EVENT_BYTES: u64 = 8 * 1024 * 1024;

/// A host event a caller supplies, read whole up to `MAX_EVENT_BYTES`, or
/// the reply that says why it could not be; `host` names it there.
pub(crate) fn read_event(input: impl Read, host: &str) -> Result<Vec<u8>, Reply> {
    let mut bytes = Vec::new();
    if let Err(error) = input.take(MAX_EVENT_BYTES + 1).read_to_end(&mut bytes) {
        let detail = format!("could not read {host} event: {error}");
        return Err(Reply::none("unknown", detail));
    }
    if bytes.len() as u64 > MAX_EVENT_BYTES {
        return Err(Reply::none(
            "unsupported",
            format!("{host} event exceeds 8 MiB"),
        ));
    }
    Ok(bytes)
}

/// Bound the actual CLI's stdin pipe by the same absolute deadline as IPC.
#[cfg(unix)]
pub fn read_stdin_until(deadline: Instant) -> io::Result<Vec<u8>> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::Errno;
    let input = io::stdin();
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "hook stdin deadline elapsed")
            })?;
        let wait = Timespec::try_from(remaining).map_err(io::Error::other)?;
        let mut fds = [PollFd::new(&input, PollFlags::IN)];
        match poll(&mut fds, Some(&wait)) {
            Ok(0) | Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        match rustix::io::read(&input, &mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(n) => {
                if bytes.len() + n > MAX_EVENT_BYTES as usize {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "host event exceeds 8 MiB",
                    ));
                }
                bytes.extend_from_slice(&buffer[..n]);
            }
            Err(Errno::INTR | Errno::AGAIN) => continue,
            Err(e) => return Err(e.into()),
        }
    }
}
#[cfg(not(unix))]
pub fn read_stdin_until(deadline: Instant) -> io::Result<Vec<u8>> {
    read_bounded_until(io::stdin(), deadline, MAX_EVENT_BYTES)
}

/// Reads `reader` up to `limit` bytes before `deadline` on a detached thread.
/// Used for `read_stdin_until` on Windows, where standard stdin pipes are
/// synchronous (no `FILE_FLAG_OVERLAPPED`), so `recv_timeout` bounds the wait.
#[cfg(any(not(unix), test))]
fn read_bounded_until(
    reader: impl Read + Send + 'static,
    deadline: Instant,
    limit: u64,
) -> io::Result<Vec<u8>> {
    use std::sync::mpsc::{self, RecvTimeoutError};

    let remaining = deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "hook stdin deadline elapsed"))?;
    let (done, arrived) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let result = reader
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .and_then(|_| {
                if bytes.len() as u64 > limit {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "host event exceeds 8 MiB",
                    ))
                } else {
                    Ok(bytes)
                }
            });
        let _ = done.send(result);
    })?;
    match arrived.recv_timeout(remaining) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "hook stdin deadline elapsed",
        )),
        Err(RecvTimeoutError::Disconnected) => {
            Err(io::Error::other("hook stdin reader stopped unexpectedly"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Cursor, time::Duration};

    struct SlowReader(Duration);
    impl Read for SlowReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(self.0);
            Ok(0)
        }
    }

    #[test]
    fn bounded_thread_reader_enforces_size_and_deadline() {
        let soon = || Instant::now() + Duration::from_secs(2);
        assert_eq!(
            read_bounded_until(Cursor::new(b"hello".to_vec()), soon(), 16).unwrap(),
            b"hello"
        );
        let too_big = read_bounded_until(Cursor::new(vec![b'x'; 17]), soon(), 16).unwrap_err();
        assert_eq!(too_big.kind(), io::ErrorKind::InvalidData);
        let timed_out = read_bounded_until(
            SlowReader(Duration::from_millis(500)),
            Instant::now() + Duration::from_millis(40),
            16,
        )
        .unwrap_err();
        assert_eq!(timed_out.kind(), io::ErrorKind::TimedOut);
    }
}
