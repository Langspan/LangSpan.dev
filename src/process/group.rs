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

#[derive(Clone, Debug)]
pub(crate) struct ProcessGroup {
    leader: rustix::process::Pid,
}

pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, ProcessGroup)> {
    use std::os::unix::process::CommandExt;
    let child = command.process_group(0).spawn()?;
    let leader = rustix::process::Pid::from_child(&child);
    Ok((child, ProcessGroup { leader }))
}

impl ProcessGroup {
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
        && let Some(leader) = i32::try_from(leader.pid)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
    {
        let _ = ProcessGroup { leader }.kill();
    }
}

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

    fn exists(pid: i32) -> bool {
        rustix::process::Pid::from_raw(pid)
            .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
    }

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
