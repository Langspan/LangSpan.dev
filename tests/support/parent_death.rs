use super::support::{Owned, alive, wait_for, wait_until};
use rustix::process::{
    Pid, Signal, getpgid, getpgrp, kill_process, kill_process_group, test_kill_process_group,
};
use std::{fs, os::unix::process::ExitStatusExt, path::Path, process::Command, time::Duration};

pub(super) fn kill_caller(command: &mut Command, pids: &Path, signal: Signal) {
    let mut caller = Owned::spawn(command);
    let (child, helper) = wait_for("child and helper PIDs", Duration::from_secs(5), || {
        let record = fs::read_to_string(pids).map_err(|error| error.to_string())?;
        let (child, helper) = record.trim().split_once(' ').ok_or(record.clone())?;
        Ok((
            child.parse::<i32>().unwrap(),
            helper.parse::<i32>().unwrap(),
        ))
    });
    assert!(alive(child) && alive(helper));
    let group = getpgid(Pid::from_raw(child)).unwrap();
    assert_eq!(getpgid(Pid::from_raw(helper)).unwrap(), group);
    assert_ne!(group, getpgrp());
    struct Cleanup(Pid);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if std::thread::panicking() {
                let _ = kill_process_group(self.0, Signal::KILL);
            }
        }
    }
    let _cleanup = Cleanup(group);
    if signal == Signal::KILL {
        kill_process_group(group, Signal::STOP).unwrap();
    }
    kill_process(Pid::from_child(caller.child()), signal).unwrap();
    let status = wait_for("signalled caller to exit", Duration::from_secs(5), || {
        caller
            .child()
            .try_wait()
            .unwrap()
            .ok_or("still running".into())
    });
    assert_eq!(status.signal(), Some(signal.as_raw()));
    wait_until(
        "child, helper and group to disappear",
        Duration::from_secs(5),
        || {
            !alive(child)
                && !alive(helper)
                && test_kill_process_group(group) == Err(rustix::io::Errno::SRCH)
        },
    );
}
