//! The coordinator's named pipe on Windows (ADR 0055), in place of the Unix
//! socket `daemon.sock`.
//!
//! [`pipe_name`] gives one name per user and state directory, so every
//! participant in a coordination domain finds the same pipe without a file
//! announcing it. [`PipeListener`] serves it. Each instance is created with a
//! protected DACL that grants the current user and SYSTEM only, and with
//! `PIPE_REJECT_REMOTE_CLIENTS`. The first instance also carries
//! `FILE_FLAG_FIRST_PIPE_INSTANCE`, so if another process already holds the
//! name, binding fails and the pipe is never shared with it. Every accepted
//! client's process is then checked to belong to the current user, as
//! `peer_is_owner` checks a socket peer on Unix. The client end, which checks
//! the server the same way, is in `pipe_client`.
//!
//! The holder of a taken name isn't identified: that would mean connecting
//! to it, which is a request to a process we don't trust.

use std::{io, os::windows::io::AsRawHandle, ptr};

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::ERROR_ACCESS_DENIED, System::Pipes::GetNamedPipeClientProcessId,
};

use crate::{
    acl::{invalid_data, sid_string},
    owner_only::{owner_only_descriptor, security_attributes},
    token::UserSid,
};

/// The protocol's largest frame, 64 KiB, sized for each direction's buffer.
const BUFFER_BYTES: u32 = 64 * 1024;

/// The pipe for one user and state directory:
/// `\\.\pipe\langspan-SID-DIGEST`, where `state_digest` is the first 16 hex
/// digits (lowercase) of the SHA-256 of the canonical state-directory path.
/// Errors of kind [`io::ErrorKind::InvalidInput`] for any other digest.
pub fn pipe_name(state_digest: &str) -> io::Result<String> {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if state_digest.len() != 16 || !state_digest.bytes().all(hex) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a state-directory digest for the pipe name is 16 lowercase hex digits",
        ));
    }
    let user = sid_string(UserSid::current()?.bytes())
        .ok_or_else(|| invalid_data("the user's SID is too short"))?;
    Ok(format!(r"\\.\pipe\langspan-{user}-{state_digest}"))
}

/// The server end of the coordinator's pipe: one instance always waits for
/// the next client.
pub struct PipeListener {
    name: String,
    user: UserSid,
    next: NamedPipeServer,
}

impl PipeListener {
    /// Creates the pipe's first instance. It must run inside a Tokio runtime
    /// with I/O enabled. Errors of kind [`io::ErrorKind::AddrInUse`] when
    /// another process already holds `name`.
    pub fn bind(name: &str) -> io::Result<Self> {
        let next = create(name, true).map_err(|error| {
            if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!(
                        "another process already holds the pipe {name}; stop the other \
                         coordinator for this state directory, then start this one again"
                    ),
                )
            } else {
                error
            }
        })?;
        Ok(Self {
            name: name.to_owned(),
            user: UserSid::current()?,
            next,
        })
    }

    /// Waits for the next client and returns its connection once the
    /// client's process is known to belong to the current user. Otherwise the
    /// client is disconnected and the error is of kind
    /// [`io::ErrorKind::PermissionDenied`]. After any error the listener can
    /// accept again.
    pub async fn accept(&mut self) -> io::Result<NamedPipeServer> {
        let connected = self.next.connect().await;
        // If the next instance can't be created, the current one stays
        // pending, and a later accept returns it if it is connected.
        let instance = std::mem::replace(&mut self.next, create(&self.name, false)?);
        connected?;
        let mut pid = 0u32;
        // SAFETY: the handle is open for the life of `instance`, and the out
        // pointer is valid.
        if unsafe { GetNamedPipeClientProcessId(instance.as_raw_handle(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error());
        }
        match UserSid::of_pid(pid) {
            Ok(user) if user == self.user => Ok(instance),
            _ => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "refused a client of {}: process {pid} isn't known to belong to this user",
                    self.name
                ),
            )),
        }
    }
}

