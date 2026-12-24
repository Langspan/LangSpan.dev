//! Children that end together: a process group on Unix, a job object on
//! Windows (ADR 0055). A check, notifier or helper LangSpan starts is
//! started here, so stopping it stops whatever it started too, and the
//! coordinator it serves is started detached from the host's terminal.

use std::{
    io,
    path::Path,
    process::{Child, Command},
};

pub(crate) struct GroupCommand(pub(super) Command);

impl GroupCommand {
    pub(crate) fn configured(program: &Path, configure: impl FnOnce(&mut Command)) -> Self {
        let mut command = Command::new(program);
        configure(&mut command);
        Self(command)
    }

    pub(crate) fn spawn(mut self) -> io::Result<(Child, ProcessGroup)> {
        spawn(&mut self.0)
    }

    pub(crate) fn spawn_detached(mut self) -> io::Result<Child> {
        spawn_detached(&mut self.0)
    }
}

/// The processes of one started child: the child and everything it starts.
/// Clones name the same group. On Windows the job also ends them all when
/// the last clone is dropped, as `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` does.
#[derive(Clone, Debug)]
pub(crate) struct ProcessGroup {
    #[cfg(unix)]
    leader: rustix::process::Pid,
    #[cfg(windows)]
    job: std::sync::Arc<langspan_windows::Job>,
}

/// Win32 process creation flags, from `WinBase.h`.
#[cfg(windows)]
mod flags {
    /// A console program gets no console window.
    pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    /// No console at all, so no window and no Ctrl-C from the host's.
    pub(super) const DETACHED_PROCESS: u32 = 0x0000_0008;
    /// Its own console process group, as `setpgid` gives on Unix.
    pub(super) const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    /// Outside the job the starting process is in, where that job allows it.
    pub(super) const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
}

/// Starts `command` in a group of its own: a new process group on Unix; on
/// Windows a new job, with no console window. On Windows a child that
/// cannot be put in its job is killed and the error returned, so nothing
/// runs outside a group that can stop it.
pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, ProcessGroup)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let child = command.process_group(0).spawn()?;
        let leader = rustix::process::Pid::from_child(&child);
        Ok((child, ProcessGroup { leader }))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let job = langspan_windows::Job::new()?;
        let mut child = command.creation_flags(flags::CREATE_NO_WINDOW).spawn()?;
        if let Err(error) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let job = std::sync::Arc::new(job);
        Ok((child, ProcessGroup { job }))
    }
}

impl ProcessGroup {
    /// Kills every process still in the group.
    pub(crate) fn kill(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            rustix::process::kill_process_group(self.leader, rustix::process::Signal::KILL)?;
            Ok(())
        }
        #[cfg(windows)]
        {
            self.job.terminate()
        }
    }
}

pub(crate) fn note(child: &Child, file: &Path) -> Result<(), crate::Error> {
    let leader = crate::process::identify(child.id())?;
    Ok(std::fs::write(file, serde_json::to_vec(&leader)?)?)
}

#[cfg(unix)]
pub(crate) fn end_noted(file: &Path) {
    let noted = std::fs::read(file).unwrap_or_default();
    let Ok(leader) = serde_json::from_slice::<langspan_core::ProcessIdentity>(&noted) else {
        return;
    };
    if crate::process::probe(&leader) == langspan_core::LivenessStatus::Alive
        && let Some(leader) = i32::try_from(leader.pid).ok().and_then(Pid::from_raw)
    {
        let _ = ProcessGroup { leader }.kill();
    }
}

