#![allow(dead_code)]

/// A child process a test started, such as a coordinator, killed and reaped
/// when this is dropped: on success, a failed assertion or any other panic
/// (issue #239). `std::process::Child` alone does neither, so a test that
/// keeps a bare `Child` past a statement that can panic leaves the process
/// running.
pub struct Owned(Option<std::process::Child>);
impl Owned {
    /// Starts `command` and owns the process from the moment it exists.
    pub fn spawn(command: &mut std::process::Command) -> Self {
        Self(Some(command.spawn().expect("start the child process")))
    }
    pub fn child(&mut self) -> &mut std::process::Child {
        self.0
            .as_mut()
            .expect("the child process was already stopped")
    }
    pub fn id(&self) -> u32 {
        self.0.as_ref().map_or(0, std::process::Child::id)
    }
    /// Kills and reaps the process now. Stopping one that is already gone
    /// does nothing.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    /// Gives up ownership, for a test that waits for the process itself.
    pub fn wait_with_output(mut self) -> std::process::Output {
        self.0
            .take()
            .expect("the child process was already stopped")
            .wait_with_output()
            .expect("wait for the child process")
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
pub struct Followers(pub std::path::PathBuf);

#[cfg(unix)]
impl Followers {
    fn running(&self) -> bool {
        std::process::Command::new("pgrep")
            .args(["-f", "--", &self.pattern()])
            .output()
            .is_ok_and(|out| out.status.success())
    }

    fn pattern(&self) -> String {
        format!("--state-dir {} promote --follow", self.0.display())
    }
}

#[cfg(unix)]
impl Drop for Followers {
    fn drop(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while self.running() && std::time::Instant::now() < deadline {
            let _ = std::process::Command::new("pkill")
                .args(["-KILL", "-f", "--", &self.pattern()])
                .status();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            std::thread::panicking() || !self.running(),
            "a promotion follower for {} outlived its test",
            self.0.display()
        );
    }
}

#[cfg(unix)]
pub fn alive(pid: i32) -> bool {
    rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid).unwrap()).is_ok()
}

/// Whether `pid` is still running: gone, or a zombie no parent has reaped
/// yet, is not. A process orphaned to an init that does not reap (some
/// Linux containers) stays a zombie, and [`alive`] still finds it. Use this
/// to wait for a process to end.
#[cfg(unix)]
pub fn running(pid: i32) -> bool {
    if !alive(pid) {
        return false;
    }
    let state = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    let state = String::from_utf8_lossy(&state.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// Waits up to 10 s for process `pid` to end (see [`running`]).
#[cfg(unix)]
#[track_caller]
pub fn process_gone(pid: i32) {
    super::waits::wait_until(
        &format!("process {pid} to end"),
        std::time::Duration::from_secs(10),
        || !running(pid),
    );
}