fn create(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let descriptor = owner_only_descriptor(false)?;
    let mut attributes = security_attributes(&descriptor);
    // SAFETY: `attributes` is a valid SECURITY_ATTRIBUTES whose descriptor
    // lives until the call returns.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .in_buffer_size(BUFFER_BYTES)
            .out_buffer_size(BUFFER_BYTES)
            .create_with_security_attributes_raw(name, ptr::from_mut(&mut attributes).cast())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        is_owner_only,
        pipe_client::{connect_pipe, connect_pipe_async},
    };
    use std::{
        fs::OpenOptions,
        io::{Read, Write},
        time::{Duration, Instant},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn unique_name(tag: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!(
            r"\\.\pipe\langspan-test-{tag}-{}-{nanos}",
            std::process::id()
        )
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(20)
    }

    #[test]
    fn the_name_carries_the_users_sid_and_a_checked_digest() {
        let name = pipe_name("0123456789abcdef").unwrap();
        let user = sid_string(UserSid::current().unwrap().bytes()).unwrap();
        assert_eq!(name, format!(r"\\.\pipe\langspan-{user}-0123456789abcdef"));
        for digest in ["0123456789abcde", "0123456789ABCDEF", r"..\..\other-pipe"] {
            let error = pipe_name(digest).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{digest}");
        }
    }

    /// Real pipes between real threads: the frames, the first-instance rule
    /// and the user checks are the kernel's, so nothing in-process would
    /// stand in for them.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_frame_goes_each_way_through_an_owner_only_pipe() {
        let name = unique_name("exchange");
        let mut listener = PipeListener::bind(&name).unwrap();
        let (done, finished) = tokio::sync::oneshot::channel();
        let client_name = name.clone();
        let client = tokio::task::spawn_blocking(move || {
            let mut stream = connect_pipe(&client_name, soon()).unwrap();
            stream.write_all(b"{\"ping\":1}\n").unwrap();
            let mut reply = [0u8; 11];
            stream.read_exact(&mut reply).unwrap();
            done.send(()).unwrap();
            // The server closing its end reads as the end of the stream.
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            (reply, rest)
        });
        let mut server = listener.accept().await.unwrap();
        let mut request = [0u8; 11];
        server.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"{\"ping\":1}\n");
        server.write_all(b"{\"pong\":1}\n").await.unwrap();
        finished.await.unwrap();
        drop(server);
        let (reply, rest) = client.await.unwrap();
        assert_eq!(&reply, b"{\"pong\":1}\n");
        assert!(rest.is_empty());

        // The pipe's security descriptor, read back through a client handle.
        let probe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        assert!(is_owner_only(&probe).unwrap());
    }

    #[tokio::test]
    async fn a_second_coordinator_cannot_take_a_held_name() {
        let name = unique_name("first");
        let first = PipeListener::bind(&name).unwrap();
        let taken = PipeListener::bind(&name).err().unwrap();
        assert_eq!(taken.kind(), io::ErrorKind::AddrInUse, "{taken}");
        drop(first);
        PipeListener::bind(&name).unwrap();
    }

    #[test]
    fn a_client_finds_no_coordinator_where_none_listens() {
        let error = connect_pipe(&unique_name("absent"), soon()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    }

    /// `lsass` serves this pipe on every Windows version as SYSTEM, which the
    /// test runner isn't: the client's check of the server's user refuses it.
    #[test]
    fn a_pipe_served_by_another_user_is_refused() {
        let error = connect_pipe(r"\\.\pipe\lsass", soon()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        // Our refusal, not the kernel's: an OS error carries its code.
        assert_eq!(error.raw_os_error(), None, "{error}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_with_no_reply_stops_at_the_deadline() {
        let name = unique_name("deadline");
        let mut listener = PipeListener::bind(&name).unwrap();
        let client_name = name.clone();
        let client = tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let mut stream =
                connect_pipe(&client_name, started + Duration::from_millis(500)).unwrap();
            let error = stream.read(&mut [0u8; 16]).unwrap_err();
            (error, started.elapsed())
        });
        let server = listener.accept().await.unwrap();
        let (error, waited) = client.await.unwrap();
        drop(server);
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        // A deadline can't pass early, whatever the load.
        assert!(waited >= Duration::from_millis(450), "{waited:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_async_client_exchanges_frames_through_an_owner_only_pipe() {
        let name = unique_name("async-exchange");
        let mut listener = PipeListener::bind(&name).unwrap();
        let (done, finished) = tokio::sync::oneshot::channel();
        let client_name = name.clone();
        let client = tokio::spawn(async move {
            let mut stream = connect_pipe_async(&client_name, soon()).await.unwrap();
            stream.write_all(b"{\"ping\":1}\n").await.unwrap();
            let mut reply = [0u8; 11];
            stream.read_exact(&mut reply).await.unwrap();
            done.send(()).unwrap();
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).await.unwrap();
            (reply, rest)
        });
        let mut server = listener.accept().await.unwrap();
        let mut request = [0u8; 11];
        server.read_exact(&mut request).await.unwrap();
        assert_eq!(&request, b"{\"ping\":1}\n");
        server.write_all(b"{\"pong\":1}\n").await.unwrap();
        finished.await.unwrap();
        drop(server);
        let (reply, rest) = client.await.unwrap();
        assert_eq!(&reply, b"{\"pong\":1}\n");
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn an_async_client_finds_no_coordinator_where_none_listens() {
        let error = connect_pipe_async(&unique_name("async-absent"), soon())
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    }

    /// `lsass` serves this pipe on every Windows version as SYSTEM, which the
    /// test runner isn't: the async client applies the same server-owner check
    /// as `connect_pipe` and refuses it.
    #[tokio::test]
    async fn an_async_client_refuses_a_pipe_served_by_another_user() {
        let error = connect_pipe_async(r"\\.\pipe\lsass", soon())
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        assert_eq!(error.raw_os_error(), None, "{error}");
    }

    #[tokio::test]
    async fn an_async_client_stops_at_a_past_deadline() {
        let error = connect_pipe_async(&unique_name("async-past"), Instant::now())
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    }
}
