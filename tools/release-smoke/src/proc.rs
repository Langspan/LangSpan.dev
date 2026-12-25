use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

pub const PAST_LIMIT: &str = "ran past its";

pub const TEXT_FILE_BUSY_ATTEMPTS: u32 = 10;

pub fn start_retrying_while_a_forked_child_holds_the_binary_open<T>(
    shown: &str,
    mut spawn: impl FnMut() -> io::Result<T>,
) -> Result<T, String> {
    let mut attempt = 1;
    loop {
        match spawn() {
            Ok(started) => return Ok(started),
            Err(error) if error.kind() != io::ErrorKind::ExecutableFileBusy => {
                return Err(format!("could not start {shown}: {error}"));
            }
            Err(error) if attempt == TEXT_FILE_BUSY_ATTEMPTS => {
                return Err(format!(
                    "could not start {shown}: {error}; still busy after {TEXT_FILE_BUSY_ATTEMPTS} attempts"
                ));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(10 * u64::from(attempt)));
                attempt += 1;
            }
        }
    }
}

pub struct Ran {
    pub shown: String,
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
    pub elapsed: Duration,
}

impl Ran {
    pub fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }

    pub fn require_success(&self) -> Result<&Self, String> {
        if self.status.success() {
            return Ok(self);
        }
        Err(format!(
            "{} exited with {}:\n{}",
            self.shown,
            self.status,
            tail(&self.text(), 40)
        ))
    }
}

pub fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn drain(source: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut source) = source {
            let _ = source.read_to_end(&mut bytes);
        }
        let _ = sender.send(bytes);
    });
    receiver
}

fn waiter(mut child: Child) -> Receiver<std::io::Result<ExitStatus>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(child.wait());
    });
    receiver
}

