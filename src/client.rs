//! Synchronous local IPC used by the CLI and MCP adapter.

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

/// Calls to the coordinator's local endpoint: its Unix socket, or on
/// Windows its named pipe (ADR 0055).
mod ipc {
    use super::{ClientError, corrupt};
    use crate::protocol::{Capabilities, PROTOCOL_VERSION, Request, Response, encode, read_frame};
    use langspan_core::{ErrorCode, Outcome};
    #[cfg(unix)]
    use rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        io::Errno,
        net::{self, AddressFamily, SocketAddrUnix, SocketType},
    };
    #[cfg(unix)]
    use std::os::unix::net::UnixStream;
    use std::{
        io::{self, BufRead, BufReader, Read, Write},
        path::Path,
        time::{Duration, Instant},
    };

    const CALL_TIMEOUT: Duration = Duration::from_secs(5);

    pub fn call(state_dir: &Path, request: &Request) -> Result<Response, ClientError> {
        call_until(state_dir, request, Instant::now() + CALL_TIMEOUT)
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
        // Owner and agent text is redacted here, before it leaves the client.
        let mut request = request.clone();
        crate::text::redact::redact_command(&mut request.command);
        let (mut response, granted) = exchange(state_dir, &request, deadline)?;
        if let Some((version, named)) = fallback_target(&request, &response, granted) {
            let capabilities = Capabilities::negotiate(version, named.as_deref());
            if !crate::protocol::fits_with(capabilities, &request.command) {
                return Err(ClientError::Refused(crate::protocol::unfit(
                    version,
                    &request.command,
                )));
            }
            request.version = version;
            request.capabilities = named;
            crate::protocol::for_capabilities(capabilities, &mut request.command);
            response = exchange(state_dir, &request, deadline)?.0;
        }
        if response.version != request.version {
            return Err(corrupt(
                "daemon response does not match the request identity or protocol version",
            ));
        }
        Ok(response)
    }

    /// A daemon refuses a request it cannot read before it reads the
    /// command (ADR 0037), so the same request asked again cannot take
    /// effect twice. A daemon of an earlier build refuses this version,
    /// or the `capabilities` it does not know, in its own version: it is
    /// asked again in that version, naming none. One of this version
    /// that cannot read the request names the capabilities it granted:
    /// it is asked again with those.
    fn fallback_target(
        request: &Request,
        response: &Response,
        granted: Option<Vec<String>>,
    ) -> Option<(u16, Option<Vec<String>>)> {
        let refused = matches!(&response.outcome, Outcome::Error { code, .. }
            if code == ErrorCode::UnsupportedVersion.as_str()
                || code == ErrorCode::InvalidRequest.as_str());
        if !refused || request.version != PROTOCOL_VERSION {
            None
        } else if response.version < PROTOCOL_VERSION && crate::protocol::answers(response.version)
        {
            Some((response.version, None))
        } else if response.version == PROTOCOL_VERSION && granted.is_some() {
            Some((response.version, granted))
        } else {
            None
        }
    }

    fn decode_response(
        frame: &[u8],
        request_id: &str,
    ) -> Result<(Response, Option<Vec<String>>), ClientError> {
        let mut value: serde_json::Value = serde_json::from_slice(frame).map_err(corrupt)?;
        // A response's fields this build does not know, such as how many
        // events a later daemon left out (`withheld`), are ignored as it is
        // read (`tolerant_responses`).
        let granted = match value
            .as_object_mut()
            .and_then(|f| f.shift_remove("capabilities"))
        {
            Some(names) => Some(serde_json::from_value::<Vec<String>>(names).map_err(corrupt)?),
            None => None,
        };
        let response: Response = serde_json::from_value(value).map_err(corrupt)?;
        // A daemon answers a request it could not read (or a frame it did
        // not take) without the request ID, as an error: it never reached
        // the command, so nothing took effect and the error is the answer.
        let unread =
            response.request_id.is_empty() && matches!(response.outcome, Outcome::Error { .. });
        if response.request_id != request_id && !unread {
            return Err(corrupt(
                "daemon response does not match the request identity or protocol version",
            ));
        }
        Ok((response, granted))
    }

    /// One request and its answer, in the request's version, with the
    /// capabilities the answer names when the daemon granted fewer than the
    /// request named.
    fn exchange(
        state_dir: &Path,
        request: &Request,
        deadline: Instant,
    ) -> Result<(Response, Option<Vec<String>>), ClientError> {
        let bytes = encode(request).map_err(|e| ClientError::Refused(e.to_string()))?;
        crate::local::check_endpoint(state_dir).map_err(|error| {
            ClientError::Unavailable(format!(
                "coordination unavailable: {error}; start `langspan daemon --state-dir <dir>`"
            ))
        })?;
        let (endpoint, stream) = connect_endpoint(state_dir, deadline);
        let stream = stream.map_err(|error| {
            let message = format!(
                "coordination unavailable at {endpoint}: {error}; start `langspan daemon --state-dir <dir>`"
            );
            lost(&error, message)
        })?;
        // A coordinator that stops during the call resets or closes the
        // connection. That is the same unavailability as a refused connect,
        // except the request may already be recorded, so the retry must reuse
        // its request ID.
        let frame = with_deadline(stream, deadline)
            .and_then(|mut stream| {
                stream.write_all(&bytes)?;
                read_frame(stream)
            })
            .map_err(|error| {
                let message = format!(
                    "coordination unavailable at {endpoint}: {error}; once `langspan daemon --state-dir <dir>` is running, retry with the same request_id"
                );
                lost(&error, message)
            })?;
        let decoded = decode_response(&frame, &request.request_id)?;
        remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
        Ok(decoded)
    }

    #[cfg(unix)]
    type BatchStream = DeadlineStream;
    #[cfg(windows)]
    type BatchStream = langspan_windows::PipeStream;

    #[cfg(unix)]
    fn set_stream_deadline(stream: &mut BatchStream, deadline: Instant) {
        stream.deadline = deadline;
    }

    #[cfg(windows)]
    fn set_stream_deadline(_stream: &mut BatchStream, _deadline: Instant) {}

    fn read_buffered_frame<R: Read>(reader: &mut BufReader<R>) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        loop {
            let chunk = reader.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            let limit = (crate::protocol::MAX_FRAME_BYTES + 1).saturating_sub(bytes.len());
            let take = chunk.len().min(limit);
            let window = chunk.get(..take).unwrap_or_default();
            if let Some(pos) = window.iter().position(|&b| b == b'\n') {
                let end = pos + 1;
                bytes.extend_from_slice(window.get(..end).unwrap_or_default());
                reader.consume(end);
                break;
            }
            bytes.extend_from_slice(window);
            reader.consume(take);
            if bytes.len() > crate::protocol::MAX_FRAME_BYTES {
                break;
            }
        }
        if bytes.len() > crate::protocol::MAX_FRAME_BYTES || bytes.last() != Some(&b'\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "expected one newline-terminated JSON frame of at most 64 KiB",
            ));
        }
        Ok(bytes)
    }

    /// Result of opening a single-transaction batched connection (#963).
    pub(crate) enum BatchOpen {
        Ready(Batch),
        /// An earlier daemon rejected `begin_batch`; fall back to one
        /// connection per request.
        Unsupported,
    }

    /// One open coordinator connection whose requests share a single SQLite
    /// transaction committed once by [`Batch::commit`] (or rolled back on drop).
    pub(crate) struct Batch {
        endpoint: String,
        reader: BufReader<BatchStream>,
    }

    impl Batch {
        pub(crate) fn open(state_dir: &Path, deadline: Instant) -> Result<BatchOpen, ClientError> {
            remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
            crate::local::check_endpoint(state_dir).map_err(|error| {
                ClientError::Unavailable(format!(
                    "coordination unavailable: {error}; start `langspan daemon --state-dir <dir>`"
                ))
            })?;
            let (endpoint, stream) = connect_endpoint(state_dir, deadline);
            let stream = stream.map_err(|error| {
                let message = format!(
                    "coordination unavailable at {endpoint}: {error}; start `langspan daemon --state-dir <dir>`"
                );
                lost(&error, message)
            })?;
            let stream = with_deadline(stream, deadline).map_err(|error| {
                let message = format!(
                    "coordination unavailable at {endpoint}: {error}; once `langspan daemon --state-dir <dir>` is running, retry with the same request_id"
                );
                lost(&error, message)
            })?;
            let mut reader = BufReader::new(stream);
            let frame = reader
                .get_mut()
                .write_all(b"{\"type\":\"begin_batch\"}\n")
                .and_then(|()| read_buffered_frame(&mut reader))
                .map_err(|error| {
                    let message = format!(
                        "coordination unavailable at {endpoint}: {error}; once `langspan daemon --state-dir <dir>` is running, retry with the same request_id"
                    );
                    lost(&error, message)
                })?;
            let value: serde_json::Value = serde_json::from_slice(&frame).map_err(corrupt)?;
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("batch_ready") => Ok(BatchOpen::Ready(Self { endpoint, reader })),
                Some("batch_error") => Err(batch_error_from(&value)),
                _ => {
                    let unsupported = value
                        .pointer("/outcome/code")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|code| {
                            code == ErrorCode::InvalidRequest.as_str()
                                || code == ErrorCode::UnsupportedVersion.as_str()
                        });
                    if unsupported {
                        Ok(BatchOpen::Unsupported)
                    } else {
                        Err(corrupt("unexpected coordinator reply to begin_batch"))
                    }
                }
            }
        }

        pub(crate) fn call_until(
            &mut self,
            request: &Request,
            deadline: Instant,
        ) -> Result<Response, ClientError> {
            remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
            let mut request = request.clone();
            crate::text::redact::redact_command(&mut request.command);
            let (mut response, granted) = self.exchange_one(&request, deadline)?;
            if let Some((version, named)) = fallback_target(&request, &response, granted) {
                let capabilities = Capabilities::negotiate(version, named.as_deref());
                if !crate::protocol::fits_with(capabilities, &request.command) {
                    return Err(ClientError::Refused(crate::protocol::unfit(
                        version,
                        &request.command,
                    )));
                }
                request.version = version;
                request.capabilities = named;
                crate::protocol::for_capabilities(capabilities, &mut request.command);
                response = self.exchange_one(&request, deadline)?.0;
            }
            if response.version != request.version {
                return Err(corrupt(
                    "daemon response does not match the request identity or protocol version",
                ));
            }
            Ok(response)
        }

        fn exchange_one(
            &mut self,
            request: &Request,
            deadline: Instant,
        ) -> Result<(Response, Option<Vec<String>>), ClientError> {
            let bytes = encode(request).map_err(|e| ClientError::Refused(e.to_string()))?;
            set_stream_deadline(self.reader.get_mut(), deadline);
            let frame = self
                .reader
                .get_mut()
                .write_all(&bytes)
                .and_then(|()| read_buffered_frame(&mut self.reader))
                .map_err(|error| {
                    let message = format!(
                        "coordination unavailable at {}: {error}; once `langspan daemon --state-dir <dir>` is running, retry with the same request_id",
                        self.endpoint
                    );
                    lost(&error, message)
                })?;
            let decoded = decode_response(&frame, &request.request_id)?;
            remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
            Ok(decoded)
        }

        pub(crate) fn commit(mut self, deadline: Instant) -> Result<u64, ClientError> {
            remaining(deadline).map_err(|e| lost(&e, e.to_string()))?;
            set_stream_deadline(self.reader.get_mut(), deadline);
            let frame = self
                .reader
                .get_mut()
                .write_all(b"{\"type\":\"commit_batch\"}\n")
                .and_then(|()| read_buffered_frame(&mut self.reader))
                .map_err(|error| {
                    let message = format!(
                        "coordination unavailable at {}: {error}; once `langspan daemon --state-dir <dir>` is running, retry with the same request_id",
                        self.endpoint
                    );
                    lost(&error, message)
                })?;
            let value: serde_json::Value = serde_json::from_slice(&frame).map_err(corrupt)?;
            match value.get("type").and_then(serde_json::Value::as_str) {
                Some("batch_committed") => value
                    .get("commits")
                    .and_then(serde_json::Value::as_u64)
                    .ok_or_else(|| corrupt("batch_committed reply missing commit count")),
                Some("batch_error") => Err(batch_error_from(&value)),
                _ => Err(corrupt("unexpected coordinator reply to commit_batch")),
            }
        }
    }

    fn batch_error_from(value: &serde_json::Value) -> ClientError {
        let code = value
            .get("code")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("storage_error");
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("batch failed")
            .to_owned();
        if code == ErrorCode::CoordinationUnavailable.as_str() {
            ClientError::Unavailable(message)
        } else {
            ClientError::Refused(format!("{code}: {message}"))
        }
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

    #[cfg(unix)]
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
    /// listen backlog, busy pipe or stalled daemon answers "no" in time.
    pub fn accepts(state_dir: &Path, deadline: Instant) -> bool {
        crate::local::check_endpoint(state_dir).is_ok()
            && connect_endpoint(state_dir, deadline).1.is_ok()
    }

    /// Where the coordinator of `state_dir` listens, as messages name it,
    /// and a connection to it made before `deadline`.
    #[cfg(unix)]
    fn connect_endpoint(state_dir: &Path, deadline: Instant) -> (String, io::Result<UnixStream>) {
        let socket = state_dir.join("daemon.sock");
        let stream = connect(&socket, deadline);
        (socket.display().to_string(), stream)
    }

    /// Where the coordinator of `state_dir` listens, as messages name it,
    /// and a connection to it made before `deadline`. The pipe refuses a
    /// server of another user (`connect_pipe`).
    #[cfg(windows)]
    fn connect_endpoint(
        state_dir: &Path,
        deadline: Instant,
    ) -> (String, io::Result<langspan_windows::PipeStream>) {
        match crate::local::pipe_name(state_dir) {
            Ok(name) => {
                let stream = langspan_windows::connect_pipe(&name, deadline);
                (name, stream)
            }
            Err(error) => (
                state_dir.display().to_string(),
                Err(io::Error::other(error.to_string())),
            ),
        }
    }

    /// `stream`, with each read and write stopping at `deadline`.
    #[cfg(unix)]
    fn with_deadline(stream: UnixStream, deadline: Instant) -> io::Result<DeadlineStream> {
        DeadlineStream::new(stream, deadline)
    }

    /// `stream`, whose reads and writes already stop at the deadline it was
    /// connected with.
    #[cfg(windows)]
    fn with_deadline(
        stream: langspan_windows::PipeStream,
        deadline: Instant,
    ) -> io::Result<langspan_windows::PipeStream> {
        remaining(deadline)?;
        Ok(stream)
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
    struct DeadlineStream {
        stream: UnixStream,
        deadline: Instant,
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
    impl Read for DeadlineStream {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.perform(PollFlags::IN, |stream| stream.read(buffer))
        }
    }

    #[cfg(unix)]
    impl Write for DeadlineStream {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.perform(PollFlags::OUT, |stream| stream.write(buffer))
        }

        fn flush(&mut self) -> io::Result<()> {
            self.perform(PollFlags::OUT, Write::flush)
        }
    }

    /// These stand in for the coordinator with a Unix socket of their own.
    #[cfg(all(test, unix))]
    mod tests {
        use super::*;

        /// What a daemon of v0.9.1 or earlier answers a request it cannot
        /// read, word for word (`src/daemon.rs` at those tags). From v0.10.0
        /// the daemon names its protocol range instead (#340); these tests
        /// stand in for the earlier builds, so they keep the old text.
        const EARLIER_BUILD_UNREADABLE: &str =
            "expected a typed version 1 request; unknown fields are rejected";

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
            // Load can lengthen this wait, so there is no scheduling-sensitive
            // upper latency assertion.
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
            // A coordinator that goes away after the connect: it accepts,
            // then closes without answering.
            let peer = std::thread::spawn(move || drop(listener.accept().unwrap()));
            let request = crate::protocol::Request::new("read", langspan_core::Command::Dashboard);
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
            let request = crate::protocol::Request::new("read", langspan_core::Command::Dashboard);
            let error =
                call_until(Path::new("/nonexistent"), &request, Instant::now()).unwrap_err();
            assert!(matches!(error, ClientError::TimedOut(_)), "{error:?}");
            assert_eq!(
                error.to_string(),
                "coordination I/O deadline elapsed; retry with the same request_id"
            );
        }

        #[test]
        fn a_status_too_large_for_a_frame_is_read_from_its_records() {
            // 29 November 2026: the dogfood coordinator's status no longer
            // fitted a frame, so `land` and `status` refused before starting.
            use langspan_core::{Command, ErrorCode, Outcome, StatusRecord, Workspace};
            let workspace = Workspace {
                workspace_id: "app".into(),
                root: "/w".into(),
                verified_overlaps: Vec::new(),
            };
            let mut asked = Vec::new();
            let (state, summary) = crate::client::status_with(
                |command| {
                    asked.push(format!("{command:?}"));
                    Ok(match command {
                        Command::Status => Outcome::Error {
                            code: ErrorCode::ResponseTooLarge.as_str().into(),
                            message: "response exceeds 64 KiB".into(),
                        },
                        _ => Outcome::StatusRecords {
                            records: vec![StatusRecord::Workspace {
                                key: "app".into(),
                                workspace: workspace.clone(),
                            }],
                            next: None,
                        },
                    })
                },
                &["workspaces"],
            )
            .unwrap();
            assert_eq!(state.workspaces.get("app"), Some(&workspace));
            assert!(summary.omitted.is_empty());
            assert_eq!(asked.len(), 2, "{asked:?}");
            // Any other refusal is still the caller's error.
            let refused = crate::client::status_with(
                |_| {
                    Ok(Outcome::Error {
                        code: "busy".into(),
                        message: "later".into(),
                    })
                },
                &[],
            )
            .unwrap_err();
            assert_eq!(refused.to_string(), "busy: later");
        }

        #[test]
        fn a_refused_status_page_is_told_from_an_unreadable_one() {
            use langspan_core::{Outcome, StatusRecord};
            let refused = crate::client::read_all(|_| {
                Ok(Outcome::Error {
                    code: "busy".into(),
                    message: "later".into(),
                })
            })
            .unwrap_err();
            assert!(matches!(refused, ClientError::Refused(_)), "{refused:?}");
            assert_eq!(refused.to_string(), "busy: later");
            let corrupt = crate::client::read_all(|_| {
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
            let request = crate::protocol::Request::new("read", langspan_core::Command::Dashboard);
            let error = call(Path::new("/nonexistent/langspan-state"), &request).unwrap_err();
            assert!(matches!(error, ClientError::Unavailable(_)), "{error:?}");
            assert!(
                error.to_string().starts_with("coordination unavailable"),
                "{error}"
            );
        }

        /// Roadmap D7 (review comment 4707749784), H9 (review comment
        /// 4711096877) and issue #222 (review comments 4711375982 and
        /// 4712860167), roadmap A11 (review comment 4714078108): a daemon
        /// of an earlier build answers only protocol version 3, or only up
        /// to 4, 5, 6 (roadmap F5's build), 7 (issue #222's), 8 (issue
        /// #262's) or 9 (roadmap E1's). It refuses this build's version in
        /// its own, as that build does, and the client asks again once in
        /// that version, with the same request, and reads that answer.
        #[test]
        fn a_daemon_of_an_earlier_build_is_asked_again_in_its_version() {
            for version in [
                crate::protocol::OLDEST_PROTOCOL_VERSION,
                crate::protocol::PROTOCOL_VERSION_4,
                crate::protocol::PROTOCOL_VERSION_5,
                crate::protocol::PROTOCOL_VERSION_6,
                crate::protocol::PROTOCOL_VERSION_7,
                crate::protocol::PROTOCOL_VERSION_8,
                crate::protocol::PROTOCOL_VERSION_9,
            ] {
                ask_an_earlier_daemon(version);
            }
        }

        /// A daemon of this build's version (roadmap A11's 10) answers a
        /// briefing of changes only as it is asked, once, with
        /// `changes_only` kept. A daemon of version 9 is asked again in its
        /// version, still for changes only
        /// (`a_daemon_of_an_earlier_build_is_asked_again_in_its_version`).
        #[test]
        fn a_daemon_of_this_version_is_asked_once_for_changes_only() {
            use std::io::{BufRead, BufReader};
            use std::os::unix::fs::PermissionsExt;
            let version = crate::protocol::PROTOCOL_VERSION;
            let dir = std::env::temp_dir().join(format!("ls-current-{}", std::process::id()));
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
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                let reply = serde_json::json!({"version": version, "request_id": request["request_id"],
                    "replayed": false, "generation": 1, "lease_valid": null,
                    "outcome": {"type": "error", "code": "answered", "message": "in its version"}});
                writeln!(&stream, "{reply}").unwrap();
                // A second request would be accepted here; none may come.
                listener.set_nonblocking(true).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(200));
                (request, listener.accept().is_ok())
            });
            let request = crate::protocol::Request::new(
                "read",
                langspan_core::Command::Brief {
                    session_id: "s".into(),
                    max_peers: 8,
                    deliver: true,
                    mid_turn: false,
                    left: Vec::new(),
                    recent: false,
                    recent_window_ms: None,
                    mcp: false,
                    changes_only: true,
                    confirm: false,
                    remote_messages: false,
                },
            )
            .with_version(version);
            let response = call(&dir, &request).unwrap();
            let (asked, asked_again) = peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert!(!asked_again, "asked again of a daemon of this version");
            assert_eq!(asked["version"], version);
            assert_eq!(asked["command"]["changes_only"], true);
            assert_eq!(response.version, version);
            assert!(
                matches!(&response.outcome, Outcome::Error { code, .. } if code == "answered"),
                "{response:?}"
            );
        }

        /// Review comment 4712442596: a request to record a rebased landing
        /// is not sent again to a daemon of version 5 or earlier, which
        /// could not read it; the error says to restart the daemon.
        #[test]
        fn a_rebased_landing_is_not_sent_again_to_an_earlier_daemon() {
            use std::io::{BufRead, BufReader};
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("ls-unfit-{}", std::process::id()));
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
                let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                let reply = serde_json::json!({"version": 5, "request_id": request["request_id"],
                    "replayed": false, "generation": 1, "lease_valid": null,
                    "outcome": {"type": "error", "code": "unsupported_version", "message": "older"}});
                writeln!(&stream, "{reply}").unwrap();
                // A second request would be accepted here; none may come.
                listener.set_nonblocking(true).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(200));
                listener.accept().is_ok()
            });
            let request = crate::protocol::Request::new(
                "land",
                langspan_core::Command::RecordLanding {
                    workspace_id: "app".into(),
                    onto: "main".into(),
                    commit_oid: "c".repeat(40),
                    tree_oid: "d".repeat(40),
                    inputs: vec!["e".repeat(40)],
                    check_id: "check".into(),
                    rebased: vec![langspan_core::Rewritten {
                        from: "e".repeat(40),
                        to: "c".repeat(40),
                    }],
                    adapted: Vec::new(),
                },
            );
            let error = call(&dir, &request).unwrap_err().to_string();
            let asked_again = peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert!(!asked_again, "sent again in version 5");
            assert!(
                error.contains("protocol version 5") && error.contains("restart the daemon"),
                "{error}"
            );
        }

        /// ADR 0037: a daemon of this version that cannot read a request
        /// names the capabilities it granted, and is asked again once with
        /// those, the command reshaped to them: here a check recorded
        /// without the findings of a capability it lacks (issue #265).
        #[test]
        fn a_daemon_granting_fewer_capabilities_is_asked_again_with_those() {
            use std::io::{BufRead, BufReader};
            use std::os::unix::fs::PermissionsExt;
            let version = PROTOCOL_VERSION;
            let dir = std::env::temp_dir().join(format!("ls-granted-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            let listener = std::os::unix::net::UnixListener::bind(dir.join("daemon.sock")).unwrap();
            std::fs::set_permissions(
                dir.join("daemon.sock"),
                std::fs::Permissions::from_mode(0o600),
            )
            .unwrap();
            let granted: Vec<String> = Capabilities::ALL
                .names()
                .into_iter()
                .filter(|name| name != "symbol_findings")
                .collect();
            let known = granted.clone();
            let peer = std::thread::spawn(move || {
                let mut asked = Vec::new();
                for _ in 0..2 {
                    let (stream, _) = listener.accept().unwrap();
                    let mut line = String::new();
                    BufReader::new(&stream).read_line(&mut line).unwrap();
                    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let mut reply = serde_json::json!({"version": version, "request_id": request["request_id"],
                        "replayed": false, "generation": 1, "lease_valid": null,
                        "outcome": {"type": "error", "code": "answered", "message": "read"}});
                    if request["command"].get("symbol_findings").is_some() {
                        // As the daemon answers a request it cannot read:
                        // without its request ID (review comment 4715859499).
                        reply["request_id"] = serde_json::json!("");
                        reply["generation"] = serde_json::json!(0);
                        reply["outcome"] = serde_json::json!({"type": "error", "code": "invalid_request",
                            "message": EARLIER_BUILD_UNREADABLE});
                        reply["capabilities"] = serde_json::json!(known);
                    }
                    writeln!(&stream, "{reply}").unwrap();
                    asked.push(request);
                }
                asked
            });
            let mut wire: serde_json::Value =
                serde_json::from_slice(include_bytes!("../fixtures/record-check-command-v10.json"))
                    .unwrap();
            wire["command"]["symbol_findings"] = serde_json::json!({"findings": [], "more": 0,
                "files_indexed": 1, "files_skipped": 0});
            let command = serde_json::from_value(wire["command"].clone()).unwrap();
            let request = Request::new("record", command);
            let response = call(&dir, &request).unwrap();
            let asked = peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(
                asked[0]["capabilities"],
                serde_json::json!(Capabilities::OWN.names())
            );
            assert_eq!(asked[1]["capabilities"], serde_json::json!(granted));
            assert_eq!(asked[1]["version"], version);
            let mut without = asked[0]["command"].clone();
            without
                .as_object_mut()
                .unwrap()
                .shift_remove("symbol_findings");
            assert_eq!(asked[1]["command"], without);
            assert!(
                matches!(&response.outcome, Outcome::Error { code, .. } if code == "answered"),
                "{response:?}"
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
            let request = Request::new("read", langspan_core::Command::Dashboard);
            let result = call(&dir, &request).map_err(|error| error.to_string());
            let asked_again = peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            (result, asked_again)
        }

        /// Review comment 4715859499: a daemon answers a request it cannot
        /// read, a frame it cannot take, or one that came too late, without
        /// the request ID, as `src/daemon.rs` does. Such an error is the
        /// answer, read before the identity check, and only a refusal of
        /// the version or the request asks again.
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

        fn ask_an_earlier_daemon(version: u16) {
            use std::io::{BufRead, BufReader};
            use std::os::unix::fs::PermissionsExt;
            let dir =
                std::env::temp_dir().join(format!("ls-earlier-{version}-{}", std::process::id()));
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
                let mut asked = Vec::new();
                for _ in 0..2 {
                    let (stream, _) = listener.accept().unwrap();
                    let mut line = String::new();
                    BufReader::new(&stream).read_line(&mut line).unwrap();
                    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                    // It reads requests with `deny_unknown_fields`, as
                    // every earlier build does, and answers one it cannot
                    // read without its request ID (review comment
                    // 4715859499).
                    let unread = request.get("capabilities").is_some();
                    let outcome = if unread {
                        serde_json::json!({"type": "error", "code": "invalid_request",
                            "message": EARLIER_BUILD_UNREADABLE})
                    } else if request["version"] == version {
                        serde_json::json!({"type": "error", "code": "answered", "message": "in its version"})
                    } else {
                        serde_json::json!({"type": "error", "code": "unsupported_version",
                            "message": "expected another protocol version; restart the daemon after upgrading LangSpan"})
                    };
                    let id = if unread {
                        serde_json::json!("")
                    } else {
                        request["request_id"].clone()
                    };
                    let reply = serde_json::json!({"version": version, "request_id": id,
                        "replayed": false, "generation": 1, "lease_valid": null, "outcome": outcome});
                    writeln!(&stream, "{reply}").unwrap();
                    asked.push(request);
                }
                asked
            });
            let request = crate::protocol::Request::new(
                "read",
                langspan_core::Command::Brief {
                    session_id: "s".into(),
                    max_peers: 8,
                    deliver: true,
                    mid_turn: false,
                    left: Vec::new(),
                    recent: false,
                    recent_window_ms: None,
                    mcp: false,
                    changes_only: true,
                    confirm: false,
                    remote_messages: false,
                },
            );
            let response = call(&dir, &request).unwrap();
            let asked = peer.join().unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
            assert_eq!(
                asked
                    .iter()
                    .map(|r| r["version"].clone())
                    .collect::<Vec<_>>(),
                [
                    serde_json::json!(crate::protocol::PROTOCOL_VERSION),
                    serde_json::json!(version)
                ]
            );
            // The same request, except that a briefing of changes only,
            // which a daemon before version 7 cannot read, is asked of it
            // as the full view (review follow-up #259). A daemon of version
            // 7 or later, which gives changes only, is asked for them still.
            assert_eq!(asked[0]["command"]["changes_only"], true);
            assert!(asked[0].get("capabilities").is_some());
            assert!(asked[1].get("capabilities").is_none(), "{}", asked[1]);
            if version >= crate::protocol::PROTOCOL_VERSION_7 {
                assert_eq!(asked[0]["command"], asked[1]["command"]);
            } else {
                let mut full = asked[0]["command"].clone();
                full.as_object_mut().unwrap().shift_remove("changes_only");
                assert_eq!(full, asked[1]["command"]);
            }
            assert_eq!(asked[1]["request_id"], "read");
            assert_eq!(response.version, version);
            assert!(
                matches!(&response.outcome, Outcome::Error { code, .. } if code == "answered"),
                "{response:?}"
            );
        }
    }
}

