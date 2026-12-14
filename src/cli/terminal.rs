use std::{io, path::Path};

pub(crate) fn terminal_closed() -> std::io::Result<bool> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let input = std::io::stdin();
    let mut fds = [PollFd::new(&input, PollFlags::IN)];
    match poll(&mut fds, Some(&Timespec::default())) {
        Ok(_) => Ok(fds.first().is_some_and(|fd| {
            fd.revents()
                .intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL)
        })),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// While the terminal interface draws, standard error goes to `live.log` in the state
/// directory, owner-only and rewritten by each run. Dropping it restores stderr.
pub(crate) struct Quiet(std::os::fd::OwnedFd);

impl Quiet {
    pub(crate) fn start(state: &Path) -> Result<Self, crate::Error> {
        use std::os::{fd::AsFd, unix::fs::OpenOptionsExt};
        let saved = rustix::io::dup(io::stderr().as_fd()).map_err(io::Error::from)?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(state.join("live.log"))?;
        rustix::stdio::dup2_stderr(&log).map_err(io::Error::from)?;
        Ok(Self(saved))
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        let _ = rustix::stdio::dup2_stderr(&self.0);
    }
}
