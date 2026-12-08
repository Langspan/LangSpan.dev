//! Launch one enrolled native Codex job over a private app-server connection.
use super::{
    Host, Pick, Setup, host,
    worker_commit_channel::{self, WorkerCommitChannel},
    worker_commit_evidence::NativeEvidence,
    worker_commit_publisher::WorkerCommitJob,
};
use crate::{Error, process::group};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

const FRAME: usize = 2 << 20;
const START_TIMEOUT: Duration = Duration::from_secs(25);

struct Connection {
    input: ChildStdin,
    output: mpsc::Receiver<Result<Value, String>>,
    early: Vec<Value>,
}

impl Connection {
    fn new(input: ChildStdin, output: ChildStdout) -> Result<Self, Error> {
        let (send, recv) = mpsc::sync_channel(4);
        std::thread::Builder::new()
            .name("codex-native-output".into())
            .spawn(move || {
                let mut reader = BufReader::new(output);
                loop {
                    let mut line = Vec::new();
                    let parsed = Read::by_ref(&mut reader)
                        .take(FRAME as u64 + 1)
                        .read_until(b'\n', &mut line)
                        .map_err(|_| "native output read failed".to_owned())
                        .and_then(|n| {
                            if n == 0 || n > FRAME || line.last() != Some(&b'\n') {
                                Err("native connection closed or exceeded its frame limit".into())
                            } else {
                                serde_json::from_slice(&line)
                                    .map_err(|_| "invalid native protocol message".into())
                            }
                        });
                    let done = parsed.is_err();
                    if send.send(parsed).is_err() || done {
                        break;
                    }
                }
            })?;
        Ok(Self {
            input,
            output: recv,
            early: Vec::new(),
        })
    }

    fn send(&mut self, value: Value) -> Result<(), Error> {
        serde_json::to_writer(&mut self.input, &value)?;
        self.input.write_all(b"\n")?;
        self.input.flush()?;
        Ok(())
    }

