//! Process probe on Windows (ADR 0055): identifies a process by ID and
//! creation time, sampling only processes of the current user.

use std::{
    io,
    os::windows::io::{AsHandle, AsRawHandle, OwnedHandle},
};

use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        GetProcessId, GetProcessTimes, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
        WaitForSingleObject,
    },
};

use crate::{
    owner_only::check,
    token::{UserSid, open_process},
};

/// Exit code reported by processes ended via `terminate_process` or `Job::terminate`.
pub(crate) const TERMINATED: u32 = 1;

/// One observation of a process of the current user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessSample {
    /// Process creation time in 100-nanosecond intervals since 1601-01-01 UTC.
    pub creation_time: u64,
    /// The process has exited while another handle still keeps its object open.
    pub exited: bool,
}

/// Samples process `pid`. Returns [`io::ErrorKind::NotFound`] when absent,
/// [`io::ErrorKind::PermissionDenied`] for another user's process, and
/// [`io::ErrorKind::InvalidInput`] for ID 0.
pub fn sample_process(pid: u32) -> io::Result<ProcessSample> {
    let process = open_own(pid, PROCESS_SYNCHRONIZE)?;
    let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: `process` has PROCESS_QUERY_LIMITED_INFORMATION and all out pointers are valid.
    check(unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    })?;
    // SAFETY: `process` has SYNCHRONIZE; a zero timeout only polls.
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

/// Ends process `pid` immediately, like `SIGKILL` on Unix. Refuses another
/// user's process before sending anything; errors match [`sample_process`].
pub fn terminate_process(pid: u32) -> io::Result<()> {
    let process = open_own(pid, PROCESS_TERMINATE)?;
    // SAFETY: `process` is open with PROCESS_TERMINATE.
    check(unsafe { TerminateProcess(process.as_raw_handle(), TERMINATED) })
}

fn open_own(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    if pid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "process ID 0 is the idle process, not a process to probe",
        ));
    }
    let not_found = || io::Error::new(io::ErrorKind::NotFound, format!("no process has ID {pid}"));
    let process = open_process(pid, access).map_err(|error| {
        // OpenProcess reports an unused ID as an invalid parameter.
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            not_found()
        } else {
            error
        }
    })?;
    // Process IDs are multiples of 4; Windows may resolve another value to a nearby ID.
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
pub(crate) mod tests {
    use super::*;
    use std::{
        process::{Child, Command, Stdio},
        time::{SystemTime, UNIX_EPOCH},
    };

    const UNIX_EPOCH_AS_FILETIME: u64 = 116_444_736_000_000_000;

    fn now_as_filetime() -> u64 {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        UNIX_EPOCH_AS_FILETIME + u64::try_from(since.as_nanos() / 100).unwrap()
    }

    pub(crate) fn spawn_sleeper() -> Child {
        Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn this_process_is_alive_and_keeps_its_creation_time() {
        let first = sample_process(std::process::id()).unwrap();
        assert_eq!(first, sample_process(std::process::id()).unwrap());
        assert!(!first.exited);
        assert!(first.creation_time > UNIX_EPOCH_AS_FILETIME);
        assert!(first.creation_time <= now_as_filetime());
    }

    #[test]
    fn a_child_is_alive_then_exited_then_gone() {
        let before = now_as_filetime();
        let mut child = spawn_sleeper();
        let pid = child.id();
        let alive = sample_process(pid).unwrap();
        assert!(!alive.exited);
        // Allow a few seconds' slack for wall-clock steps.
        assert!(alive.creation_time + 50_000_000 >= before);

        child.kill().unwrap();
        child.wait().unwrap();
        let exited = sample_process(pid).unwrap();
        assert!(exited.exited);
        assert_eq!(exited.creation_time, alive.creation_time);

        drop(child);
        match sample_process(pid) {
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}"),
            Ok(later) => assert!(later.exited || later.creation_time != alive.creation_time),
        }
    }

    #[test]
    fn zero_and_an_unused_id_are_not_processes() {
        assert_eq!(
            sample_process(0).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let unused = sample_process(u32::MAX - 3).unwrap_err();
        assert_eq!(unused.kind(), io::ErrorKind::NotFound, "{unused}");
    }

    /// PID 4 is the System process on Windows, owned by SYSTEM.
    #[test]
    fn the_system_process_belongs_to_another_user() {
        for error in [
            sample_process(4).unwrap_err(),
            terminate_process(4).unwrap_err(),
        ] {
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
        }
    }

    #[test]
    fn terminating_a_child_ends_it() {
        let mut child = spawn_sleeper();
        terminate_process(child.id()).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(TERMINATED as i32));
        let unused = terminate_process(u32::MAX - 3).unwrap_err();
        assert_eq!(unused.kind(), io::ErrorKind::NotFound, "{unused}");
    }
}
