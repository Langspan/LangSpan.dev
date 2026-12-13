//! Confined per-job Unix domain socket channel for unattended Codex worker
//! commits (ADR 0062, issue #981).
//!
//! Each enrolled Codex worker gets its own owner-only (`0600`) Unix domain
//! socket under `STATE_DIR/wc/` (`0700`, verified outside the checkout and Git
//! directories), a 256-bit OS-random bearer token verified in constant time,
//! kernel peer-UID checking (`SO_PEERCRED` / `getpeereid`), and a single typed
//! `commit` request/response protocol (`#[serde(deny_unknown_fields)]`).

use super::{
    host,
    worker_commit_publisher::{self, PublishInput, PublishResponse, WorkerCommitJob},
};
use crate::time::clock::BootMs;
use crate::{Error, fs::local, ids::sha256};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read as _},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) const SOCKET_ENV: &str = "LANGSPAN_WORKER_COMMIT_SOCKET";
pub(super) const TOKEN_ENV: &str = "LANGSPAN_WORKER_COMMIT_TOKEN";
pub(super) const DEFAULT_JOB_TTL_MS: u64 = 4 * 60 * 60 * 1000;

const SOCKETS_DIR: &str = "wc";
const JOBS_DIR: &str = "dispatch/worker-commit-jobs";
const MAX_FRAME_BYTES: usize = 64 * 1024;
const JOB_FILE_LIMIT: u64 = 64 << 10;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Environment variables passed exclusively to an enrolled Codex worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EnrolledChannelEnv {
    pub(super) socket_path: PathBuf,
    pub(super) token: String,
    pub(super) job_id: String,
    pub(super) session_id: String,
}

/// Single typed request accepted on the per-job worker-commit channel.
/// Caller-supplied session IDs, branch names, parent SHAs, adoption flags, or
/// any unknown field are rejected at deserialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCommitRequest {
    pub(crate) op: String,
    pub(crate) request_id: String,
    pub(crate) token: String,
    pub(crate) message: String,
    #[serde(default)]
    pub(crate) paths: Vec<String>,
}

/// Durable job metadata and recovered commit SHAs stored under
/// `STATE_DIR/dispatch/worker-commit-jobs/<job_id>.json` (`0600`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct JobRecord {
    pub(crate) job: WorkerCommitJob,
    #[serde(default)]
    pub(crate) commits: Vec<String>,
    #[serde(default)]
    pub(crate) ended: bool,
}

