use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::Fail;

pub const OUT_BYTES: usize = 16 * 1024 * 1024;
pub const LOG_BYTES: usize = 32 * 1024 * 1024;
const ERR_BYTES: usize = 64 * 1024;
const CHUNK: usize = 64 * 1024;
pub const TIMEOUT_S: u64 = 60;

pub struct Ran {
    pub code: i32,
    pub out: Vec<u8>,
    pub first: String,
    pub full: bool,
}

#[derive(Default)]
struct Watch {
    reaped: bool,
    expired: bool,
}

fn exited(pid: i32) {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return;
        }
    }
}

pub fn run_capped(
    cmd: &[String],
    limit: usize,
    timeout_s: u64,
    stdin: Option<&str>,
    env: Option<Vec<(OsString, OsString)>>,
) -> Result<Ran, Fail> {
    let mut command = Command::new(&cmd[0]);
    command
        .args(&cmd[1..])
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(env) = env {
        command.env_clear().envs(env);
    }
    let mut child = command.spawn().map_err(|e| {
        Fail::Caught(format!(
            "{}: {}",
            cmd[0],
            crate::py::os_error(&e, Path::new(&cmd[0]))
        ))
    })?;
    let pid = child.id() as i32;
    let watch = Arc::new(Mutex::new(Watch::default()));
    let (stop, stopped) = mpsc::channel::<()>();
    let timer = {
        let watch = Arc::clone(&watch);
        std::thread::spawn(move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) =
                stopped.recv_timeout(Duration::from_secs(timeout_s))
            {
                let mut state = watch.lock().unwrap_or_else(|p| p.into_inner());
                if !state.reaped {
                    state.expired = true;
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        })
    };
    let err = Arc::new(Mutex::new(Vec::new()));
    let (done, finished) = mpsc::channel::<()>();
    let mut helpers = 0;
    if let Some(mut pipe) = child.stderr.take() {
        let err = Arc::clone(&err);
        let done = done.clone();
        helpers += 1;
        std::thread::spawn(move || {
            let mut chunk = vec![0u8; CHUNK];
            while let Ok(n) = pipe.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut kept = err.lock().unwrap_or_else(|p| p.into_inner());
                let room = ERR_BYTES.saturating_sub(kept.len()).min(n);
                kept.extend_from_slice(&chunk[..room]);
            }
            let _ = done.send(());
        });
    }
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let bytes = text.as_bytes().to_vec();
        let done = done.clone();
        helpers += 1;
        std::thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
            drop(pipe);
            let _ = done.send(());
        });
    }
    drop(done);
    let mut out = Vec::new();
    let mut full = false;
    if let Some(mut pipe) = child.stdout.take() {
        let mut chunk = vec![0u8; CHUNK];
        loop {
            let want = CHUNK.min(limit + 1 - out.len());
            let n = match pipe.read(&mut chunk[..want]) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            out.extend_from_slice(&chunk[..n]);
            if out.len() > limit {
                full = true;
                let _ = child.kill();
                break;
            }
        }
    }
    exited(pid);
    watch.lock().unwrap_or_else(|p| p.into_inner()).reaped = true;
    let status = child.wait();
    let _ = stop.send(());
    let _ = timer.join();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    for _ in 0..helpers {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if finished.recv_timeout(left).is_err() {
            break;
        }
    }
    if watch.lock().unwrap_or_else(|p| p.into_inner()).expired {
        return Err(Fail::Caught(format!(
            "{} {} timed out after {timeout_s} s; stopped it",
            cmd[0],
            cmd.get(1).map_or("", String::as_str)
        )));
    }
    let code = match status {
        Ok(status) => status.code().unwrap_or_else(|| {
            use std::os::unix::process::ExitStatusExt;
            -status.signal().unwrap_or(0)
        }),
        Err(e) => return Err(Fail::Crash(e.to_string())),
    };
    let err = err.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let decoded = String::from_utf8_lossy(&err);
    let first = crate::py::splitlines(crate::py::strip(&decoded))
        .first()
        .map_or("no message".to_string(), |l| l.to_string());
    out.truncate(limit);
    Ok(Ran {
        code,
        out,
        first,
        full,
    })
}

pub fn gh(args: &[&str], stdin: Option<&str>) -> Result<String, Fail> {
    let mut cmd = vec!["gh".to_string()];
    cmd.extend(args.iter().map(|a| a.to_string()));
    let ran = run_capped(&cmd, OUT_BYTES, TIMEOUT_S, stdin, None)?;
    if ran.full {
        return Err(Fail::Caught(format!(
            "gh {} printed more than {OUT_BYTES} bytes; stopped it",
            args[0]
        )));
    }
    if ran.code != 0 {
        return Err(Fail::Caught(format!(
            "gh {} {} exited {}: {}",
            args[0],
            args.get(1).copied().unwrap_or(""),
            ran.code,
            ran.first
        )));
    }
    Ok(String::from_utf8_lossy(&ran.out).into_owned())
}
