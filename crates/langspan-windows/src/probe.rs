//! The process probe on Windows (ADR 0055): a process is known by its ID and
//! creation time.
//!
//! Windows reuses process IDs, so an ID alone can name a later process. The
//! creation time tells the two apart: a reused ID has a different one. A
//! process that has exited but whose object another handle keeps open still
//! answers, marked `exited`, like a zombie on Unix. Only processes of the
//! current user are sampled; another user's is refused. Nothing else about
//! the process (its image, arguments or environment) is read.

use std::{
    io,
    os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
};

use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        GetProcessId, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    },
};

use crate::token::UserSid;

/// One observation of a process of the current user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessSample {
    /// When the process was created, in 100-nanosecond intervals since
    /// 1 January 1601 (UTC), as Windows records it. With the ID, this names
    /// one process for as long as the machine runs.
    pub creation_time: u64,
    /// The process has exited, and another handle keeps its object open.
    pub exited: bool,
}

/// Samples process `pid`. Errors are of kind [`io::ErrorKind::NotFound`] when
/// no process has that ID, [`io::ErrorKind::PermissionDenied`] when it
/// belongs to another user or can't be queried, and
/// [`io::ErrorKind::InvalidInput`] for ID 0.
pub fn sample_process(pid: u32) -> io::Result<ProcessSample> {
    let process = open_own(pid, PROCESS_SYNCHRONIZE)?;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: `process` is open with PROCESS_QUERY_LIMITED_INFORMATION, and
    // each out pointer is a valid, exclusive FILETIME.
    if unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `process` is open with SYNCHRONIZE; a zero timeout only polls.
    let exited = match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
        WAIT_OBJECT_0 => true,
        WAIT_TIMEOUT => false,
        _ => return Err(io::Error::last_os_error()),
    };
    Ok(ProcessSample {
        creation_time: u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime),
        exited,
    })
}

/// Ends process `pid` at once, as `SIGKILL` does on Unix: it gets no chance
/// to clean up. Errors are of the kinds [`sample_process`] reports; another
/// user's process is refused before anything is sent.
pub fn terminate_process(pid: u32) -> io::Result<()> {
    let process = open_own(pid, PROCESS_TERMINATE)?;
    // SAFETY: `process` is open with PROCESS_TERMINATE.
    if unsafe { TerminateProcess(process.as_raw_handle(), TERMINATED) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The exit code a terminated process reports, as a job's do.
const TERMINATED: u32 = 1;

/// Opens process `pid` of the current user with `access`, and the right to
/// query it, refusing ID 0, an ID Windows resolved to a nearby process and
/// another user's process.
fn open_own(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "process ID 0 is the idle process, not a process to probe",
        ));
    }
    let not_found = || io::Error::new(io::ErrorKind::NotFound, format!("no process has ID {pid}"));
    // SAFETY: OpenProcess takes no pointers; it returns a new handle that
    // nothing else owns, or null.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | access, 0, pid) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        // OpenProcess reports an ID that names no process as an invalid
        // parameter.
        return Err(match error.raw_os_error() {
            Some(code) if code == ERROR_INVALID_PARAMETER as i32 => not_found(),
            _ => error,
        });
    }
    // SAFETY: OpenProcess succeeded, so `raw` is an open handle we own.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    // Process IDs are multiples of 4, and Windows may resolve another value
    // to a nearby ID. Only an exact match is the process asked for.
    // SAFETY: `process` is open with PROCESS_QUERY_LIMITED_INFORMATION.
    if unsafe { GetProcessId(process.as_raw_handle()) } != pid {
        return Err(not_found());
    }
    if UserSid::of_process(process.as_handle())? != UserSid::current()? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("process {pid} belongs to another user"),
        ));
    }
    Ok(process)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        time::{SystemTime, UNIX_EPOCH},
    };

    /// 100-nanosecond intervals from 1601 to the Unix epoch.
    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;

    fn now_as_filetime() -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        UNIX_EPOCH_AS_FILETIME + u64::try_from(since.as_nanos() / 100).unwrap()
    }

    /// The test's own process: the probe reads the real process table and
    /// token, which nothing in-process could stand in for.
    #[test]
    fn this_process_is_alive_and_keeps_its_creation_time() {
        let first = sample_process(std::process::id()).unwrap();
        let second = sample_process(std::process::id()).unwrap();
        assert_eq!(first, second);
        assert!(!first.exited);
        assert!(first.creation_time > UNIX_EPOCH_AS_FILETIME);
        assert!(first.creation_time <= now_as_filetime());
    }

    /// A real child process: alive, then exited while `Child` still holds its
    /// handle, then gone, or its ID reused by a process created later.
    #[test]
    fn a_child_is_alive_then_exited_then_gone() {
        let before = now_as_filetime();
        let mut child = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let alive = sample_process(pid).unwrap();
        assert!(!alive.exited);
        // The wall clock may step, so allow it a few seconds' slack.
        assert!(alive.creation_time + 50_000_000 >= before);

        child.kill().unwrap();
        child.wait().unwrap();
        let exited = sample_process(pid).unwrap();
        assert!(exited.exited);
        assert_eq!(exited.creation_time, alive.creation_time);

        // Without our handle the ID names no process, or a later one; or,
        // while another program still holds a handle, the same exited one.
        drop(child);
        match sample_process(pid) {
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}"),
            Ok(later) => assert!(later.exited || later.creation_time != alive.creation_time),
        }
    }

    /// ID 0 is refused, and an ID far beyond any Windows hands out names no
    /// process.
    #[test]
    fn zero_and_an_unused_id_are_not_processes() {
        let zero = sample_process(0).unwrap_err();
        assert_eq!(zero.kind(), io::ErrorKind::InvalidInput);
        let unused = sample_process(u32::MAX - 3).unwrap_err();
        assert_eq!(unused.kind(), io::ErrorKind::NotFound, "{unused}");
    }

    /// PID 4 is the System process on every Windows version, run by
    /// SYSTEM, which the test runner isn't.
    #[test]
    fn the_system_process_belongs_to_another_user() {
        let error = sample_process(4).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        let error = terminate_process(4).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
    }

    /// A real child process ends when terminated, with the exit code a
    /// terminated job's processes report; an ID that names none is refused.
    #[test]
    fn terminating_a_child_ends_it() {
        let mut child = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        terminate_process(child.id()).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(TERMINATED as i32));
        let unused = terminate_process(u32::MAX - 3).unwrap_err();
        assert_eq!(unused.kind(), io::ErrorKind::NotFound, "{unused}");
    }
}