pub fn signal_group(pid: u32, signal: &str) {
    let _ = Command::new("kill")
        .args(["-s", signal, "--", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn remaining(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

pub fn run(command: &mut Command, limit: Duration) -> Result<Ran, String> {
    run_with(command, Stdio::null(), limit)
}

pub fn on_a_terminal(program: &str, args: &[&str]) -> Vec<String> {
    let words = [&[program], args].concat();
    if cfg!(target_os = "macos") {
        let quiet = ["-q", "/dev/null"].into_iter();
        return quiet.chain(words).map(str::to_owned).collect();
    }
    let line: Vec<String> = words.iter().map(|word| format!("'{word}'")).collect();
    vec!["-qec".into(), line.join(" "), "/dev/null".into()]
}

#[derive(Debug, PartialEq, Eq)]
pub struct Parent {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

pub fn parents(listing: &str, from: u32) -> Vec<Parent> {
    let find = |wanted: u32| {
        listing.lines().find_map(|line| {
            let (pid, rest) = line.trim().split_once(char::is_whitespace)?;
            let (parent, program) = rest.trim_start().split_once(char::is_whitespace)?;
            let (pid, parent) = (pid.parse().ok()?, parent.parse().ok()?);
            let name = program.trim().rsplit('/').next()?.to_owned();
            (pid == wanted).then_some(Parent { pid, parent, name })
        })
    };
    let above = |one: &Parent| find(one.parent).filter(|next| next.pid != one.pid);
    std::iter::successors(find(from), above).take(64).collect()
}

pub fn above_this() -> Vec<Parent> {
    let mut ps = Command::new("ps");
    let listed = run(
        ps.args(["-axo", "pid=,ppid=,comm="]),
        Duration::from_secs(60),
    );
    let listing = listed.map_or_else(|_| String::new(), |listed| listed.stdout);
    parents(&listing, std::process::id())
}

pub fn shown(chain: &[Parent]) -> String {
    if chain.is_empty() {
        return "the process list could not be read".into();
    }
    let line = |one: &Parent| format!("\n{} {} {}", one.pid, one.parent, one.name);
    format!(
        "pid parent program{}",
        chain.iter().map(line).collect::<String>()
    )
}

pub fn answered(command: &mut Command, answer: &str, limit: Duration) -> Result<Ran, String> {
    let typed = |error| format!("type the answer: {error}");
    let (read, mut keyboard) = io::pipe().map_err(typed)?;
    keyboard.write_all(answer.as_bytes()).map_err(typed)?;
    let ran = run_with(command, read.into(), limit);
    drop(keyboard);
    ran
}

pub fn run_with(command: &mut Command, stdin: Stdio, limit: Duration) -> Result<Ran, String> {
    let shown = format!("{:?}", command.get_program()).replace('"', "")
        + &command
            .get_args()
            .map(|arg| format!(" {}", arg.to_string_lossy()))
            .collect::<String>();
    let started = Instant::now();
    let deadline = started + limit;
    command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child =
        start_retrying_while_a_forked_child_holds_the_binary_open(&shown, || command.spawn())?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let pid = child.id();
    let status = match waiter(child).recv_timeout(limit) {
        Ok(status) => status.map_err(|error| format!("waiting for {shown}: {error}"))?,
        Err(_) => {
            signal_group(pid, "KILL");
            return Err(format!(
                "{shown} {PAST_LIMIT} {limit:?} limit; its process group was killed"
            ));
        }
    };
    let elapsed = started.elapsed();
    let collect = |receiver: Receiver<Vec<u8>>, name: &str| {
        receiver
            .recv_timeout(remaining(deadline).max(Duration::from_secs(5)))
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .map_err(|_| {
                signal_group(pid, "KILL");
                format!("{shown} exited but a process it started kept its {name} open")
            })
    };
    Ok(Ran {
        stdout: collect(stdout, "stdout")?,
        stderr: collect(stderr, "stderr")?,
        shown,
        status,
        elapsed,
    })
}

pub struct Background {
    pid: u32,
    exited: Receiver<std::io::Result<ExitStatus>>,
    lines: Receiver<String>,
    seen: Vec<String>,
    stopped: bool,
}

impl Background {
    pub fn start(
        command: &mut Command,
        ready: &str,
        limit: Duration,
    ) -> Result<Background, String> {
        let shown = format!("{command:?}");
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .process_group(0);
        let mut child =
            start_retrying_while_a_forked_child_holds_the_binary_open(&shown, || command.spawn())?;
        let (sender, lines) = mpsc::channel();
        let stderr = child.stderr.take();
        std::thread::spawn(move || {
            if let Some(stderr) = stderr {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            }
        });
        let pid = child.id();
        let mut background = Background {
            pid,
            exited: waiter(child),
            lines,
            seen: Vec::new(),
            stopped: false,
        };
        let deadline = Instant::now() + limit;
        loop {
            match background.lines.recv_timeout(remaining(deadline)) {
                Ok(line) => {
                    let found = line.contains(ready);
                    background.seen.push(line);
                    if found {
                        return Ok(background);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "{shown} did not report {ready} within {limit:?}:\n{}",
                        background.output()
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let status = match background.exited.recv_timeout(Duration::from_secs(5)) {
                        Ok(status) => {
                            background.stopped = true;
                            format!("{status:?}")
                        }
                        Err(_) => "an unknown status, with its stderr closed".into(),
                    };
                    return Err(format!(
                        "{shown} exited with {status} before it reported {ready}:\n{}",
                        background.output()
                    ));
                }
            }
        }
    }

    pub fn everything(&mut self) -> String {
        self.seen.extend(self.lines.try_iter());
        self.seen.join("\n")
    }

    pub fn output(&mut self) -> String {
        tail(&self.everything(), 40)
    }

    pub fn stop(&mut self, limit: Duration) -> Result<(), String> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        signal_group(self.pid, "TERM");
        match self.exited.recv_timeout(limit) {
            Ok(_) => Ok(()),
            Err(_) => {
                signal_group(self.pid, "KILL");
                let pid = self.pid;
                Err(format!(
                    "process {pid} did not stop within {limit:?} of SIGTERM; its group was killed:\n{}",
                    self.output()
                ))
            }
        }
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if !self.stopped {
            signal_group(self.pid, "KILL");
        }
    }
}