/// Starts `command` to outlive this process: on Unix in its own process
/// group, so a signal to the host's (Ctrl-C in its terminal) does not stop
/// it. On Windows with no console, in its own console process group, and
/// outside the host's job when that job allows it, so the job's end does
/// not end it; a job that refuses is joined instead. The coordinator puts
/// each check it starts in a job of its own through [`spawn`].
pub(crate) fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0).spawn()
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let detached = flags::DETACHED_PROCESS | flags::CREATE_NEW_PROCESS_GROUP;
        match command
            .creation_flags(detached | flags::CREATE_BREAKAWAY_FROM_JOB)
            .spawn()
        {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                command.creation_flags(detached).spawn()
            }
            spawned => spawned,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::unix::process::ExitStatusExt,
        process::Stdio,
        time::{Duration, Instant},
    };

    /// Whether process `pid` still exists.
    fn exists(pid: i32) -> bool {
        rustix::process::Pid::from_raw(pid)
            .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
    }

    /// A process test: killing a real group must reach a grandchild the
    /// child started, which only the operating system can show.
    #[test]
    fn killing_the_group_ends_the_child_and_what_it_started() {
        let (mut child, group) = spawn(
            Command::new("sh")
                .args(["-c", "sleep 30 & echo $!; wait"])
                .stdout(Stdio::piped()),
        )
        .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let grandchild: i32 = line.trim().parse().unwrap();
        assert!(exists(grandchild));
        group.clone().kill().unwrap();
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(9), "{status:?}");
        let deadline = Instant::now() + Duration::from_secs(10);
        while exists(grandchild) {
            assert!(
                Instant::now() < deadline,
                "the grandchild outlived its group"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A process test: a detached child leads a process group of its own.
    #[test]
    fn a_detached_child_leads_its_own_process_group() {
        let mut child = spawn_detached(Command::new("sleep").arg("30")).unwrap();
        let pid = rustix::process::Pid::from_child(&child);
        let group = rustix::process::getpgid(Some(pid));
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(group.unwrap(), pid);
        assert_ne!(pid, rustix::process::getpgrp());
    }
}

#[cfg(unix)]
use langspan_core::ProcessIdentity;
#[cfg(unix)]
use rustix::process::{Pid, Signal};
#[cfg(unix)]
use std::time::Instant;

#[cfg(any(target_os = "linux", test))]
fn parse_proc_group(stat: &str) -> Option<(i32, i32, i32)> {
    let (pid, comm) = stat.split_once(" (")?;
    let (_, tail) = comm.rsplit_once(") ")?;
    let mut fields = tail.split_ascii_whitespace();
    let positive = |s: &str| s.parse::<i32>().ok().filter(|id| *id > 0);
    let group = positive(fields.nth(2)?)?;
    Some((positive(pid)?, group, positive(fields.next()?)?))
}

#[cfg(target_os = "linux")]
fn proc_group(pid: Pid) -> Option<(Pid, Pid)> {
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero())).ok()?;
    let (observed, group, session) = parse_proc_group(&stat)?;
    if Pid::from_raw(observed) != Some(pid) {
        return None;
    }
    Some((Pid::from_raw(group)?, Pid::from_raw(session)?))
}

#[cfg(test)]
mod proc_stat_tests {
    use super::*;

    #[test]
    fn parses_group_and_session_after_comm() {
        assert_eq!(
            parse_proc_group("1234 (a) b) c) S 1 345 678 0"),
            Some((1234, 345, 678))
        );
    }

    #[test]
    fn skips_zero_process_identifiers() {
        for stat in ["0 (p) R 1 2 3", "2 (p) R 1 0 3", "2 (p) R 1 2 0"] {
            assert_eq!(parse_proc_group(stat), None, "{stat}");
        }
    }

    #[test]
    fn skips_malformed_process_metadata() {
        for stat in [
            "",
            "garbage",
            "2 p) R 1 2 3",
            "2 (p) R 1 2",
            "2 (p) R 1 x 3",
            "2 (p) R 1 2 -3",
            "2 (p) R 1 2147483648 3",
        ] {
            assert_eq!(parse_proc_group(stat), None, "{stat}");
        }
    }
}

#[cfg(unix)]
#[derive(Clone, Copy)]
pub(crate) struct RecordedGroup(Pid);

