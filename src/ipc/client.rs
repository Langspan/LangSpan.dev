//! Synchronous local IPC used by the CLI and MCP adapter.

use std::{fs, path::Path};

pub(super) fn inside_sandbox() -> bool {
    const SET_BY_HOSTS_IN_THEIR_SANDBOX: [&str; 3] = [
        "CODEX_SANDBOX",
        "CODEX_SANDBOX_NETWORK_DISABLED",
        "SANDBOX_RUNTIME",
    ];
    SET_BY_HOSTS_IN_THEIR_SANDBOX
        .iter()
        .any(|name| std::env::var_os(name).is_some())
}

/// The coordinator's log for `state_dir`.
pub fn log_path(state_dir: &std::path::Path) -> std::path::PathBuf {
    state_dir.join("daemon.log")
}

/// Whether a coordinator runs for `state_dir`: one holds `daemon.lock` from
/// before it binds its socket until its process ends, so a coordinator that
/// is starting, or too busy to accept a connection, counts too.
pub fn running(state_dir: &Path) -> Result<bool, crate::Error> {
    match open_lock(state_dir)? {
        Some(lock) => held(&lock),
        None => Ok(false),
    }
}

/// `daemon.lock` in `state_dir`, or none when it or the directory is absent,
/// so no coordinator ever ran there.
pub(crate) fn open_lock(state_dir: &Path) -> Result<Option<fs::File>, crate::Error> {
    let path = state_dir.join("daemon.lock");
    match fs::symlink_metadata(&path) {
        Ok(_) => Ok(Some(crate::fs::local::private_file(&path, false)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read {}: {error}", path.display()).into()),
    }
}

/// Whether a coordinator holds `lock`. Asking shares it until `lock` is
/// dropped, so it hides no other caller's answer; `take` waits for it.
pub(crate) fn held(lock: &fs::File) -> Result<bool, crate::Error> {
    match lock.try_lock_shared() {
        Ok(()) => Ok(false),
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(error)) => {
            Err(format!("cannot tell whether a coordinator holds daemon.lock: {error}").into())
        }
    }
}

/// Why a call to the coordinator failed, in the classes a caller acts on.
/// Its text is the message the call gives people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// No coordinator answered at the state directory, or it went away
    /// during the call.
    Unavailable(String),
    /// The caller's deadline passed before the answer arrived.
    TimedOut(String),
    /// The coordinator answered with an error, or cannot carry the request.
    Refused(String),
    /// The answer could not be read, or does not belong to the request.
    Corrupt(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message)
            | Self::TimedOut(message)
            | Self::Refused(message)
            | Self::Corrupt(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ClientError {}

fn corrupt(error: impl std::fmt::Display) -> ClientError {
    ClientError::Corrupt(error.to_string())
}

/// Set by a program that starts the coordinator it needs.
pub(crate) static START: std::sync::OnceLock<Starts> = std::sync::OnceLock::new();

pub(crate) struct Starts {
    pub(crate) one: fn(&Path, std::time::Instant) -> bool,
    pub(crate) one_beside_an_older_build: Option<fn(&Path) -> bool>,
}

/// Calls to the coordinator's Unix socket.
mod ipc {
    use super::{ClientError, corrupt};
    use crate::protocol::{Request, Response, encode, read_frame};
    use langspan_core::{ErrorCode, Outcome};
    use rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        io::Errno,
        net::{self, AddressFamily, SocketAddrUnix, SocketType},
    };
    use std::{io::Read, os::unix::net::UnixStream};
    use std::{
        io::{self, Write},
        path::Path,
        time::{Duration, Instant},
    };

    const CALL_TIMEOUT: Duration = Duration::from_secs(5);
    /// One start may still find the coordinator that is ending. A write it
    /// stored is answered from its receipt, by the same request ID.
    const MOST_STARTS: u32 = 5;
    const BEING_REPLACED: &str = "the coordinator is from before the last LangSpan update and is being replaced: wait a few seconds, then repeat the same call";

    pub(crate) fn call_timeout() -> Duration {
        crate::text::test_setting::at_most("LANGSPAN_TEST_CALL_MS", CALL_TIMEOUT)
    }

    pub fn call(state_dir: &Path, request: &Request) -> Result<Response, ClientError> {
        call_until(state_dir, request, Instant::now() + call_timeout())
    }

    /// `TimedOut` for an I/O error of that kind, otherwise `Unavailable`.
    fn lost(error: &io::Error, message: String) -> ClientError {
        if error.kind() == io::ErrorKind::TimedOut {
            ClientError::TimedOut(message)
        } else {
            ClientError::Unavailable(message)
        }
    }

    /// Like `call`, bounded by the caller's total deadline instead of the default.
    pub fn call_until(
        state_dir: &Path,
        request: &Request,
        deadline: Instant,
    ) -> Result<Response, ClientError> {
        remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
        let mut request = request.clone();
        crate::text::redact::redact_command(&mut request.command);
        let mut starts = 0;
        let response = loop {
            match exchange(state_dir, &request, deadline) {
                Err(ClientError::Unavailable(_))
                    if starts < MOST_STARTS
                        && super::START.get().is_some_and(|starts| {
                            let left = deadline.saturating_duration_since(Instant::now());
                            (starts.one)(state_dir, Instant::now() + left / 2)
                        }) =>
                {
                    starts += 1;
                }
                answer => break answer?,
            }
        };
        if response.version < request.version
            && (super::START.get())
                .and_then(|starts| starts.one_beside_an_older_build)
                .is_some_and(|start| start(state_dir))
        {
            return Err(ClientError::Unavailable(BEING_REPLACED.into()));
        }
        // This build's daemon reads every request this build sends. One that
        // does not, or that speaks another version, is of another build:
        // nothing took effect, and a restart is the way on.
        let refused = matches!(&response.outcome, Outcome::Error { code, .. }
            if code == ErrorCode::UnsupportedVersion.as_str()
                || code == ErrorCode::InvalidRequest.as_str() && response.request_id.is_empty());
        if refused {
            let why = crate::protocol::unread_by_another_version(&request.command);
            return Err(ClientError::Refused(why));
        }
        if response.version != request.version {
            return Err(corrupt(
                "daemon response does not match the request identity or protocol version",
            ));
        }
        Ok(response)
    }

    pub(crate) fn who_runs(
        state_dir: &Path,
        deadline: Instant,
    ) -> Result<(String, u32), ClientError> {
        let (_, version, pid) = who_answers(state_dir, deadline)?;
        Ok((version, pid))
    }

    pub(crate) fn who_answers(
        state_dir: &Path,
        deadline: Instant,
    ) -> Result<(u16, String, u32), ClientError> {
        let mut request = Request::new("who", langspan_core::Command::Version);
        let mut answer = exchange(state_dir, &request, deadline)?;
        let is_of_another_build = answer.version != request.version;
        if is_of_another_build {
            request.version = answer.version;
            answer = exchange(state_dir, &request, deadline)?;
        }
        match answer.outcome {
            Outcome::Version { version, pid } => Ok((answer.version, version, pid)),
            other => Err(ClientError::Refused(format!(
                "the coordinator answered {other:?} when asked for its process id"
            ))),
        }
    }

    /// One request and its answer.
    fn exchange(
        state_dir: &Path,
        request: &Request,
        deadline: Instant,
    ) -> Result<Response, ClientError> {
        let bytes = encode(request).map_err(|e| ClientError::Refused(e.to_string()))?;
        let frame = exchange_frame(state_dir, &bytes, deadline)?;
        let response: Response = serde_json::from_slice(&frame).map_err(corrupt)?;
        // A daemon answers a request it could not read (or a frame it did
        // not take) without the request ID, as an error: it never reached
        // the command, so nothing took effect and the error is the answer.
        let unread =
            response.request_id.is_empty() && matches!(response.outcome, Outcome::Error { .. });
        if response.request_id != request.request_id && !unread {
            return Err(corrupt(
                "daemon response does not match the request identity or protocol version",
            ));
        }
        remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
        Ok(response)
    }

    pub(crate) fn exchange_frame(
        state_dir: &Path,
        bytes: &[u8],
        deadline: Instant,
    ) -> Result<Vec<u8>, ClientError> {
        let next = |before: &str, after: &str| match super::running(state_dir) {
            Ok(true) => {
                "the coordinator is starting or busy: wait a few seconds, then repeat the same call"
                    .to_owned()
            }
            _ => format!(
                "{before} `langspan daemon --state-dir {}`{after}",
                crate::hosts::vendor::quote(&state_dir.to_string_lossy())
            ),
        };
        crate::fs::local::check_endpoint(state_dir).map_err(|error| {
            ClientError::Unavailable(format!(
                "coordination unavailable: {error}; {}",
                next("start", "")
            ))
        })?;
        let (endpoint, stream) = loop {
            let (endpoint, stream) = connect_endpoint(state_dir, deadline);
            match stream {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::WouldBlock
                    ) && matches!(super::running(state_dir), Ok(true)) =>
                {
                    let again = Instant::now() + Duration::from_millis(5);
                    crate::time::pause::wait_for_deadline(again.min(deadline));
                }
                stream => break (endpoint, stream),
            }
        };
        let stream = stream.map_err(|error| {
            connect_error(&endpoint, error, super::inside_sandbox(), || {
                next("start", "")
            })
        })?;
        with_deadline(stream, deadline)
            .and_then(|mut stream| {
                stream.write_all(bytes)?;
                read_frame(stream)
            })
            .map_err(|error| {
                let message = format!(
                    "coordination unavailable at {endpoint}: {error}; {}",
                    next("once", " is running, retry with the same request_id")
                );
                lost(&error, message)
            })
    }

    fn connect_error(
        endpoint: &str,
        error: io::Error,
        sandbox: bool,
        next: impl FnOnce() -> String,
    ) -> ClientError {
        if sandbox && error.raw_os_error() == Some(Errno::PERM.raw_os_error()) {
            return ClientError::Unavailable(
                "The sandbox blocked the coordinator socket, so run the same command outside the sandbox with approval.".into()
            );
        }
        let message = format!(
            "coordination unavailable at {endpoint}: {error}; {}",
            next()
        );
        lost(&error, message)
    }

    fn timed_out() -> io::Error {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "coordination I/O deadline elapsed; retry with the same request_id",
        )
    }

    fn remaining(deadline: Instant) -> io::Result<Duration> {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(timed_out)
    }

    fn wait_ready(stream: &UnixStream, flags: PollFlags, deadline: Instant) -> io::Result<()> {
        loop {
            let timeout = Timespec::try_from(remaining(deadline)?).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid coordination I/O deadline",
                )
            })?;
            let mut descriptors = [PollFd::new(stream, flags)];
            match poll(&mut descriptors, Some(&timeout)) {
                Ok(0) | Err(Errno::INTR) => continue,
                Ok(_) if descriptors[0].revents().contains(PollFlags::NVAL) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "invalid daemon socket",
                    ));
                }
                Ok(_) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Whether the daemon accepts a connection before `deadline`: the same
    /// owner-only endpoint checks and bounded connect as a call, so a full
    /// listen backlog or stalled daemon answers "no" in time.
    pub fn accepts(state_dir: &Path, deadline: Instant) -> bool {
        crate::fs::local::check_endpoint(state_dir).is_ok()
            && connect_endpoint(state_dir, deadline).1.is_ok()
    }

    /// Where the coordinator of `state_dir` listens, as messages name it,
    /// and a connection to it made before `deadline`.
    fn connect_endpoint(state_dir: &Path, deadline: Instant) -> (String, io::Result<UnixStream>) {
        let socket = state_dir.join("daemon.sock");
        let stream = connect(&socket, deadline);
        (socket.display().to_string(), stream)
    }

    /// `stream`, with each read and write stopping at `deadline`.
    fn with_deadline(stream: UnixStream, deadline: Instant) -> io::Result<DeadlineStream> {
        DeadlineStream::new(stream, deadline)
    }

    fn connect(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
        remaining(deadline)?;
        let address = SocketAddrUnix::new(path)?;
        // Create both flags atomically where available. Other Unix platforms
        // set CLOEXEC before the descriptor can be used by this adapter.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let descriptor = net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            net::SocketFlags::CLOEXEC | net::SocketFlags::NONBLOCK,
            None,
        )?;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let descriptor = {
            let descriptor = net::socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
            rustix::io::fcntl_setfd(&descriptor, rustix::io::FdFlags::CLOEXEC)?;
            descriptor
        };
        let stream = UnixStream::from(descriptor);
        stream.set_nonblocking(true)?;
        match net::connect(&stream, &address) {
            Ok(()) => {}
            Err(Errno::INPROGRESS | Errno::ALREADY | Errno::INTR) => {
                wait_ready(&stream, PollFlags::OUT, deadline)?;
                net::sockopt::socket_error(&stream)??;
                // Readiness alone is not proof that the connection completed.
                stream.peer_addr()?;
            }
            // In particular, Unix EAGAIN can mean a full listen backlog.
            // Fail promptly; never mistake an unconnected writable fd for success.
            Err(error) => return Err(error.into()),
        }
        remaining(deadline)?;
        Ok(stream)
    }

    struct DeadlineStream {
        stream: UnixStream,
        deadline: Instant,
    }

    impl DeadlineStream {
        fn new(stream: UnixStream, deadline: Instant) -> io::Result<Self> {
            remaining(deadline)?;
            stream.set_nonblocking(true)?;
            Ok(Self { stream, deadline })
        }

        fn perform<T>(
            &mut self,
            flags: PollFlags,
            mut operation: impl FnMut(&mut UnixStream) -> io::Result<T>,
        ) -> io::Result<T> {
            loop {
                remaining(self.deadline)?;
                match operation(&mut self.stream) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        wait_ready(&self.stream, flags, self.deadline)?;
                    }
                    result => return result,
                }
            }
        }
    }

    impl Read for DeadlineStream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.perform(PollFlags::IN, |stream| stream.read(buffer))
        }
    }

    impl Write for DeadlineStream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.perform(PollFlags::OUT, |stream| stream.write(buffer))
        }

        fn flush(&mut self) -> io::Result<()> {
            self.perform(PollFlags::OUT, Write::flush)
        }
    }

    /// These stand in for the coordinator with a Unix socket of their own.
    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::protocol::PROTOCOL_VERSION;

        #[test]
        fn only_a_sandbox_socket_denial_replaces_the_busy_advice() {
            let busy = "the coordinator is starting or busy: wait a few seconds, then repeat the same call";
            let failure = |errno: Errno, sandbox| {
                connect_error("daemon.sock", errno.into(), sandbox, || busy.into())
            };
            for (errno, sandbox) in [
                (Errno::PERM, false),
                (Errno::ACCESS, true),
                (Errno::CONNREFUSED, true),
            ] {
                let error = io::Error::from(errno);
                assert_eq!(
                    failure(errno, sandbox),
                    ClientError::Unavailable(format!(
                        "coordination unavailable at daemon.sock: {error}; {busy}"
                    ))
                );
            }
            assert_eq!(
                failure(Errno::PERM, true),
                ClientError::Unavailable(
                    "The sandbox blocked the coordinator socket, so run the same command outside the sandbox with approval.".into()
                )
            );
        }

        #[test]
        fn a_call_waits_five_seconds_for_the_coordinator() {
            assert_eq!(CALL_TIMEOUT, Duration::from_secs(5));
        }

        #[test]
        fn read_progress_does_not_restart_the_total_deadline() {
            let (client, mut peer) = UnixStream::pair().unwrap();
            peer.write_all(b"ab").unwrap();
            let deadline = Instant::now() + Duration::from_millis(100);
            let mut stream = DeadlineStream::new(client, deadline).unwrap();
            let mut byte = [0];
            assert_eq!(stream.read(&mut byte).unwrap(), 1);
            assert_eq!(byte, [b'a']);
            std::thread::sleep(
                deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1),
            );
            let error = stream
                .read(&mut byte)
                .expect_err("buffered progress must not extend the deadline");
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        }

        #[test]
        fn write_progress_does_not_restart_the_total_deadline() {
            let (client, _peer) = UnixStream::pair().unwrap();
            let deadline = Instant::now() + Duration::from_millis(100);
            let mut stream = DeadlineStream::new(client, deadline).unwrap();
            assert_eq!(stream.write(b"a").unwrap(), 1);
            std::thread::sleep(
                deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1),
            );
            let error = stream
                .write(b"b")
                .expect_err("write progress must not extend the deadline");
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        }

        #[test]
        fn an_idle_peer_times_out_without_resetting_the_poll_budget() {
            let (client, _peer) = UnixStream::pair().unwrap();
            let started = Instant::now();
            let budget = Duration::from_millis(20);
            let mut stream = DeadlineStream::new(client, started + budget).unwrap();
            let error = stream.read(&mut [0]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert!(started.elapsed() >= budget);
        }

        #[test]
        fn a_coordinator_that_drops_the_call_is_reported_as_unavailable() {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("ls-lost-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            let listener = std::os::unix::net::UnixListener::bind(dir.join("daemon.sock")).unwrap();
            std::fs::set_permissions(
                dir.join("daemon.sock"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap();
            let peer = std::thread::spawn(move || drop(listener.accept().unwrap()));
            let request = crate::protocol::Request::new("read", langspan_core::Command::Version);
            let error = call(&dir, &request).unwrap_err();
            peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert!(matches!(error, ClientError::Unavailable(_)), "{error:?}");
            let error = error.to_string();
            assert!(error.starts_with("coordination unavailable at "), "{error}");
            assert!(error.contains("retry with the same request_id"), "{error}");
        }

        #[test]
        fn a_past_deadline_is_timed_out_before_anything_is_sent() {
            let request = crate::protocol::Request::new("read", langspan_core::Command::Version);
            let error =
                call_until(Path::new("/nonexistent"), &request, Instant::now()).unwrap_err();
            assert!(matches!(error, ClientError::TimedOut(_)), "{error:?}");
            assert_eq!(
                error.to_string(),
                "coordination I/O deadline elapsed; retry with the same request_id"
            );
        }

        #[test]
        fn a_refused_status_page_is_told_from_an_unreadable_one() {
            use langspan_core::{Outcome, StatusRecord};
            let refused = crate::ipc::client::read_all(|_| {
                Ok(Outcome::Error {
                    code: "busy".into(),
                    message: "later".into(),
                })
            })
            .unwrap_err();
            assert!(matches!(refused, ClientError::Refused(_)), "{refused:?}");
            assert_eq!(refused.to_string(), "busy: later");
            let corrupt = crate::ipc::client::read_all(|_| {
                Ok(Outcome::StatusRecords {
                    records: vec![StatusRecord::Part {
                        text: "{".into(),
                        offset: 5,
                        last: false,
                    }],
                    next: None,
                })
            })
            .unwrap_err();
            assert!(matches!(corrupt, ClientError::Corrupt(_)), "{corrupt:?}");
            assert!(
                corrupt
                    .to_string()
                    .starts_with("a status record part starts at byte 5"),
                "{corrupt}"
            );
        }

        #[test]
        fn a_state_directory_without_a_daemon_is_unavailable() {
            let request = crate::protocol::Request::new("read", langspan_core::Command::Version);
            let error = call(Path::new("/nonexistent/langspan-state"), &request).unwrap_err();
            assert!(matches!(error, ClientError::Unavailable(_)), "{error:?}");
            assert!(
                error.to_string().starts_with("coordination unavailable"),
                "{error}"
            );
        }

        /// Answers one connection with `reply`, then reports whether a
        /// second came within 200 ms.
        fn answer_once(name: &str, reply: serde_json::Value) -> (Result<Response, String>, bool) {
            use std::io::{BufRead, BufReader};
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("ls-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            let listener = std::os::unix::net::UnixListener::bind(dir.join("daemon.sock")).unwrap();
            std::fs::set_permissions(
                dir.join("daemon.sock"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap();
            let peer = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                writeln!(&stream, "{reply}").unwrap();
                listener.set_nonblocking(true).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(200));
                listener.accept().is_ok()
            });
            let request = Request::new("read", langspan_core::Command::Version);
            let result = call(&dir, &request).map_err(|error| error.to_string());
            let asked_again = peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            (result, asked_again)
        }

        /// Review comment 4715859499: a daemon answers a request it cannot
        /// read, a frame it cannot take, or one that came too late, without
        /// the request ID, as `src/daemon.rs` does. Such an error is the
        /// answer, read before the identity check.
        #[test]
        fn an_error_without_the_request_id_is_the_answer() {
            for code in ["invalid_frame", "read_timeout"] {
                let reply = serde_json::json!({"version": PROTOCOL_VERSION, "request_id": "",
                    "replayed": false, "generation": 0, "lease_valid": null,
                    "outcome": {"type": "error", "code": code, "message": "not read"}});
                let (result, asked_again) = answer_once(code, reply);
                assert!(!asked_again, "{code} asked again");
                let response = result.unwrap();
                assert!(
                    matches!(&response.outcome, Outcome::Error { code: c, .. } if c == code),
                    "{response:?}"
                );
            }
        }

        /// Review comment 4715859499: only an error may come without the
        /// request ID; any other answer, or one naming another request,
        /// does not match the request.
        #[test]
        fn an_answer_for_another_request_is_refused() {
            for (name, id, outcome) in [
                (
                    "idless",
                    "",
                    serde_json::json!({"type": "version", "version": "x", "pid": 1}),
                ),
                (
                    "other",
                    "other",
                    serde_json::json!({"type": "error", "code": "invalid_request", "message": "m"}),
                ),
            ] {
                let reply = serde_json::json!({"version": PROTOCOL_VERSION, "request_id": id,
                    "replayed": false, "generation": 0, "lease_valid": null, "outcome": outcome});
                let (result, asked_again) = answer_once(name, reply);
                assert!(!asked_again, "{name} asked again");
                let error = result.unwrap_err();
                assert!(
                    error.contains("does not match the request identity"),
                    "{error}"
                );
            }
        }

        /// A daemon that speaks another version, or cannot read the request:
        /// the client says that setup replaces it and does not ask again.
        #[test]
        fn a_daemon_of_an_earlier_build_is_replaced_by_setup_not_asked_again() {
            for (name, version, code) in [
                ("earlier", PROTOCOL_VERSION - 1, "unsupported_version"),
                ("unread", PROTOCOL_VERSION, "invalid_request"),
            ] {
                let reply = serde_json::json!({"version": version, "request_id": "",
                    "replayed": false, "generation": 0, "lease_valid": null,
                    "outcome": {"type": "error", "code": code, "message": "not read"}});
                let (result, asked_again) = answer_once(name, reply);
                assert!(!asked_again, "{name} asked again");
                let error = result.unwrap_err();
                for part in [
                    "cannot read the request \"version\"",
                    concat!(
                        "version ",
                        env!("CARGO_PKG_VERSION"),
                        ", are different versions"
                    ),
                    "If this session started before LangSpan was updated, restart the session",
                    "run `langspan setup`, which replaces an older daemon",
                ] {
                    assert!(error.contains(part), "{name}: {error}");
                }
            }
        }
    }
}

pub use ipc::{accepts, call, call_until};
pub(crate) use ipc::{call_timeout, who_answers, who_runs};

/// Pages `full_state` reads before it gives up: far more than any real
/// history, so that a cursor that never ends cannot hold a caller forever.
const MAX_STATUS_PAGES: usize = 100_000;

/// Bytes of one record's JSON that `read_all` joins from its parts: far
/// more than any record within the core's limits.
const MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;

/// Every record of the coordinator's state, history included, read page by
/// page through `ask` as `status --all` reads it and placed back into one
/// `State`. A record given in parts is joined and then applied. A record
/// that changes between pages is read as it was when its page was; one that
/// changes while its parts are read is read again from its start. `ask`
/// answers one command; the daemon's own threads and clients share this.
pub fn read_all(
    ask: impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError>,
) -> Result<langspan_core::State, ClientError> {
    read_onto(langspan_core::State::default(), ask)
}

fn read_onto(
    mut state: langspan_core::State,
    mut ask: impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError>,
) -> Result<langspan_core::State, ClientError> {
    use langspan_core::{Command, Outcome, StatusRecord};
    let mut part = String::new();
    let mut after = None;
    for _ in 0..MAX_STATUS_PAGES {
        let (records, next) = match ask(Command::StatusRecords {
            after,
            page_bytes: None,
        })? {
            Outcome::StatusRecords { records, next } => (records, next),
            Outcome::Error { code, message } => {
                return Err(ClientError::Refused(format!("{code}: {message}")));
            }
            other => {
                return Err(corrupt(format!(
                    "unexpected reply to a status page: {other:?}"
                )));
            }
        };
        for record in records {
            let record = match record {
                StatusRecord::Part { text, offset, last } => {
                    if offset == 0 {
                        part.clear();
                    } else if u64::try_from(part.len()).ok() != Some(offset) {
                        return Err(corrupt(format!(
                            "a status record part starts at byte {offset}, but {} byte(s) of it were read; read the state again",
                            part.len()
                        )));
                    }
                    if part.len() + text.len() > MAX_RECORD_BYTES {
                        return Err(corrupt(format!(
                            "a status record is larger than {MAX_RECORD_BYTES} bytes"
                        )));
                    }
                    part.push_str(&text);
                    if !last {
                        continue;
                    }
                    let record: StatusRecord = serde_json::from_str(&std::mem::take(&mut part))
                        .map_err(|error| {
                            corrupt(format!("a status record's parts do not join: {error}"))
                        })?;
                    if matches!(record, StatusRecord::Part { .. }) {
                        return Err(corrupt("a status record part holds another part"));
                    }
                    record
                }
                record => {
                    part.clear();
                    record
                }
            };
            record.apply(&mut state).map_err(|error| {
                ClientError::Refused(format!("{}: {}", error.code, error.message))
            })?;
        }
        match next {
            Some(cursor) => after = Some(cursor),
            None => return Ok(state),
        }
    }
    Err(corrupt(format!(
        "status records did not end within {MAX_STATUS_PAGES} pages"
    )))
}

/// Asks the coordinator at `state_dir` one read-only question after another,
/// all of them before `deadline`.
pub(crate) fn asking(
    state_dir: &std::path::Path,
    deadline: std::time::Instant,
) -> impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError> {
    move |command| {
        let request = crate::protocol::Request::new("read", command);
        Ok(call_until(state_dir, &request, deadline)?.outcome)
    }
}

/// Every record of the state, as `read_all` reads it from the coordinator
/// at `state_dir`. The generation is the one the last page was answered in.
/// It costs as much as the whole history: only tests ask for it.
pub fn full_state(state_dir: &std::path::Path) -> Result<langspan_core::State, ClientError> {
    let mut generation = 0;
    let mut state = read_all(|command| {
        let response = call(state_dir, &crate::protocol::Request::new("read", command))?;
        generation = response.generation;
        Ok(response.outcome)
    })?;
    state.set_generation(generation);
    Ok(state)
}

/// Adds to `state` all records of `kinds`, named in page order, and reads no
/// others but those that share a page with them.
pub fn read_kinds(
    state: langspan_core::State,
    kinds: &[&str],
    mut ask: impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError>,
) -> Result<langspan_core::State, ClientError> {
    use langspan_core::{Command, Outcome};
    let start = |kind: &String| format!("{kind}0+0+0:");
    let mut kinds = kinds.iter().map(|kind| format!("{kind}:"));
    let mut kind = kinds.next();
    let mut first = kind.as_ref().map(start);
    read_onto(state, |mut command| {
        if let Command::StatusRecords { after, .. } = &mut command
            && first.is_some()
        {
            *after = first.take();
        }
        let mut outcome = ask(command)?;
        if let Outcome::StatusRecords { next, .. } = &mut outcome
            && let (Some(at), Some(this)) = (&*next, &kind)
            && !at.starts_with(this)
        {
            kind = kinds.next();
            *next = kind.as_ref().map(start);
        }
        Ok(outcome)
    })
}

/// The records of `kinds`, named in page order, of `names`. Each question
/// starts at the next record no page has covered yet, so what is read
/// follows the names asked about, not the length of the history.
pub fn records_of(
    kinds: &[&str],
    names: &std::collections::BTreeSet<&str>,
    mut ask: impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError>,
) -> Result<langspan_core::State, ClientError> {
    use langspan_core::{Command, Outcome, State, StatusRecord};
    let of_kind = |kind| names.iter().map(move |name| (kind, *name));
    let mut left: std::collections::VecDeque<(&str, &str)> =
        kinds.iter().copied().flat_map(of_kind).collect();
    if left.is_empty() {
        return Ok(State::default());
    }
    let mut inside_a_record = false;
    read_all(|resumed| {
        let command = match left.front() {
            Some((kind, name)) if !inside_a_record => Command::StatusRecords {
                after: Some(format!("{kind}:0+0+0:{name}")),
                page_bytes: None,
            },
            _ => resumed,
        };
        let mut outcome = ask(command)?;
        if let Outcome::StatusRecords { records, next } = &mut outcome {
            inside_a_record =
                matches!(records.last(), Some(StatusRecord::Part { last: false, .. }));
            if !inside_a_record {
                drop_covered(&mut left, next.as_deref());
                if left.is_empty() {
                    *next = None;
                }
            }
        }
        Ok(outcome)
    })
}

/// Drop from `left` the record just asked for and those up to `next`, where
/// the page ended.
fn drop_covered(left: &mut std::collections::VecDeque<(&str, &str)>, next: Option<&str>) {
    let asked = left.pop_front().map(|(kind, _)| kind);
    let Some((kind, position)) = next.and_then(|next| next.split_once(':')) else {
        return left.clear();
    };
    let key = position.split_once(':').map_or("", |(_, key)| key);
    while (left.front()).is_some_and(|(k, name)| Some(*k) == asked && (*k != kind || *name <= key))
    {
        left.pop_front();
    }
}

/// The process of each session, of every workspace, read without the rest of the state.
pub(crate) fn session_processes(
    state_dir: &std::path::Path,
    deadline: std::time::Instant,
) -> Result<Vec<langspan_core::SessionLiveness>, ClientError> {
    let ask = asking(state_dir, deadline);
    let state = read_kinds(Default::default(), &["session_liveness"], ask)?;
    Ok(state.session_liveness().values().cloned().collect())
}