pub(crate) use ipc::{Batch, BatchOpen};
pub use ipc::{accepts, call, call_until};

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
    mut ask: impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError>,
) -> Result<langspan_core::State, ClientError> {
    use langspan_core::{Command, Outcome, StatusRecord};
    let mut state = langspan_core::State::default();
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
                // A record begun on the last page that is now given whole
                // changed meanwhile; the whole one is current.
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

/// One read-only request to the coordinator at `state_dir`, as `ask` gives
/// it to `read_all` and `status_with`. The generation it was answered in is
/// kept in `generation`.
fn read(
    state_dir: &std::path::Path,
    generation: &mut u64,
    command: langspan_core::Command,
) -> Result<langspan_core::Outcome, ClientError> {
    let response = call(state_dir, &crate::protocol::Request::new("read", command))?;
    *generation = response.generation;
    Ok(response.outcome)
}

/// Every record of the state, as `read_all` reads it from the coordinator
/// at `state_dir`. The generation is the one the last page was answered in.
pub fn full_state(state_dir: &std::path::Path) -> Result<langspan_core::State, ClientError> {
    let mut generation = 0;
    let mut state = read_all(|command| read(state_dir, &mut generation, command))?;
    state.set_generation(generation);
    Ok(state)
}

/// The bounded status view, with each part named in `needed` complete: if
/// the view left one out to fit a frame, it is read back from every record
/// (`read_all`). A caller that decides from one of these parts (a retry's
/// earlier landing, a workspace's scan) names it here rather than trusting
/// a view that may have left it out. Names are those of
/// `StatusSummary::omitted`. A coordinator whose view does not fit a frame
/// even so refuses it as too large; then every record is read instead.
pub fn status_with(
    mut ask: impl FnMut(langspan_core::Command) -> Result<langspan_core::Outcome, ClientError>,
    needed: &[&str],
) -> Result<(langspan_core::State, langspan_core::StatusSummary), ClientError> {
    use langspan_core::{Command, ErrorCode, Outcome};
    let (mut view, mut summary) = match ask(Command::Status)? {
        Outcome::Status { state, summary } => (state, summary.unwrap_or_default()),
        Outcome::Error { code, .. } if code == ErrorCode::ResponseTooLarge.as_str() => {
            return Ok((read_all(&mut ask)?, Default::default()));
        }
        Outcome::Error { code, message } => {
            return Err(ClientError::Refused(format!("{code}: {message}")));
        }
        other => return Err(corrupt(format!("unexpected reply to status: {other:?}"))),
    };
    if summary
        .omitted
        .iter()
        .any(|name| needed.contains(&name.as_str()))
    {
        let full = read_all(&mut ask)?;
        langspan_core::restore_status(&mut view, &mut summary, &full, needed);
    }
    Ok((view, summary))
}

/// `status_with` from the coordinator at `state_dir`.
pub fn status_from(
    state_dir: &std::path::Path,
    needed: &[&str],
) -> Result<(langspan_core::State, langspan_core::StatusSummary), ClientError> {
    let mut generation = 0;
    status_with(|command| read(state_dir, &mut generation, command), needed)
}
