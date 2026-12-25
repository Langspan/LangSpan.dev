use langspan::protocol::{Request, Response};
use langspan_core::{Command, Outcome};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::ExitStatusExt,
    },
    path::Path,
    process::{ChildStdin, ExitStatus, Stdio},
    thread::JoinHandle,
    time::Duration,
};

pub const DAEMON: [&str; 4] = ["-c", "read _", "langspan", "daemon"];

#[derive(Clone, Copy, PartialEq)]
pub enum Answers {
    AtOnce,
    WhoItIsOnlyAtTheFourthQuestion,
    ButNotWhoItIs,
}

/// A coordinator that speaks the protocol before this build's.
pub struct Older {
    pub pid: u32,
    ended: JoinHandle<ExitStatus>,
    waits: Option<ChildStdin>,
}

impl Older {
    pub fn answers_at(state: &Path, version: Option<&'static str>, process: [&str; 4]) -> Self {
        Self::that(Answers::AtOnce, state, version, process)
    }

    pub fn that(
        answers: Answers,
        state: &Path,
        version: Option<&'static str>,
        process: [&str; 4],
    ) -> Self {
        let _ = fs::remove_file(state.join("daemon.lock"));
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(state.join("daemon.lock"))
            .unwrap();
        lock.try_lock().unwrap();
        let socket = state.join("daemon.sock");
        let _ = fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        let mut earlier = std::process::Command::new("/bin/sh")
            .args(process)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let waits = earlier.stdin.take();
        let pid = earlier.id();
        std::thread::spawn(move || {
            let mut unanswered = Vec::new();
            let mut asked_who = 0;
            for mut stream in listener.incoming().flatten() {
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                let Some(version) = version else {
                    unanswered.push(stream);
                    continue;
                };
                let answer = answer(&line, version, pid);
                asked_who += usize::from(matches!(answer.outcome, Outcome::Version { .. }));
                let is_silent = match answers {
                    Answers::AtOnce => false,
                    Answers::WhoItIsOnlyAtTheFourthQuestion => asked_who < 4,
                    Answers::ButNotWhoItIs => true,
                };
                if is_silent && matches!(answer.outcome, Outcome::Version { .. }) {
                    continue;
                }
                let _ = writeln!(stream, "{}", serde_json::to_string(&answer).unwrap());
            }
        });
        let ended = std::thread::spawn(move || {
            let status = earlier.wait().unwrap();
            let _ = fs::remove_file(socket);
            drop(lock);
            status
        });
        started_on_demand_just_now(state, &pid.to_string());
        Self { pid, ended, waits }
    }

    pub fn runs(&self) -> bool {
        !self.ended.is_finished()
    }

    /// The signal that ended it: this one's, if nobody else sent any.
    pub fn ended_by(self) -> Option<i32> {
        if self.runs() {
            let pid = rustix::process::Pid::from_raw(i32::try_from(self.pid).unwrap()).unwrap();
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
        let status = self.ended.join().unwrap();
        drop(self.waits);
        status.signal()
    }
}

fn answer(line: &str, version: &str, pid: u32) -> Response {
    let asked: serde_json::Value = serde_json::from_str(line).unwrap();
    let earlier = langspan::protocol::PROTOCOL_VERSION - 1;
    let outcome = if asked["version"] == earlier {
        Outcome::Version {
            version: version.into(),
            pid,
        }
    } else {
        Outcome::Error {
            code: "unsupported_version".into(),
            message: "restart the daemon after upgrading LangSpan".into(),
        }
    };
    Response {
        version: earlier,
        request_id: asked["request_id"].as_str().unwrap().into(),
        replayed: false,
        generation: 0,
        lease_valid: None,
        outcome,
    }
}

pub fn started_on_demand_just_now(state: &Path, by_whom: &str) {
    #[cfg(target_os = "linux")]
    let since_boot = rustix::time::ClockId::Boottime;
    #[cfg(not(target_os = "linux"))]
    let since_boot = rustix::time::ClockId::Monotonic;
    let now = rustix::time::clock_gettime(since_boot);
    let started = format!("{} {by_whom}", now.tv_sec * 1000);
    let autostart = state.join("autostart.lock");
    fs::write(&autostart, started).unwrap();
    fs::set_permissions(&autostart, fs::Permissions::from_mode(0o600)).unwrap();
}

/// The version and process of the coordinator, once it is of this build.
#[track_caller]
pub fn replaced(state: &Path) -> (String, u32) {
    let mut answer = None;
    super::wait_until("this build's coordinator", Duration::from_secs(60), || {
        let ask = Request::new("read", Command::Version);
        let said = langspan::ipc::client::call(state, &ask);
        if let Ok(Outcome::Version { version, pid }) = said.map(|said| said.outcome) {
            answer = Some((version, pid));
        }
        answer.is_some()
    });
    answer.unwrap()
}