    fn receive(&self, deadline: Instant) -> Result<Value, Error> {
        Ok(self
            .output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| "timed out or lost native Codex connection")??)
    }

    fn request(&mut self, id: u32, method: &str, params: Value) -> Result<Value, Error> {
        self.send(json!({"id":id,"method":method,"params":params}))?;
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            let mut message = self.receive(deadline)?;
            if message.get("id").and_then(Value::as_u64) == Some(u64::from(id))
                && message.get("method").is_none()
            {
                if message.get("error").is_some() {
                    return Err(format!("native {method} request failed").into());
                }
                return message
                    .get_mut("result")
                    .map(Value::take)
                    .ok_or_else(|| "native response missing result".into());
            }
            if message.get("id").is_some() {
                return Err("native host requested an unsupported client operation".into());
            }
            if matches!(
                message.get("method").and_then(Value::as_str),
                Some("item/completed" | "turn/completed")
            ) {
                if self.early.len() >= 8 {
                    return Err("too many early native events".into());
                }
                self.early.push(message);
            }
        }
    }

    fn monitor(
        &mut self,
        evidence: &Mutex<NativeEvidence>,
        thread: &str,
        turn: &str,
        log: &mut File,
        deadline: Instant,
    ) -> Result<(), Error> {
        let mut early = std::mem::take(&mut self.early).into_iter();
        loop {
            let m = match early.next() {
                Some(m) => m,
                None => self.receive(deadline)?,
            };
            if m.get("id").is_some() {
                return Err("native host requested an unsupported client operation".into());
            }
            let p = required(&m, "params")?;
            match m.get("method").and_then(Value::as_str) {
                Some("item/completed") => {
                    evidence
                        .lock()
                        .map_err(|_| "native evidence unavailable")?
                        .completed_item(p)?;
                    if required(p, "threadId")? == thread && required(p, "turnId")? == turn {
                        let item = required(p, "item")?;
                        match item.get("type").and_then(Value::as_str) {
                            Some("agentMessage") => {
                                if let Some(text) = item.get("text").and_then(Value::as_str) {
                                    writeln!(log, "{text}")?;
                                }
                            }
                            Some("commandExecution") => {
                                if let Some(output) =
                                    item.get("aggregatedOutput").and_then(Value::as_str)
                                {
                                    writeln!(log, "{output}")?;
                                }
                                if let Some(code) = item.get("exitCode").and_then(Value::as_i64) {
                                    writeln!(log, "Command exited with status {code}.")?;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Some("turn/completed") => {
                    if required(p, "threadId")? == thread
                        && required(required(p, "turn")?, "id")? == turn
                        && required(required(p, "turn")?, "status")? == "completed"
                    {
                        return Ok(());
                    }
                    return Err("native turn did not complete successfully".into());
                }
                _ => {}
            }
        }
    }
}

pub(super) fn required<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Error> {
    value
        .get(key)
        .ok_or_else(|| format!("native record is missing {key}").into())
}

fn native_id(value: &Value) -> Result<String, Error> {
    let id = value
        .as_str()
        .filter(|s| {
            s.len() == 36
                && s.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        })
        .ok_or("native response did not contain a thread or turn UUID")?;
    Ok(id.to_owned())
}

pub(super) fn start(
    setup: &Setup,
    pick: &Pick,
    prompt: &str,
    log: File,
    at_ms: u64,
) -> Result<(Child, WorkerCommitChannel), Error> {
    let root = setup.root.canonicalize()?;
    let branch = host::current_local_branch(&root)?
        .ok_or("enrolled worktree needs its registered branch")?;
    let workspace = super::registered_workspace_id(&setup.state_dir, &root)?;
    host::verify_codex_policy_boundary(&setup.state_dir, &root, &[])?;
    let job_id = format!(
        "wcj-{}-{}-{at_ms}-{}",
        pick.issue,
        pick.attempt,
        worker_commit_channel::random_token()?
    );
    let endpoint = worker_commit_channel::endpoint(&setup.state_dir, job_id.clone())?;
    let command = group::GroupCommand::prepare(&setup.host, |command| {
        host::configure_native_worker(command, setup, pick, &endpoint)?;
        command
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log.try_clone()?));
        Ok(())
    })?;
    let (mut child, group) = command.spawn()?;
    let started = (|| -> Result<_, Error> {
        let mut conn = Connection::new(
            child.stdin.take().ok_or("native stdin unavailable")?,
            child.stdout.take().ok_or("native stdout unavailable")?,
        )?;
        conn.request(
            1,
            "initialize",
            json!({"clientInfo":{"name":"langspan_dispatch","version":env!("CARGO_PKG_VERSION")}}),
        )?;
        conn.send(json!({"method":"initialized","params":{}}))?;
        let launch = conn.request(
            2,
            "thread/start",
            json!({"cwd":root,"model":pick.model,
            "approvalPolicy":"never","ephemeral":true}),
        )?;
        let id = native_id(required(required(&launch, "thread")?, "id")?)?;
        if required(&launch, "cwd")?.as_str().map(Path::new) != Some(&root)
            || required(&launch, "approvalPolicy")? != "never"
            || required(required(&launch, "sandbox")?, "type")? != "workspaceWrite"
        {
            return Err("native Codex returned a different workspace or permission profile".into());
        }
        let roots = required(required(&launch, "sandbox")?, "writableRoots")?
            .as_array()
            .ok_or("native writable roots missing")?;
        let roots: Vec<_> = roots
            .iter()
            .map(|v| {
                v.as_str()
                    .map(std::path::PathBuf::from)
                    .ok_or("invalid native writable root")
            })
            .collect::<Result<_, _>>()?;
        if roots.iter().any(|p| p != &root) {
            return Err("native Codex returned unexpected writable roots".into());
        }
        host::verify_codex_policy_boundary(&setup.state_dir, &root, &roots)?;
        let job = WorkerCommitJob::enroll(
            &setup.state_dir,
            workspace,
            &root,
            &branch,
            Host::Codex,
            format!("codex.{id}"),
            job_id,
            worker_commit_channel::DEFAULT_JOB_TTL_MS,
        )?;
        let evidence = Arc::new(Mutex::new(NativeEvidence::new(
            root,
            id.clone(),
            String::new(),
        )));
        let channel =
            WorkerCommitChannel::start(&setup.state_dir, job, &endpoint, Arc::clone(&evidence))?;
        let active = conn.request(
            3,
            "turn/start",
            json!({"threadId":id,"effort":pick.effort,"input":[{"type":"text","text":prompt}]}),
        )?;
        let turn = native_id(required(required(&active, "turn")?, "id")?)?;
        evidence
            .lock()
            .map_err(|_| "native evidence unavailable")?
            .bind_turn(turn.clone())?;
        let ended = channel.ended_flag();
        let kill = group.clone();
        std::thread::Builder::new()
            .name("codex-native-turn".into())
            .spawn(move || {
                let mut log = log;
                let deadline = Instant::now()
                    + Duration::from_millis(worker_commit_channel::DEFAULT_JOB_TTL_MS);
                let result = conn.monitor(&evidence, &id, &turn, &mut log, deadline);
                ended.store(true, Ordering::Release);
                match result {
                    Ok(()) => {
                        let _ = writeln!(log, "Native Codex turn completed.");
                    }
                    Err(err) => {
                        let _ = writeln!(log, "Native Codex turn ended: {err}");
                        let _ = kill.kill();
                    }
                }
                // Closing stdin lets the native server exit normally after the turn.
            })?;
        Ok(channel)
    })();
    match started {
        Ok(channel) => Ok((child, channel)),
        Err(err) => {
            let _ = group.kill();
            let _ = child.wait();
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runner creates a new synthetic repository, profile, coordinator and
    /// localhost model endpoint. The grant is confined to that fixture.
    #[test]
    #[ignore = "requires the native Codex fixture"]
    fn enrolled_native_codex_returns_verified_worker_sha() {
        let path = |key| std::path::PathBuf::from(std::env::var_os(key).unwrap());
        let root = path("LANGSPAN_981_NATIVE_ROOT").canonicalize().unwrap();
        let state_dir = path("LANGSPAN_981_NATIVE_STATE").canonicalize().unwrap();
        let setup = Setup {
            root: root.clone(),
            state_dir: state_dir.clone(),
            host: path("LANGSPAN_981_NATIVE_CODEX"),
            queue: state_dir.join("fixture-queue"),
            parked: None,
            prompts: Vec::new(),
            host_settings: None,
            models: Host::Codex
                .models(Some("gpt-5.4".into()), Some("gpt-5.4".into()))
                .unwrap(),
            max: 1,
            refill: 0,
        };
        let branch = host::current_local_branch(&root).unwrap().unwrap();
        super::super::worker_commit_policy::enable(&state_dir, &root, &branch).unwrap();
        let pick = Pick {
            host: Host::Codex,
            issue: 981,
            attempt: 1,
            model: "gpt-5.4".into(),
            effort: "medium",
        };
        let log = crate::fs::local::new_private_file(&state_dir.join("native-run.log")).unwrap();
        let (mut child, channel) = start(&setup, &pick, "Apply the requested fixture edit, then save it using the confined worker-commit command.", log, crate::time::clock::now_ms()).unwrap();
        assert!(child.wait().unwrap().success());
        let commits = channel.finish();
        assert_eq!(
            commits.len(),
            1,
            "expected a verified commit from the native worker"
        );
        let head = crate::git::output(
            &root,
            &["rev-parse", "HEAD"],
            Instant::now() + Duration::from_secs(5),
            256,
        )
        .unwrap();
        assert_eq!(head.trim_ascii(), commits[0].as_bytes());
    }
}