#[cfg(unix)]
impl RecordedGroup {
    pub(crate) fn from_pid(pid: u32) -> Option<Self> {
        i32::try_from(pid)
            .ok()
            .filter(|id| *id > 1)
            .and_then(Pid::from_raw)
            .map(Self)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn has_leader(self) -> bool {
        proc_group(self.0).is_some_and(|(group, _)| group == self.0)
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn has_leader(self) -> bool {
        rustix::process::getpgid(Some(self.0)) == Ok(self.0)
    }

    pub(crate) fn wait_for_leader(self, deadline: Instant) -> bool {
        super::bounded::poll_until(deadline, std::time::Duration::from_millis(10), || {
            if self.has_leader() {
                return Ok(Some(true));
            }
            if rustix::process::test_kill_process(self.0) == Err(rustix::io::Errno::SRCH) {
                return Ok(Some(false));
            }
            Ok(None)
        })
        .ok()
        .flatten()
        .unwrap_or(false)
    }

    fn exists(self) -> io::Result<bool> {
        self.signal_result(rustix::process::test_kill_process_group(self.0))
    }

    pub(crate) fn has_live_members(self, _deadline: Instant) -> io::Result<bool> {
        let exists = self.exists()?;
        #[cfg(target_os = "linux")]
        if exists {
            return if self.only_zombies(_deadline) {
                Ok(false)
            } else {
                self.exists()
            };
        }
        Ok(exists)
    }

    #[cfg(target_os = "linux")]
    fn only_zombies(self, deadline: Instant) -> bool {
        use super::bounded;

        let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else {
            return false;
        };
        let mut proc_mounts = mounts.lines().filter_map(|line| {
            let mut fields = line.split_ascii_whitespace().skip(1);
            (fields.next() == Some("/proc")).then(|| (fields.next(), fields.next()))
        });
        let (Some((Some("proc"), Some(options))), None) = (proc_mounts.next(), proc_mounts.next())
        else {
            return false;
        };
        if options.split(',').any(|opt| opt.starts_with("hidepid=")) {
            return false;
        }
        let Ok(bounded::BoundedOutput::Exited { status, stdout, .. }) = bounded::run_program(
            "/bin/ps",
            &["-eL", "-o", "pgid=,state="],
            bounded::Environment {
                clear: true,
                set: &[],
            },
            deadline,
            bounded::Capture::Complete(1024 * 1024),
            bounded::Capture::Prefix(0),
        ) else {
            return false;
        };
        let Ok(listing) = std::str::from_utf8(&stdout) else {
            return false;
        };
        let mut found = false;
        for row in listing.lines() {
            let mut fields = row.split_ascii_whitespace();
            let Some(group) = fields.next().and_then(|p| p.parse::<u32>().ok()) else {
                return false;
            };
            if group == self.0.as_raw_pid().cast_unsigned() {
                if fields.next() != Some("Z") {
                    return false;
                }
                found = true;
            }
        }
        status.success() && found
    }

    fn signal_result(self, result: rustix::io::Result<()>) -> io::Result<bool> {
        match result {
            Ok(()) => Ok(true),
            Err(rustix::io::Errno::SRCH) => Ok(false),
            #[cfg(target_os = "macos")]
            Err(rustix::io::Errno::PERM) => {
                let pgid = self.0.as_raw_nonzero().to_string();
                let states = super::macos::listing(
                    "/bin/ps",
                    &["-x", "-g", &pgid, "-o", "state="],
                    super::LISTING_TIMEOUT,
                )?;
                if states.is_empty() {
                    return match rustix::process::test_kill_process_group(self.0) {
                        Err(rustix::io::Errno::SRCH) => Ok(false),
                        _ => Err(rustix::io::Errno::PERM.into()),
                    };
                }
                ending_group_still_there(&states).ok_or_else(|| rustix::io::Errno::PERM.into())
            }
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(target_os = "linux")]
    fn has_member_pid(self, pid: u32) -> bool {
        Self::from_pid(pid)
            .is_some_and(|Self(pid)| pid != self.0 && proc_group(pid) == Some((self.0, self.0)))
    }

    #[cfg(not(target_os = "linux"))]
    fn has_member_pid(self, pid: u32) -> bool {
        Self::from_pid(pid).is_some_and(|Self(pid)| {
            pid != self.0
                && rustix::process::getpgid(Some(pid)) == Ok(self.0)
                && rustix::process::getsid(Some(pid)) == Ok(self.0)
        })
    }

    pub(crate) fn contains(self, identity: &ProcessIdentity) -> bool {
        self.has_member_pid(identity.pid)
            && super::identify(identity.pid).as_ref().ok() == Some(identity)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn members(self) -> io::Result<Vec<ProcessIdentity>> {
        Ok(super::macos::own_processes(super::STOP_LISTING_TIMEOUT)?
            .into_values()
            .filter(|sample| self.has_member_pid(sample.identity.pid))
            .map(|sample| sample.identity)
            .collect())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn members(self) -> io::Result<Vec<ProcessIdentity>> {
        let mut members = Vec::new();
        for entry in std::fs::read_dir("/proc")? {
            let name = entry?.file_name();
            if let Some(pid) = name.to_str().and_then(|name| name.parse().ok())
                && self.has_member_pid(pid)
                && let Ok(identity) = super::identify(pid)
                && self.has_member_pid(pid)
            {
                members.push(identity);
            }
        }
        Ok(members)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn members(self) -> io::Result<Vec<ProcessIdentity>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn signal(self, signal: Signal) -> io::Result<()> {
        self.signal_result(rustix::process::kill_process_group(self.0, signal))
            .map(|_| ())
    }

    pub(crate) fn terminate(self) -> io::Result<()> {
        self.signal(Signal::TERM)
    }

    pub(crate) fn kill(self) -> io::Result<()> {
        self.signal(Signal::KILL)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn recorded_group_tracks_only_its_session_members_and_stops_them() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;
    let mut child = Command::new("python3")
        .args([
            "-c",
            "import os; os.setsid(); os.execl('/bin/sh', 'sh', '-c', 'sleep 20 & echo $!; wait')",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let member = super::identify(line.trim().parse().unwrap()).unwrap();
    let group = RecordedGroup::from_pid(child.id()).unwrap();
    assert!(group.has_leader() && group.exists().unwrap());
    assert_eq!(group.members().unwrap(), vec![member.clone()]);
    assert!(group.contains(&member));
    let mut stale = member;
    stale.start_token.push('0');
    assert!(!group.contains(&stale));
    assert!(!group.contains(&super::identify(std::process::id()).unwrap()));
    group.terminate().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(15));
    group.kill().unwrap();
    assert!(RecordedGroup::from_pid(0).is_none());
    assert!(RecordedGroup::from_pid(1).is_none());
}

#[cfg(target_os = "macos")]
fn ending_group_still_there(states: &str) -> Option<bool> {
    let mut exiting = false;
    for state in states.lines().map(str::trim_start) {
        if !state.starts_with('Z') {
            exiting = true;
            if !state.contains('E') {
                return None;
            }
        }
    }
    Some(exiting)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_member_that_is_exiting_is_no_refusal_but_ending_group_still_there() {
    assert_eq!(ending_group_still_there("Z\n"), Some(false));
    assert_eq!(ending_group_still_there("Z+\nZ\n"), Some(false));
    assert_eq!(ending_group_still_there("?E\n"), Some(true));
    assert_eq!(ending_group_still_there("Z\n?Es\n"), Some(true));
    for alive in ["S\n", "?\n", "Z\nR+\n", "?E\nSs\n"] {
        assert_eq!(ending_group_still_there(alive), None, "{alive}");
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn stopping_an_unreaped_group_succeeds() {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    use std::os::unix::process::CommandExt;

    let mut child = Command::new("/usr/bin/true")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = Pid::from_child(&child);
    waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    )
    .unwrap();
    let group = RecordedGroup(pid);
    let terminated = group.terminate();
    let killed = group.kill();
    let existed = group.exists();
    assert!(child.wait().unwrap().success());
    terminated.unwrap();
    killed.unwrap();
    assert!(!existed.unwrap());
    group.kill().unwrap();
    assert!(!group.exists().unwrap());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_group_finishes_when_its_last_process_exits_before_reaping() {
    use rustix::process::{WaitId, WaitIdOptions, waitid};
    use std::os::unix::process::CommandExt;

    let mut child = Command::new("sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let group = RecordedGroup::from_pid(child.id()).unwrap();
    let mut sibling = Command::new("sleep")
        .arg("60")
        .process_group(child.id().try_into().unwrap())
        .spawn()
        .unwrap();
    let finished = || {
        !group
            .has_live_members(Instant::now() + std::time::Duration::from_secs(3))
            .unwrap()
    };
    let leader_running = !finished();
    child.kill().unwrap();
    waitid(
        WaitId::Pid(Pid::from_child(&child)),
        WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
    )
    .unwrap();
    let still_running = !finished();
    sibling.kill().unwrap();
    sibling.wait().unwrap();
    let finished = finished();
    child.wait().unwrap();
    assert!(leader_running);
    assert!(still_running, "another process in the group is running");
    assert!(finished, "the group contains only an unreaped process");
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn wait_for_leader_waits_for_delayed_setsid_and_rejects_non_leaders() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    use std::time::Duration;

    let mut delayed = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            "import os, sys; sys.stdout.write('ready\\n'); sys.stdout.flush(); sys.stdin.readline(); os.setsid(); sys.stdin.readline()",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(delayed.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    let delayed_group = RecordedGroup::from_pid(delayed.id()).unwrap();
    let before_setsid = delayed_group.has_leader();
    let mut delayed_stdin = delayed.stdin.take().unwrap();
    let trigger = std::thread::spawn(move || {
        let _ = delayed_stdin.write_all(b"go\n");
        let _ = delayed_stdin.flush();
        delayed_stdin
    });
    let after_setsid = delayed_group.wait_for_leader(Instant::now() + Duration::from_secs(2));
    let delayed_stdin = trigger.join().unwrap();
    drop(delayed_stdin);
    let _ = delayed.kill();
    let _ = delayed.wait();
    assert_eq!(ready.trim(), "ready");
    assert!(!before_setsid);
    assert!(after_setsid);

    let mut non_leader = Command::new("sleep").arg("60").spawn().unwrap();
    let non_leader_group = RecordedGroup::from_pid(non_leader.id()).unwrap();
    let stayed_non_leader =
        non_leader_group.wait_for_leader(Instant::now() + Duration::from_millis(30));
    let _ = non_leader.kill();
    let _ = non_leader.wait();
    let started = Instant::now();
    let exited_leader = non_leader_group.wait_for_leader(Instant::now() + Duration::from_secs(5));
    let exited_elapsed = started.elapsed();
    assert!(!stayed_non_leader);
    assert!(!exited_leader);
    assert!(
        exited_elapsed < Duration::from_secs(1),
        "{exited_elapsed:?}"
    );
}
