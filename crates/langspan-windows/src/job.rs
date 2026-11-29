//! Job objects, the Windows counterpart of a process group (ADR 0055).
//!
//! On Unix a check runs in its own process group, and stopping the check
//! kills the group. On Windows the child is assigned to a [`Job`], and every
//! process it starts afterwards joins the same job. Terminating the job, or
//! dropping the last handle to it, ends them all: the job is created with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so a coordinator that exits without
//! cleaning up still leaves no check running.
//!
//! The child runs for a moment before it is assigned, because the standard
//! library starts it without a way to resume it later. A process it starts
//! in that moment is outside the job. Checks start through a shell or a
//! build tool, which takes far longer than that to start anything.

use std::{
    io,
    os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle},
    process::Child,
    ptr,
};

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};

/// The exit code the processes of a terminated job report.
const TERMINATED: u32 = 1;

/// A job whose processes all end when it is terminated or dropped.
#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    /// Creates an empty, unnamed job that kills its processes when closed.
    pub fn new() -> io::Result<Self> {
        // SAFETY: null attributes and a null name are allowed; the call
        // returns a new handle that nothing else owns, or null.
        let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateJobObjectW succeeded, so `raw` is an open handle we
        // own.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the job is open, and the pointer and length describe one
        // initialized JOBOBJECT_EXTENDED_LIMIT_INFORMATION, the type this
        // information class takes.
        if unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    /// Puts `child`, and every process it starts from now on, in this job.
    pub fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open for the call: the job's is owned by
        // `self`, and the child's, opened with all access, by `child`.
        if unsafe {
            AssignProcessToJobObject(self.0.as_raw_handle(), child.as_handle().as_raw_handle())
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Ends every process in the job, as killing a process group does.
    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: the job's handle is open, owned by `self`.
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), TERMINATED) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::sample_process;
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::mpsc,
        time::{Duration, Instant},
    };

    /// A bound far above how long Windows takes to end a process.
    const BOUND: Duration = Duration::from_secs(30);

    /// Whether process `pid` has exited or is gone, waiting up to BOUND. A
    /// process created later under the same ID is a different one.
    fn ends(pid: u32) -> bool {
        let Ok(first) = sample_process(pid) else {
            return true;
        };
        let start = Instant::now();
        while start.elapsed() < BOUND {
            match sample_process(pid) {
                Ok(now) if !now.exited && now.creation_time == first.creation_time => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => return true,
            }
        }
        false
    }

    /// A shell that starts a grandchild after it has been assigned and prints
    /// the grandchild's ID; the grandchild prints nothing. Real processes,
    /// since what's tested is how Windows ends the processes in a job.
    fn shell_with_grandchild(job: &Job) -> (Child, u32) {
        let mut child = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$p = Start-Process cmd -ArgumentList '/c ping -n 60 127.0.0.1 >nul' -NoNewWindow -PassThru; $p.Id; Wait-Process -Id $p.Id",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        job.assign(&child).unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = sender.send(line);
        });
        let line = receiver.recv_timeout(BOUND).unwrap();
        let grandchild = line.trim().parse().unwrap();
        assert!(!sample_process(grandchild).unwrap().exited);
        (child, grandchild)
    }

    #[test]
    fn terminating_a_job_ends_the_child_and_the_processes_it_started() {
        let job = Job::new().unwrap();
        let (mut child, grandchild) = shell_with_grandchild(&job);
        job.terminate().unwrap();
        // `child` holds its handle, so its ID can't be reused meanwhile.
        assert!(ends(child.id()), "the child outlived its job");
        assert_eq!(child.wait().unwrap().code(), Some(TERMINATED as i32));
        assert!(ends(grandchild), "process {grandchild} outlived its job");
    }

    /// KILL_ON_JOB_CLOSE: dropping the last handle ends the processes too.
    #[test]
    fn dropping_a_job_ends_its_processes() {
        let job = Job::new().unwrap();
        let (mut child, grandchild) = shell_with_grandchild(&job);
        drop(job);
        assert!(ends(child.id()), "the child outlived its job");
        child.wait().unwrap();
        assert!(ends(grandchild), "process {grandchild} outlived its job");
    }

    /// A process outside the job is untouched when the job ends.
    #[test]
    fn a_job_ends_only_its_own_processes() {
        let job = Job::new().unwrap();
        let mut outside = Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let (child, grandchild) = shell_with_grandchild(&job);
        job.terminate().unwrap();
        assert!(ends(child.id()) && ends(grandchild));
        assert!(!sample_process(outside.id()).unwrap().exited);
        outside.kill().unwrap();
        outside.wait().unwrap();
    }
}
