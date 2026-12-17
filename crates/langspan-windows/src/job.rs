//! Job objects, the Windows counterpart of a process group (ADR 0055).
//!
//! Created with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so terminating or
//! dropping a [`Job`] ends every process assigned to it and their descendants.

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

use crate::{owner_only::check, probe::TERMINATED};

/// A job whose processes all end when it is terminated or dropped.
#[derive(Debug)]
pub struct Job(OwnedHandle);

impl Job {
    /// Creates an empty, unnamed job that kills its processes when closed.
    pub fn new() -> io::Result<Self> {
        // SAFETY: null attributes and name are allowed; returns a new handle or null.
        let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateJobObjectW succeeded, so `raw` is an open handle we own.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(raw) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `job` is open and `limits` is one initialized extended-limit struct.
        check(unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        })?;
        Ok(job)
    }

    /// Puts `child`, and every process it starts from now on, in this job.
    pub fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open for the call.
        check(unsafe {
            AssignProcessToJobObject(self.0.as_raw_handle(), child.as_handle().as_raw_handle())
        })
    }

    /// Ends every process in the job, as killing a process group does.
    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: `self.0` is an open job handle.
        check(unsafe { TerminateJobObject(self.0.as_raw_handle(), TERMINATED) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{sample_process, tests::spawn_sleeper};
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::mpsc,
        time::{Duration, Instant},
    };

    const BOUND: Duration = Duration::from_secs(30);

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

    const LAUNCHER: &str = "LANGSPAN_JOB_TEST_LAUNCHER";
    const PID_DEADLINE: Duration = Duration::from_secs(120);
    const SLOW_START: Duration = Duration::from_secs(2);

    #[test]
    fn a_launcher_starts_a_sleeper_once_its_input_closes() {
        if std::env::var_os(LAUNCHER).is_some() {
            let _ = std::io::stdin().read_line(&mut String::new());
            let mut sleeper = spawn_sleeper();
            println!("{}", sleeper.id());
            sleeper.wait().unwrap();
            return;
        }
        let job = Job::new().unwrap();
        let (mut child, pids) = launch(&job);
        assert_eq!(
            pids.recv_timeout(SLOW_START),
            Err(mpsc::RecvTimeoutError::Timeout),
            "the launcher started a grandchild before its input closed"
        );
        let grandchild = release(&mut child, &pids);
        job.terminate().unwrap();
        assert!(ends(child.id()), "the child outlived its job");
        assert_eq!(child.wait().unwrap().code(), Some(TERMINATED as i32));
        assert!(ends(grandchild), "process {grandchild} outlived its job");
    }

    fn launch(job: &Job) -> (Child, mpsc::Receiver<u32>) {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "job::tests::a_launcher_starts_a_sleeper_once_its_input_closes",
                "--nocapture",
                "--quiet",
            ])
            .env(LAUNCHER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        job.assign(&child).unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let pid = BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
                .find_map(|line| line.trim().parse::<u32>().ok());
            if let Some(pid) = pid {
                let _ = tx.send(pid);
            }
        });
        (child, rx)
    }

    fn release(child: &mut Child, pids: &mpsc::Receiver<u32>) -> u32 {
        drop(child.stdin.take());
        let grandchild = pids.recv_timeout(PID_DEADLINE).unwrap_or_else(|error| {
            panic!("the launcher reported no grandchild PID within {PID_DEADLINE:?}: {error}")
        });
        assert!(!sample_process(grandchild).unwrap().exited);
        grandchild
    }

    fn shell_with_grandchild(job: &Job) -> (Child, u32) {
        let (mut child, pids) = launch(job);
        let grandchild = release(&mut child, &pids);
        (child, grandchild)
    }

    #[test]
    fn terminating_a_job_ends_the_child_and_the_processes_it_started() {
        let job = Job::new().unwrap();
        let (mut child, grandchild) = shell_with_grandchild(&job);
        job.terminate().unwrap();
        assert!(ends(child.id()), "the child outlived its job");
        assert_eq!(child.wait().unwrap().code(), Some(TERMINATED as i32));
        assert!(ends(grandchild), "process {grandchild} outlived its job");
    }

    #[test]
    fn dropping_a_job_ends_its_processes() {
        let job = Job::new().unwrap();
        let (mut child, grandchild) = shell_with_grandchild(&job);
        drop(job);
        assert!(ends(child.id()), "the child outlived its job");
        child.wait().unwrap();
        assert!(ends(grandchild), "process {grandchild} outlived its job");
    }

    #[test]
    fn a_job_ends_only_its_own_processes() {
        let job = Job::new().unwrap();
        let mut outside = spawn_sleeper();
        let (child, grandchild) = shell_with_grandchild(&job);
        job.terminate().unwrap();
        assert!(ends(child.id()) && ends(grandchild));
        assert!(!sample_process(outside.id()).unwrap().exited);
        outside.kill().unwrap();
        outside.wait().unwrap();
    }
}
