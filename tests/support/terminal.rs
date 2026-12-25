use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::{pty, termios};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn pair(rows: u16, cols: u16) -> (File, OwnedFd) {
    let master = pty::openpt(pty::OpenptFlags::RDWR | pty::OpenptFlags::NOCTTY).unwrap();
    rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC).unwrap();
    pty::grantpt(&master).unwrap();
    pty::unlockpt(&master).unwrap();
    let name = pty::ptsname(&master, Vec::new()).unwrap();
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    resize(&slave, rows, cols);
    (File::from(master), slave)
}

/// Runs `command` as a person does: standard input is a terminal of their own,
/// and no agent's process is above it.
pub fn person(command: &mut Command) -> std::process::Output {
    let (_master, slave) = pair(24, 80);
    super::no_real_host(command).stdin(slave).output().unwrap()
}

pub fn answered(command: &mut Command, answer: &str) -> (bool, String) {
    let (mut master, slave) = pair(24, 80);
    let end = || Stdio::from(slave.try_clone().unwrap());
    let command = super::no_real_host(command);
    command.stdin(end()).stdout(end()).stderr(end());
    let mut child = super::super::Owned::spawn(command);
    send(&mut master, answer.as_bytes());
    let mut out = Vec::new();
    let done = loop {
        if readable(&master, Duration::from_millis(20)) {
            out.extend(read_chunk(&mut master).unwrap_or_default());
        } else if let Some(done) = child.child().try_wait().unwrap() {
            break done;
        }
    };
    (done.success(), plain(&out).replace("\r\n", "\n"))
}

pub fn resize(slave: &impl AsFd, rows: u16, cols: u16) {
    let size = termios::Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    termios::tcsetwinsize(slave, size).unwrap();
}

pub fn queued(slave: &impl AsFd) -> u64 {
    rustix::io::ioctl_fionread(slave).unwrap()
}

pub fn readable(fd: &impl AsFd, timeout: Duration) -> bool {
    let timeout = Timespec::try_from(timeout).unwrap();
    loop {
        let mut fds = [PollFd::new(fd, PollFlags::IN)];
        match rustix::event::poll(&mut fds, Some(&timeout)) {
            Ok(ready) => return ready > 0,
            Err(Errno::INTR) => {}
            Err(error) => panic!("{error}"),
        }
    }
}

pub fn read_chunk(master: &mut File) -> Option<Vec<u8>> {
    let mut buffer = vec![0; 65536];
    match master.read(&mut buffer) {
        Ok(0) => None,
        Ok(read) => {
            buffer.truncate(read);
            Some(buffer)
        }
        Err(error) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => None,
        Err(error) => panic!("{error}"),
    }
}

pub fn send(master: &mut File, bytes: &[u8]) {
    master.write_all(bytes).unwrap();
}

pub fn plain(bytes: &[u8]) -> String {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match escape_end(bytes, at) {
            Some(end) => at = end,
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn escape_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes[at] != 0x1b {
        return None;
    }
    match bytes.get(at + 1) {
        Some(b'[') => {
            let mut end = at + 2;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_digit() || *b == b';' || *b == b'?')
            {
                end += 1;
            }
            while bytes.get(end).is_some_and(|b| (b' '..=b'/').contains(b)) {
                end += 1;
            }
            bytes
                .get(end)
                .is_some_and(|b| (b'@'..=b'~').contains(b))
                .then_some(end + 1)
        }
        Some(b']') => bytes[at + 2..]
            .iter()
            .position(|b| *b == 0x07)
            .map(|bell| at + 2 + bell + 1),
        _ => None,
    }
}

pub fn flat(bytes: &[u8]) -> String {
    plain(bytes)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct Session {
    pub master: File,
    pub child: super::super::Owned,
    pub out: Vec<u8>,
}

impl Session {
    pub fn lead(command: &Command, rows: u16, cols: u16) -> Self {
        Self::lead_as("session", command, false, rows, cols)
    }

    pub fn lead_as(role: &str, command: &Command, clear_env: bool, rows: u16, cols: u16) -> Self {
        let (master, slave) = pair(rows, cols);
        let mut outer = super::stand_in::session(role, command, clear_env);
        outer
            .stdin(slave.try_clone().unwrap())
            .stdout(Stdio::null())
            .stderr(slave);
        let child = super::super::Owned::spawn(&mut outer);
        Self {
            master,
            child,
            out: Vec::new(),
        }
    }

    pub fn pump(&mut self, period: Duration) -> bool {
        let end = Instant::now() + period;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            if readable(&self.master, left.min(Duration::from_millis(500))) {
                match read_chunk(&mut self.master) {
                    Some(chunk) => self.out.extend(chunk),
                    None => return false,
                }
            }
        }
    }

    pub fn flat(&self) -> String {
        flat(&self.out)
    }

    pub fn send(&mut self, bytes: &[u8]) {
        send(&mut self.master, bytes);
    }

    pub fn exited(&mut self) -> bool {
        self.child.child().try_wait().unwrap().is_some()
    }
}
