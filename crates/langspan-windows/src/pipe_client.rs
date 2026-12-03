//! The client end of the coordinator's named pipe (ADR 0055).
//!
//! [`connect_pipe`] and [`connect_pipe_async`] open the pipe, waiting while
//! every instance is busy, and refuse a server whose process doesn't belong to
//! the current user. Every user can see pipe names, so another user could
//! create the name first; this check is what stops that. The pipe is opened at
//! the identification impersonation level, so the server can learn who the
//! client is but can't act as the client. Synchronous reads and writes are
//! overlapped, so each one stops at the connection's deadline, as the Unix
//! client's do.

use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    ptr,
    time::{Duration, Instant},
};

use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY,
            GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, ReadFile, SECURITY_IDENTIFICATION,
            SECURITY_SQOS_PRESENT, WriteFile,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW},
            Threading::{CreateEventW, INFINITE, WaitForSingleObject},
        },
    },
    core::BOOL,
};

use crate::{owner_only::wide, token::UserSid};

/// Wait between retries while every pipe instance is busy during an async open.
const BUSY_RETRY: Duration = Duration::from_millis(20);

/// A connection to the coordinator. Each read and write stops at the
/// deadline given to [`connect_pipe`], with an error of kind
/// [`io::ErrorKind::TimedOut`]. The server closing its end reads as the end
/// of the stream.
pub struct PipeStream {
    pipe: OwnedHandle,
    /// Signaled when an overlapped operation completes.
    event: OwnedHandle,
    deadline: Instant,
}

/// Connects to the pipe `name` before `deadline`. Errors are of kind
/// [`io::ErrorKind::NotFound`] when no coordinator serves the name,
/// [`io::ErrorKind::TimedOut`] when every instance stays busy until the
/// deadline, and [`io::ErrorKind::PermissionDenied`] when the server's process
/// isn't known to belong to the current user.
pub fn connect_pipe(name: &str, deadline: Instant) -> io::Result<PipeStream> {
    let wide_name = wide(OsStr::new(name));
    let pipe = loop {
        let wait = remaining_ms(deadline)?;
        // SAFETY: `wide_name` is NUL-terminated UTF-16, and no security
        // attributes or template file are passed.
        let handle = unsafe {
            CreateFileW(
                wide_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            // SAFETY: CreateFileW succeeded, so `handle` is open and ours.
            break unsafe { OwnedHandle::from_raw_handle(handle) };
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            // Waits until an instance is free or `wait` passes; the loop then
            // tries again, and stops at the deadline.
            // SAFETY: `wide_name` is NUL-terminated UTF-16.
            Some(code) if code == ERROR_PIPE_BUSY as i32 => unsafe {
                WaitNamedPipeW(wide_name.as_ptr(), wait);
            },
            Some(code) if code == ERROR_FILE_NOT_FOUND as i32 => return Err(not_found(name)),
            _ => return Err(error),
        }
    };
    verify_server_owner(pipe.as_handle(), name)?;
    // SAFETY: no security attributes or name; a manual-reset event that
    // starts unsignaled.
    let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateEventW succeeded, so `event` is open and ours.
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    Ok(PipeStream {
        pipe,
        event,
        deadline,
    })
}

/// Connects asynchronously to the pipe `name` before `deadline`. It must run
/// inside a Tokio runtime with I/O and time enabled. Errors are of kind
/// [`io::ErrorKind::NotFound`] when no coordinator serves the name,
/// [`io::ErrorKind::TimedOut`] when every instance stays busy until the
/// deadline, and [`io::ErrorKind::PermissionDenied`] when the server's process
/// isn't known to belong to the current user.
pub async fn connect_pipe_async(name: &str, deadline: Instant) -> io::Result<NamedPipeClient> {
    let client = loop {
        let left = remaining(deadline)?;
        match ClientOptions::new()
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)
        {
            Ok(client) => break client,
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(left.min(BUSY_RETRY)).await;
            }
            Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => {
                return Err(not_found(name));
            }
            Err(error) => return Err(error),
        }
    };
    verify_server_owner(client.as_handle(), name)?;
    Ok(client)
}

