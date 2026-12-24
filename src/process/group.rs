//! Children that end together, in a process group. A check, notifier or helper LangSpan starts is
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
/// Clones name the same group.
#[derive(Clone, Debug)]
pub(crate) struct ProcessGroup {
    leader: rustix::process::Pid,
}

/// Starts `command` in a process group of its own.
pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, ProcessGroup)> {
    use std::os::unix::process::CommandExt;
    let child = command.process_group(0).spawn()?;
    let leader = rustix::process::Pid::from_child(&child);
    Ok((child, ProcessGroup { leader }))
}

impl ProcessGroup {
    /// Kills every process still in the group.
    pub(crate) fn kill(&self) -> io::Result<()> {
        rustix::process::kill_process_group(self.leader, rustix::process::Signal::KILL)?;
        Ok(())
    }
}

pub(crate) fn note(child: &Child, file: &Path) -> Result<(), crate::Error> {
    let leader = crate::process::identify(child.id())?;
    Ok(std::fs::write(file, serde_json::to_vec(&leader)?)?)
}

pub(crate) fn noted(file: &Path) -> Option<langspan_core::ProcessIdentity> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

pub(crate) fn end_noted(leader: &langspan_core::ProcessIdentity) {
    if crate::process::probe(leader) == langspan_core::LivenessStatus::Alive
        && let Some(leader) = i32::try_from(leader.pid).ok().and_then(Pid::from_raw)
    {
        let _ = ProcessGroup { leader }.kill();
    }
}

/// Starts `command` to outlive this process: in its own process group, so a
/// signal to the host's (Ctrl-C in its terminal) does not stop it.
pub(crate) fn spawn_detached(command: &mut Command) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    command.process_group(0).spawn()
}

#[cfg(test)]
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

use rustix::process::Pid;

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