/// Generates 256 bits of OS randomness encoded as 64 lowercase hex characters.
pub(crate) fn random_token() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    #[cfg(unix)]
    let read = fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes));
    #[cfg(windows)]
    let read = langspan_windows::fill_random(&mut bytes);
    read.map_err(|error| format!("cannot read OS randomness for worker-commit token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Constant-time comparison of two secret tokens via SHA-256 digest XOR.
pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    let da = sha256::digest(a.as_bytes());
    let db = sha256::digest(b.as_bytes());
    let mut diff = u8::from(a.len() != b.len());
    for (&x, &y) in da.iter().zip(db.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn save_job_record(state_dir: &Path, record: &JobRecord) -> Result<(), Error> {
    let dir = state_dir.join(JOBS_DIR);
    local::private_directory(&dir)?;
    let mut bytes = serde_json::to_vec_pretty(record)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > JOB_FILE_LIMIT {
        return Err("worker-commit job record exceeded size limit".into());
    }
    let name = format!("{}.json", record.job.job_id);
    local::replace_private(&dir, &name, &bytes)
}

/// Loads recorded commit SHAs for `job_id` from `state_dir`, if present.
pub(super) fn load_job_commits(state_dir: &Path, job_id: &str) -> Result<Vec<String>, Error> {
    let path = state_dir.join(JOBS_DIR).join(format!("{job_id}.json"));
    let Some(bytes) = local::read_private(&path, JOB_FILE_LIMIT)? else {
        return Ok(Vec::new());
    };
    let mut record: JobRecord = serde_json::from_slice(&bytes).map_err(|error| {
        crate::text::newer_record(&path, &error).map_or_else(|| Error::from(error), Error::from)
    })?;
    if record.job.job_id != job_id {
        return Err(format!("worker-commit record has a different job ID than {job_id}").into());
    }
    worker_commit_publisher::recover_job_commits(state_dir, &record.job, &mut record.commits)?;
    Ok(record.commits)
}

/// Live confined per-job request channel server bound to one enrolled worker.
pub(crate) struct WorkerCommitChannel {
    state_dir: PathBuf,
    job: WorkerCommitJob,
    socket_path: PathBuf,
    token: String,
    ended: Arc<AtomicBool>,
    commits: Arc<Mutex<Vec<String>>>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Source {
    native: Option<Arc<Mutex<super::worker_commit_evidence::NativeEvidence>>>,
    live_sessions: Option<std::collections::BTreeSet<String>>,
}

pub(super) fn endpoint(state_dir: &Path, job_id: String) -> Result<EnrolledChannelEnv, Error> {
    let state = fs::canonicalize(state_dir)?;
    Ok(EnrolledChannelEnv {
        socket_path: state
            .join(SOCKETS_DIR)
            .join(format!("{}.s", short_socket_id(&job_id))),
        token: random_token()?,
        job_id,
        session_id: String::new(),
    })
}

impl WorkerCommitChannel {
    /// Verifies confinement, binds an owner-only (`0600`) per-job Unix socket
    /// under `STATE_DIR/wc/` (`0700`), and starts serving typed commit requests
    /// exclusively for `job`. Fails closed if confinement or binding fails.
    #[cfg(unix)]
    pub(super) fn start(
        state_dir: &Path,
        job: WorkerCommitJob,
        endpoint: &EnrolledChannelEnv,
        native: Arc<Mutex<super::worker_commit_evidence::NativeEvidence>>,
    ) -> Result<Self, Error> {
        Self::start_inner(
            state_dir,
            job,
            endpoint,
            Source {
                native: Some(native),
                live_sessions: None,
            },
        )
    }

    #[cfg(all(unix, test))]
    fn start_with_live(
        state_dir: &Path,
        job: WorkerCommitJob,
        live_sessions: std::collections::BTreeSet<String>,
    ) -> Result<Self, Error> {
        let endpoint = endpoint(state_dir, job.job_id.clone())?;
        Self::start_inner(
            state_dir,
            job,
            &endpoint,
            Source {
                native: None,
                live_sessions: Some(live_sessions),
            },
        )
    }

    #[cfg(unix)]
    fn start_inner(
        state_dir: &Path,
        job: WorkerCommitJob,
        endpoint: &EnrolledChannelEnv,
        source: Source,
    ) -> Result<Self, Error> {
        use std::sync::mpsc;

        host::verify_codex_policy_boundary(state_dir, &job.canonical_worktree_root, &[])?;
        let canon_state = fs::canonicalize(state_dir).map_err(|e| {
            format!(
                "cannot resolve state directory {}: {e}",
                state_dir.display()
            )
        })?;
        let wc_dir = canon_state.join(SOCKETS_DIR);
        local::private_directory(&wc_dir)?;
        local::check_private_directory(&wc_dir).map_err(|e| {
            format!(
                "worker-commit socket directory {} must be owner-only (0700): {e}",
                wc_dir.display()
            )
        })?;
        host::verify_codex_policy_boundary(&wc_dir, &job.canonical_worktree_root, &[])?;

        let short_id = short_socket_id(&job.job_id);
        let socket_path = wc_dir.join(format!("{short_id}.s"));
        let bind_path = wc_dir.join(format!("{short_id}.b"));
        if socket_path.as_os_str().as_encoded_bytes().len() > 100
            || bind_path.as_os_str().as_encoded_bytes().len() > 100
        {
            return Err(format!(
                "worker-commit socket path {} exceeds the Unix socket length limit; choose a shorter --state-dir",
                socket_path.display()
            )
            .into());
        }

        if socket_path != endpoint.socket_path || job.job_id != endpoint.job_id {
            return Err("worker endpoint differs from its bound job".into());
        }
        let token = endpoint.token.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let commits = Arc::new(Mutex::new(Vec::new()));
        save_job_record(
            &canon_state,
            &JobRecord {
                job: job.clone(),
                commits: Vec::new(),
                ended: false,
            },
        )?;

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let srv_state = canon_state.clone();
        let srv_job = job.clone();
        let srv_socket = socket_path.clone();
        let srv_bind = bind_path;
        let srv_token = token.clone();
        let srv_ended = Arc::clone(&ended);
        let srv_commits = Arc::clone(&commits);

        let thread = std::thread::Builder::new()
            .name(format!("langspan-wc-{short_id}"))
            .spawn(move || {
                run_server_thread(
                    srv_state,
                    srv_job,
                    srv_socket,
                    srv_bind,
                    srv_token,
                    srv_ended,
                    srv_commits,
                    source,
                    shutdown_rx,
                    ready_tx,
                );
            })
            .map_err(|e| format!("cannot start worker-commit channel thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                state_dir: canon_state,
                job,
                socket_path,
                token,
                ended,
                commits,
                shutdown: Some(shutdown_tx),
                thread: Some(thread),
            }),
            Ok(Err(detail)) => {
                let _ = thread.join();
                Err(detail.into())
            }
            Err(_) => {
                let _ = thread.join();
                Err("worker-commit channel exited before binding its socket".into())
            }
        }
    }

    #[cfg(not(unix))]
    pub(super) fn start(
        _state_dir: &Path,
        _job: WorkerCommitJob,
        _endpoint: &EnrolledChannelEnv,
        _native: Arc<Mutex<super::worker_commit_evidence::NativeEvidence>>,
    ) -> Result<Self, Error> {
        Err("confined per-job worker-commit Unix socket channel is only supported on Unix".into())
    }

    pub(super) fn ended_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.ended)
    }

    pub(super) fn env(&self) -> EnrolledChannelEnv {
        EnrolledChannelEnv {
            socket_path: self.socket_path.clone(),
            token: self.token.clone(),
            job_id: self.job.job_id.clone(),
            session_id: self.job.session_id.clone(),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// Marks the job ended immediately so any further request on this channel
    /// is refused even before the socket closes.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn mark_ended(&self) {
        self.ended.store(true, Ordering::Release);
        let list = self.recorded_commits();
        let _ = save_job_record(
            &self.state_dir,
            &JobRecord {
                job: self.job.clone(),
                commits: list,
                ended: true,
            },
        );
    }

    pub(crate) fn recorded_commits(&self) -> Vec<String> {
        self.commits
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    /// Marks the job ended, shuts down the per-job socket cleanly, removes the
    /// socket file, persists the final job record, and returns committed SHAs.
    pub(crate) fn finish(mut self) -> Vec<String> {
        self.shutdown_inner();
        self.recorded_commits()
    }

    fn shutdown_inner(&mut self) {
        self.ended.store(true, Ordering::Release);
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        #[cfg(unix)]
        let _ = remove_own_socket(&self.socket_path);
        let list = self.recorded_commits();
        let _ = save_job_record(
            &self.state_dir,
            &JobRecord {
                job: self.job.clone(),
                commits: list,
                ended: true,
            },
        );
    }
}

impl Drop for WorkerCommitChannel {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

fn short_socket_id(job_id: &str) -> String {
    let hex = sha256::hex(&sha256::digest(job_id.as_bytes()));
    hex.get(..8).unwrap_or("00000000").to_owned()
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
fn run_server_thread(
    state_dir: PathBuf,
    job: WorkerCommitJob,
    socket_path: PathBuf,
    bind_path: PathBuf,
    token: String,
    ended: Arc<AtomicBool>,
    commits: Arc<Mutex<Vec<String>>>,
    source: Source,
    mut shutdown_rx: tokio::sync::oneshot::Receiver<()>,
    ready_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    {
        Ok(rt) => rt,
        Err(error) => {
            let _ = ready_tx.send(Err(format!(
                "cannot create worker-commit channel runtime: {error}"
            )));
            return;
        }
    };

    rt.block_on(async move {
        let listener = match bind_private_socket(&bind_path, &socket_path) {
            Ok(listener) => {
                let _ = ready_tx.send(Ok(()));
                listener
            }
            Err(error) => {
                let _ = ready_tx.send(Err(error.to_string()));
                return;
            }
        };

        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        continue;
                    };
                    if !local::peer_is_owner(&stream) {
                        continue;
                    }
                    handle_connection(
                        stream,
                        &state_dir,
                        &job,
                        &token,
                        &ended,
                        &commits,
                        &source,
                    ).await;
                }
            }
        }
        drop(listener);
        let _ = remove_own_socket(&socket_path);
    });
}

#[cfg(unix)]
fn bind_private_socket(
    bind_path: &Path,
    socket_path: &Path,
) -> Result<tokio::net::UnixListener, Error> {
    use std::os::unix::fs::PermissionsExt as _;
    remove_own_socket(bind_path)?;
    remove_own_socket(socket_path)?;
    let listener = tokio::net::UnixListener::bind(bind_path)
        .map_err(|e| format!("bind per-job worker-commit socket: {e}"))?;
    if let Err(error) = fs::set_permissions(bind_path, fs::Permissions::from_mode(0o600)) {
        let _ = fs::remove_file(bind_path);
        return Err(format!("set 0600 on worker-commit socket: {error}").into());
    }
    if let Err(error) = fs::rename(bind_path, socket_path) {
        let _ = fs::remove_file(bind_path);
        return Err(format!("move worker-commit socket into place: {error}").into());
    }
    Ok(listener)
}

#[cfg(unix)]
fn remove_own_socket(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    match fs::symlink_metadata(path) {
        Ok(meta)
            if meta.file_type().is_socket()
                && meta.uid() == rustix::process::geteuid().as_raw() =>
        {
            Ok(fs::remove_file(path)?)
        }
        Ok(_) => Err(format!(
            "refusing to remove non-socket or foreign path {}",
            path.display()
        )
        .into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
async fn handle_connection(
    stream: tokio::net::UnixStream,
    state_dir: &Path,
    job: &WorkerCommitJob,
    expected_token: &str,
    ended: &Arc<AtomicBool>,
    commits: &Arc<Mutex<Vec<String>>>,
    source: &Source,
) {
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

    let (reader, mut writer) = stream.into_split();
    let mut limited = BufReader::new(reader.take((MAX_FRAME_BYTES + 1) as u64));
    let mut line = Vec::new();
    let read_res = tokio::time::timeout(IO_TIMEOUT, limited.read_until(b'\n', &mut line)).await;
    let response = match read_res {
        Ok(Ok(0)) => return,
        Ok(Ok(n)) if n > MAX_FRAME_BYTES => {
            PublishResponse::refused(format!("request exceeded {MAX_FRAME_BYTES} bytes"))
        }
        Ok(Ok(_)) => process_wire_frame(
            &line,
            state_dir,
            job,
            expected_token,
            ended,
            commits,
            source,
        ),
        Ok(Err(_)) | Err(_) => return,
    };

    if let Ok(mut encoded) = serde_json::to_vec(&response) {
        encoded.push(b'\n');
        let _ = tokio::time::timeout(IO_TIMEOUT, writer.write_all(&encoded)).await;
        let _ = tokio::time::timeout(IO_TIMEOUT, writer.flush()).await;
    }
}

fn process_wire_frame(
    frame: &[u8],
    state_dir: &Path,
    job: &WorkerCommitJob,
    expected_token: &str,
    ended: &Arc<AtomicBool>,
    commits: &Arc<Mutex<Vec<String>>>,
    source: &Source,
) -> PublishResponse {
    let request: WireCommitRequest = match serde_json::from_slice(frame) {
        Ok(req) => req,
        Err(error) => {
            return PublishResponse::refused(format!("invalid worker-commit request: {error}"));
        }
    };
    if request.op != "commit" {
        return PublishResponse::refused(format!(
            "unsupported worker-commit operation {:?}; only \"commit\" is allowed",
            request.op
        ));
    }
    if !constant_time_eq(&request.token, expected_token) {
        return PublishResponse::refused("invalid worker-commit bearer token");
    }
    if ended.load(Ordering::Acquire) {
        return PublishResponse::refused("worker-commit job has ended");
    }
    if BootMs::now() >= BootMs::from_millis(job.expires_at_ms) {
        return PublishResponse::refused("worker-commit job has expired");
    }

    let ended_flag = Arc::clone(ended);
    let expires_at = BootMs::from_millis(job.expires_at_ms);
    let live_check = move || -> Result<(), Error> {
        if ended_flag.load(Ordering::Acquire) {
            return Err("worker-commit job has ended".into());
        }
        if BootMs::now() >= expires_at {
            return Err("worker-commit job has expired".into());
        }
        Ok(())
    };

    let input = PublishInput {
        request_id: request.request_id,
        message: request.message,
        paths: request.paths,
    };
    let mut native = match source.native.as_ref().map(|n| n.lock()).transpose() {
        Ok(guard) => guard,
        Err(_) => return PublishResponse::refused("native evidence lock unavailable"),
    };
    if native.is_none() && !(cfg!(test) && source.live_sessions.is_some()) {
        return PublishResponse::refused("missing trusted native worker evidence");
    }
    let hooks = worker_commit_publisher::PublishHooks {
        evidence: native.as_deref(),
        #[cfg(test)]
        live_sessions: source.live_sessions.as_ref(),
        ..worker_commit_publisher::PublishHooks::default()
    };
    let response =
        worker_commit_publisher::publish_with_hooks(state_dir, job, &input, &live_check, &hooks);
    if !response.replayed
        && response.commit.is_some()
        && let Some(evidence) = native.as_mut()
    {
        evidence.committed(&response.paths);
    }
    if let Some(sha) = &response.commit
        && let Ok(mut guard) = commits.lock()
    {
        if !guard.iter().any(|existing| existing == sha) {
            guard.push(sha.clone());
        }
        let _ = save_job_record(
            state_dir,
            &JobRecord {
                job: job.clone(),
                commits: guard.clone(),
                ended: ended.load(Ordering::Acquire),
            },
        );
    }
    response
}

/// Client helper for `langspan dispatch worker-commit request`: reads
/// `LANGSPAN_WORKER_COMMIT_SOCKET` and `LANGSPAN_WORKER_COMMIT_TOKEN` from the
/// process environment and sends a single typed `commit` request.
pub(super) fn request_from_env(
    request_id: &str,
    message: &str,
    paths: &[String],
) -> Result<PublishResponse, Error> {
    let socket = std::env::var_os(SOCKET_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            Error::from(format!(
                "{SOCKET_ENV} is not set; this command runs only inside an enrolled worker job"
            ))
        })?;
    let token = std::env::var(TOKEN_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            Error::from(format!(
                "{TOKEN_ENV} is not set; this command runs only inside an enrolled worker job"
            ))
        })?;
    send_request(&socket, &token, request_id, message, paths)
}

/// Sends a typed `commit` request to a confined per-job Unix socket after
/// verifying the socket and its parent directory are owner-only.
#[cfg(unix)]
pub(crate) fn send_request(
    socket_path: &Path,
    token: &str,
    request_id: &str,
    message: &str,
    paths: &[String],
) -> Result<PublishResponse, Error> {
    use std::{
        io::{BufRead as _, BufReader, Write as _},
        os::unix::{
            fs::{FileTypeExt as _, MetadataExt as _, PermissionsExt as _},
            net::UnixStream,
        },
    };

    if !socket_path.is_absolute() {
        return Err(format!(
            "worker-commit socket {} must be an absolute path",
            socket_path.display()
        )
        .into());
    }
    let parent = socket_path
        .parent()
        .ok_or("worker-commit socket path has no parent directory")?;
    local::check_private_directory(parent).map_err(|e| {
        format!(
            "worker-commit socket directory {} must be owner-only (0700): {e}",
            parent.display()
        )
    })?;
    let meta = fs::symlink_metadata(socket_path).map_err(|e| {
        format!(
            "cannot inspect worker-commit socket {}: {e}",
            socket_path.display()
        )
    })?;
    let owner = rustix::process::geteuid().as_raw();
    if !meta.file_type().is_socket()
        || meta.uid() != owner
        || (meta.permissions().mode() & 0o077) != 0
    {
        return Err(format!(
            "refusing worker-commit socket {}: must be an owner-only (0600) socket owned by current user",
            socket_path.display()
        )
        .into());
    }

    let request = WireCommitRequest {
        op: "commit".into(),
        request_id: request_id.to_owned(),
        token: token.to_owned(),
        message: message.to_owned(),
        paths: paths.to_vec(),
    };
    let mut encoded = serde_json::to_vec(&request)?;
    encoded.push(b'\n');
    if encoded.len() > MAX_FRAME_BYTES {
        return Err(format!("worker-commit request exceeds {MAX_FRAME_BYTES} bytes").into());
    }

    let mut stream = UnixStream::connect(socket_path).map_err(|e| {
        format!(
            "cannot connect to worker-commit socket {}: {e}",
            socket_path.display()
        )
    })?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    stream.set_read_timeout(Some(CLIENT_READ_TIMEOUT))?;
    stream.write_all(&encoded)?;
    stream.flush()?;

    let mut reader = BufReader::new(stream.take((MAX_FRAME_BYTES + 1) as u64));
    let mut line = Vec::new();
    let n = reader.read_until(b'\n', &mut line)?;
    if n == 0 {
        return Err("worker-commit channel closed without a response".into());
    }
    if n > MAX_FRAME_BYTES {
        return Err(format!("worker-commit response exceeded {MAX_FRAME_BYTES} bytes").into());
    }
    let response: PublishResponse = serde_json::from_slice(&line)
        .map_err(|e| format!("invalid response from worker-commit channel: {e}"))?;
    Ok(response)
}

#[cfg(not(unix))]
pub(crate) fn send_request(
    _socket_path: &Path,
    _token: &str,
    _request_id: &str,
    _message: &str,
    _paths: &[String],
) -> Result<PublishResponse, Error> {
    Err("worker-commit Unix socket client is only supported on Unix".into())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::dispatch::{Host, worker_commit_policy};
    use crate::ownership::journal;
    use std::{
        collections::BTreeSet,
        io::{BufRead as _, BufReader, Write as _},
        os::unix::{fs::PermissionsExt as _, net::UnixStream},
        process::Command,
        sync::atomic::AtomicU64,
    };

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn run_git(dir: &Path, args: &[&str]) -> Vec<u8> {
        let out = Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=Owner",
                "-c",
                "user.email=owner@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        out.stdout
    }

    fn raw_send(socket: &Path, json_line: &str) -> PublishResponse {
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.write_all(json_line.as_bytes()).unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    struct ChannelFixture {
        base: PathBuf,
        linked: PathBuf,
        state: PathBuf,
    }

    impl ChannelFixture {
        fn new(name: &str) -> Self {
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let raw = PathBuf::from(format!("/tmp/lswcc-{name}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&raw);
            fs::create_dir_all(&raw).unwrap();
            let base = fs::canonicalize(&raw).unwrap();
            let primary = base.join("primary");
            let linked = base.join("linked");
            let state = base.join("state");
            fs::create_dir_all(&primary).unwrap();
            local::private_directory(&state).unwrap();
            run_git(&primary, &["init", "-q", "-b", "main"]);
            run_git(&primary, &["config", "--local", "user.name", "Fixture"]);
            run_git(
                &primary,
                &["config", "--local", "user.email", "fixture@example.invalid"],
            );
            fs::write(primary.join("f.txt"), "one\ntwo\nthree\n").unwrap();
            run_git(&primary, &["add", "."]);
            run_git(&primary, &["commit", "-qm", "init"]);
            run_git(
                &primary,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "work/ch",
                    linked.to_str().unwrap(),
                    "main",
                ],
            );
            let linked = fs::canonicalize(&linked).unwrap();
            worker_commit_policy::enable(&state, &linked, "work/ch").unwrap();
            Self {
                base,
                linked,
                state,
            }
        }

        fn journal_worker_edit(&self, session: &str, op: &str, before: &[u8], after: &[u8]) {
            fs::write(self.linked.join("f.txt"), before).unwrap();
            journal::before_edit(&self.state, op, &self.linked, &["f.txt".into()]);
            fs::write(self.linked.join("f.txt"), after).unwrap();
            journal::record(
                &self.state,
                &self.linked,
                session,
                &["f.txt".into()],
                journal::Origin::Edit { operation_id: op },
            )
            .unwrap();
        }
    }

    impl Drop for ChannelFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn channel_enforces_token_unknown_fields_restart_replay_ended_expired_and_live_revocation() {
        let fx = ChannelFixture::new("all");
        let job = WorkerCommitJob::enroll(
            &fx.state,
            "ws-ch".into(),
            &fx.linked,
            "work/ch",
            Host::Codex,
            "codex.dispatch-ch1".into(),
            "wcj-ch-1".into(),
            60_000,
        )
        .unwrap();
        let live = BTreeSet::from(["codex.dispatch-ch1".to_owned()]);
        let channel =
            WorkerCommitChannel::start_with_live(&fx.state, job.clone(), live.clone()).unwrap();
        let sock = channel.socket_path().to_path_buf();
        let token = channel.token().to_owned();

        let dir_mode = fs::symlink_metadata(sock.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let sock_mode = fs::symlink_metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(sock_mode, 0o600);

        let unknown = raw_send(
            &sock,
            &serde_json::json!({
                "op": "commit",
                "request_id": "r-unk",
                "token": token,
                "message": "m",
                "session_id": "codex.other"
            })
            .to_string(),
        );
        assert_eq!(unknown.status, "refused", "{unknown:?}");

        let wrong_op = raw_send(
            &sock,
            &serde_json::json!({
                "op": "push",
                "request_id": "r-op",
                "token": token,
                "message": "m"
            })
            .to_string(),
        );
        assert_eq!(wrong_op.status, "refused", "{wrong_op:?}");

        let wrong_token = send_request(&sock, &"0".repeat(64), "r-tok", "m", &[]).unwrap();
        assert_eq!(wrong_token.status, "refused", "{wrong_token:?}");

        fx.journal_worker_edit(
            "codex.dispatch-ch1",
            "op1",
            b"one\ntwo\nthree\n",
            b"one\ntwo worker\nthree\n",
        );
        let ok = send_request(
            &sock,
            &token,
            "req-idem-1",
            "worker commit 1",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(ok.status, "committed", "{ok:?}");
        assert!(!ok.replayed);
        let sha = ok.commit.clone().expect("commit sha");

        let replay1 = send_request(
            &sock,
            &token,
            "req-idem-1",
            "worker commit 1",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(replay1.status, "committed");
        assert!(replay1.replayed);
        assert_eq!(replay1.commit.as_deref(), Some(sha.as_str()));

        let mismatch = send_request(
            &sock,
            &token,
            "req-idem-1",
            "different commit message",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(mismatch.status, "conflict", "{mismatch:?}");
        assert!(mismatch.commit.is_none());

        let recorded = channel.finish();
        assert_eq!(recorded, vec![sha.clone()]);
        assert!(!sock.exists(), "socket must be removed on finish");
        assert_eq!(
            load_job_commits(&fx.state, &job.job_id).unwrap(),
            vec![sha.clone()]
        );

        let restarted =
            WorkerCommitChannel::start_with_live(&fx.state, job.clone(), live.clone()).unwrap();
        let replay2 = send_request(
            restarted.socket_path(),
            restarted.token(),
            "req-idem-1",
            "worker commit 1",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(replay2.status, "committed", "{replay2:?}");
        assert!(replay2.replayed);
        assert_eq!(replay2.commit.as_deref(), Some(sha.as_str()));

        fx.journal_worker_edit(
            "codex.dispatch-ch1",
            "op2",
            b"one\ntwo worker\nthree\n",
            b"one\ntwo worker\nthree worker\n",
        );
        worker_commit_policy::disable(&fx.state, &fx.linked, "work/ch").unwrap();
        let revoked = send_request(
            restarted.socket_path(),
            restarted.token(),
            "req-after-revoke",
            "after revoke",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(revoked.status, "refused", "{revoked:?}");
        assert!(revoked.commit.is_none());

        worker_commit_policy::enable(&fx.state, &fx.linked, "work/ch").unwrap();
        restarted.mark_ended();
        let ended_resp = send_request(
            restarted.socket_path(),
            restarted.token(),
            "req-after-end",
            "after end",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(ended_resp.status, "refused", "{ended_resp:?}");
        assert!(ended_resp.error.as_deref().unwrap_or("").contains("ended"));
        restarted.finish();

        let mut expired_job = job;
        expired_job.job_id = "wcj-ch-expired".into();
        expired_job.expires_at_ms = 1;
        let exp_ch = WorkerCommitChannel::start_with_live(&fx.state, expired_job, live).unwrap();
        let exp_resp = send_request(
            exp_ch.socket_path(),
            exp_ch.token(),
            "req-exp",
            "expired",
            &["f.txt".into()],
        )
        .unwrap();
        assert_eq!(exp_resp.status, "refused", "{exp_resp:?}");
        assert!(exp_resp.error.as_deref().unwrap_or("").contains("expired"));
        exp_ch.finish();
    }

    #[test]
    fn a_job_record_from_a_newer_build_is_refused_naming_the_file() {
        let state = std::env::temp_dir().join(format!("ls-wcc-newer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        let dir = state.join(JOBS_DIR);
        local::replace_private(&dir, "j.json", br#"{"from_the_future":1,"job":{}}"#).unwrap();
        let path = dir.join("j.json").display().to_string();
        assert_eq!(
            load_job_commits(&state, "j").unwrap_err().to_string(),
            format!(
                "{path} was written by a newer LangSpan (`from_the_future` is unknown to this build); upgrade, or move {path} aside"
            )
        );
        fs::remove_dir_all(state).unwrap();
    }
}