/// Confirms that the server end of `handle` belongs to the current user;
/// refuses another user's server or one whose process token can't be read.
fn verify_server_owner(handle: BorrowedHandle<'_>, name: &str) -> io::Result<()> {
    let mut pid = 0u32;
    // SAFETY: `handle` is an open pipe handle for the borrow's lifetime, and
    // the out pointer is valid.
    if unsafe { GetNamedPipeServerProcessId(handle.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let ours = UserSid::current()?;
    if !UserSid::of_pid(pid).is_ok_and(|user| user == ours) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refused the pipe {name}: its server, process {pid}, isn't known to belong \
                 to this user"
            ),
        ));
    }
    Ok(())
}

fn not_found(name: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("no coordinator is serving the pipe {name}"),
    )
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the coordinator pipe's I/O deadline passed",
    )
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(timed_out)
}

/// Milliseconds left before `deadline`, rounded up so a wait never ends
/// early, and kept below `INFINITE`.
fn remaining_ms(deadline: Instant) -> io::Result<u32> {
    let left = remaining(deadline)?;
    let rounded = left.as_millis().saturating_add(1);
    Ok(u32::try_from(rounded).unwrap_or(INFINITE).min(INFINITE - 1))
}

impl PipeStream {
    /// The deadline of later reads and writes. A hook batch moves it per call.
    pub fn set_deadline(&mut self, deadline: Instant) {
        self.deadline = deadline;
    }

    /// Starts one overlapped read or write with `start`, then waits for it
    /// until the deadline. An operation still running then is canceled and
    /// waited for, since it owns the buffer and `overlapped` until it ends.
    fn transfer(
        &mut self,
        length: usize,
        start: impl FnOnce(HANDLE, u32, *mut OVERLAPPED) -> BOOL,
    ) -> io::Result<usize> {
        let wait = remaining_ms(self.deadline)?;
        let length = u32::try_from(length).unwrap_or(u32::MAX);
        // SAFETY: OVERLAPPED is plain data, and all zeros is its documented
        // starting state.
        let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
        overlapped.hEvent = self.event.as_raw_handle();
        let pipe = self.pipe.as_raw_handle();
        if start(pipe, length, &mut overlapped) == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error);
            }
            // SAFETY: the event is open; the wait takes no pointers.
            let waited = unsafe { WaitForSingleObject(self.event.as_raw_handle(), wait) };
            if waited != WAIT_OBJECT_0 {
                let error = io::Error::last_os_error();
                let mut moved = 0u32;
                // SAFETY: `overlapped` is the operation's own and outlives it:
                // GetOverlappedResult with bWait set returns only once the
                // canceled operation has ended.
                unsafe {
                    CancelIoEx(pipe, &overlapped);
                    GetOverlappedResult(pipe, &overlapped, &mut moved, 1);
                }
                return Err(if waited == WAIT_TIMEOUT {
                    timed_out()
                } else {
                    error
                });
            }
        }
        let mut moved = 0u32;
        // SAFETY: the operation has ended, and `overlapped` is its own.
        if unsafe { GetOverlappedResult(pipe, &overlapped, &mut moved, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(moved as usize)
    }
}

impl Read for PipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let target = buffer.as_mut_ptr();
        let read = self.transfer(buffer.len(), |pipe, length, overlapped| {
            // SAFETY: `target` is writable for `length` bytes, at most the
            // buffer's length, and `transfer` keeps it and `overlapped` alive
            // until the operation ends.
            unsafe { ReadFile(pipe, target, length, ptr::null_mut(), overlapped) }
        });
        match read {
            Err(error) if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
            other => other,
        }
    }
}

impl Write for PipeStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let source = buffer.as_ptr();
        self.transfer(buffer.len(), |pipe, length, overlapped| {
            // SAFETY: `source` is readable for `length` bytes, at most the
            // buffer's length, and `transfer` keeps it and `overlapped` alive
            // until the operation ends.
            unsafe { WriteFile(pipe, source, length, ptr::null_mut(), overlapped) }
        })
    }

    /// Writes are complete when `write` returns, so there is nothing to
    /// flush. (FlushFileBuffers would wait for the server to read.)
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
