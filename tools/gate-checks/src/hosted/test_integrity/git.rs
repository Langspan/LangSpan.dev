use std::cell::{Cell, RefCell};
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Fail {
    Timeout(String),
    Failed(String),
}

pub type R<T> = Result<T, Fail>;

thread_local! {
    static LIMIT: Cell<Option<(Instant, f64)>> = const { Cell::new(None) };
    static OWN_INDEX: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub struct OwnIndex(PathBuf);

impl OwnIndex {
    pub fn copied_from_the_checkout() -> R<OwnIndex> {
        let index = git(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
        let since_epoch = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "ls-test-integrity-{}-{}",
            std::process::id(),
            since_epoch.as_nanos()
        ));
        let failed = |e: std::io::Error| Fail::Failed(format!("copy of the index: {e}"));
        std::fs::create_dir(&dir).map_err(failed)?;
        let own = OwnIndex(dir);
        let copy = own.0.join("index");
        match std::fs::copy(index.trim_end_matches('\n'), &copy) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(failed(e)),
            _ => OWN_INDEX.set(Some(copy)),
        }
        Ok(own)
    }
}

impl Drop for OwnIndex {
    fn drop(&mut self) {
        OWN_INDEX.set(None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Limit;

impl Limit {
    pub fn start(seconds: f64) -> R<Limit> {
        if seconds <= 0.0 {
            return Err(Fail::Timeout(
                "timed out: no time left before the deadline".into(),
            ));
        }
        let end = Instant::now() + Duration::from_secs_f64(seconds.min(1e9));
        LIMIT.with(|l| l.set(Some((end, seconds))));
        Ok(Limit)
    }
}

impl Drop for Limit {
    fn drop(&mut self) {
        LIMIT.with(|l| l.set(None));
    }
}

fn expired() -> Option<String> {
    let (end, seconds) = LIMIT.with(Cell::get)?;
    (Instant::now() >= end).then(|| format!("timed out after {seconds:.2}s"))
}

pub fn tick() -> R<()> {
    match expired() {
        Some(message) => Err(Fail::Timeout(message)),
        None => Ok(()),
    }
}

pub fn remaining() -> bool {
    expired().is_none()
}

pub struct Out {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn py_list(args: &[String]) -> String {
    let items: Vec<String> = args.iter().map(|a| crate::py::repr(a)).collect();
    format!("[{}]", items.join(", "))
}

pub fn called_process_error(args: &[String], code: i32) -> String {
    format!(
        "CalledProcessError: Command '{}' returned non-zero exit status {code}.",
        py_list(args)
    )
}

pub fn run(args: &[String], input: Option<Vec<u8>>) -> R<Out> {
    tick()?;
    let mut command = Command::new(&args[0]);
    command
        .args(&args[1..])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    if let Some(index) = OWN_INDEX.with_borrow(Clone::clone) {
        command.env("GIT_INDEX_FILE", index);
    }
    let mut child = command
        .spawn()
        .map_err(|e| Fail::Failed(format!("FileNotFoundError: {e}")))?;
    let writer = match (input, child.stdin.take()) {
        (Some(bytes), Some(mut stdin)) => Some(std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        })),
        _ => None,
    };
    fn drain<P: Read + Send + 'static>(
        pipe: Option<P>,
    ) -> Option<std::thread::JoinHandle<Vec<u8>>> {
        pipe.map(|mut p| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = p.read_to_end(&mut buf);
                buf
            })
        })
    }
    let mut pipes = [drain(child.stdout.take()), drain(child.stderr.take())];
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| Fail::Failed(e.to_string()))? {
            break status;
        }
        if let Some(message) = expired() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fail::Timeout(message));
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let mut take = |i: usize| {
        pipes[i]
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    };
    let (stdout, stderr) = (take(0), take(1));
    Ok(Out {
        code: status.code().unwrap_or(-1),
        stdout,
        stderr,
    })
}

pub fn args(prefix: &[&str], rest: &[&str]) -> Vec<String> {
    prefix
        .iter()
        .chain(rest)
        .map(|s| (*s).to_string())
        .collect()
}

pub fn git(rest: &[&str]) -> R<String> {
    let argv = args(
        &[
            "git",
            "--no-optional-locks",
            "-c",
            "core.attributesFile=/dev/null",
        ],
        rest,
    );
    checked(&argv, None).map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn checked(argv: &[String], input: Option<Vec<u8>>) -> R<Vec<u8>> {
    let out = run(argv, input)?;
    if out.code != 0 {
        let failed = called_process_error(argv, out.code);
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(Fail::Failed(match said.trim() {
            "" => failed,
            said => format!("{failed} {said}"),
        }));
    }
    Ok(out.stdout)
}

pub fn blobs(rev: &str, paths: &[String]) -> R<Vec<(String, String, Vec<u8>)>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let input: String = paths.iter().map(|p| format!("{rev}:{p}\n")).collect();
    let argv = args(&["git", "--no-optional-locks", "cat-file", "--batch"], &[]);
    let raw = checked(&argv, Some(input.into_bytes()))?;
    let mut out: Vec<(String, String, Vec<u8>)> = Vec::new();
    let mut pos = 0;
    let bad = || Fail::Failed("ValueError: substring not found".into());
    for path in paths {
        let newline = raw
            .get(pos..)
            .and_then(|r| r.iter().position(|&b| b == b'\n'))
            .map(|i| i + pos)
            .ok_or_else(bad)?;
        let header: Vec<&[u8]> = raw[pos..newline]
            .split(u8::is_ascii_whitespace)
            .filter(|w| !w.is_empty())
            .collect();
        if header.last().is_none_or(|w| *w == b"missing") || header.len() < 3 {
            pos = newline + 1;
            continue;
        }
        let size: usize = std::str::from_utf8(header[2])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| Fail::Failed("ValueError: invalid literal for int()".into()))?;
        let body = raw
            .get(newline + 1..(newline + 1 + size).min(raw.len()))
            .unwrap_or_default()
            .to_vec();
        let oid = String::from_utf8_lossy(header[0]).into_owned();
        match out.iter_mut().find(|(p, _, _)| p == path) {
            Some(slot) => *slot = (path.clone(), oid, body),
            None => out.push((path.clone(), oid, body)),
        }
        pos = newline + 1 + size + 1;
    }
    Ok(out)
}
