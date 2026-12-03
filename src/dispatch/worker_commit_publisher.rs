//! Trusted unattended commit publisher for enrolled Codex workers (ADR 0062,
//! issue #981).
//!
//! Enforces strict ADR 0026 positive attribution (no path-based claiming of
//! unobserved lines, no session adoption, no hold overrides, no shared-index
//! takeover), refuses repository-controlled hooks/filters/diff drivers/signing
//! programs from running with the trusted writer's privileges, serializes
//! publishes per `(git_common_dir, branch)`, rechecks revocation immediately
//! before `git update-ref` CAS, retries boundedly on concurrent `HEAD` moves,
//! durably records request-ID-to-SHA receipts, and reports post-commit
//! shared-index reconciliation failures together with the committed SHA.

use super::{
    Host, host, worker_commit_policy,
    worker_commit_safety::{
        build_safe_prefix, check_active_path_filters, check_mandatory_hooks,
        check_repo_controlled_config,
    },
};
use crate::{
    Error, journal, local,
    ownership::{
        commit::{diff_safe, untracked_safe},
        commit_mine::{
            Choice, Committed, clean_message, git_safe, mine_reflog, no_operation_under_way,
            plan_strict, stage_safe, taken_lines, update_shared_index_strict,
        },
        reverts,
        status_mine::private_name,
    },
    sha256,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

mod receipts;
use receipts::{discard_unpublished, read_receipts, save_receipt};

const RECEIPTS_DIR: &str = "dispatch/worker-commit-receipts";
const LOCKS_DIR: &str = "dispatch/publish-locks";
const RECEIPT_VERSION: u32 = 1;
const MAX_RECEIPTS_PER_JOB: usize = 512;
const RECEIPT_FILE_LIMIT: u64 = 256 << 10;
const MAX_REQUEST_ID_BYTES: usize = 128;
const MAX_MESSAGE_BYTES: usize = 64 << 10;
const MAX_REQUEST_PATHS: usize = 256;
const MAX_PATH_BYTES: usize = 1024;
const MAX_CAS_ATTEMPTS: usize = 3;
const GIT_LIMIT: usize = 64 * 1024;
const PUBLISH_TIMEOUT: Duration = Duration::from_secs(90);

/// Immutable job enrollment record bound at launch to all five ADR 0062 values
/// plus unique job ID and expiry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkerCommitJob {
    pub(crate) job_id: String,
    pub(crate) workspace_id: String,
    pub(crate) canonical_worktree_root: PathBuf,
    pub(crate) canonical_git_dir: PathBuf,
    pub(crate) canonical_git_common_dir: PathBuf,
    /// Exact local branch ref (`refs/heads/<branch>`).
    pub(crate) branch: String,
    pub(crate) host: Host,
    pub(crate) session_id: String,
    pub(crate) created_at_ms: u64,
    pub(crate) expires_at_ms: u64,
}

impl WorkerCommitJob {
    /// Builds and verifies an immutable launch-time enrollment record. Fails
    /// closed unless host is Codex, policy is active on disk, worktree/Git
    /// identities are canonical, `HEAD` points at `branch`, and the policy
    /// boundary holds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn enroll(
        state_dir: &Path,
        workspace_id: String,
        worktree_root: &Path,
        branch: &str,
        host_kind: Host,
        session_id: String,
        job_id: String,
        ttl_ms: u64,
    ) -> Result<Self, Error> {
        if host_kind != Host::Codex {
            return Err(
                "unattended worker-commit enrollment is restricted to Codex workers".into(),
            );
        }
        validate_identifier("job_id", &job_id)?;
        validate_identifier("workspace_id", &workspace_id)?;
        validate_identifier("session_id", &session_id)?;
        if ttl_ms == 0 {
            return Err("worker-commit job TTL must be greater than zero".into());
        }
        let canonical_root_str = worker_commit_policy::validate_worktree_root(worktree_root, true)?;
        let canonical_worktree_root = PathBuf::from(canonical_root_str);
        let branch = worker_commit_policy::normalize_local_branch(branch)?;
        let allowed = worker_commit_policy::is_worker_commit_allowed(
            state_dir,
            &canonical_worktree_root,
            &branch,
        )?;
        if !allowed {
            return Err(format!(
                "worker-commit policy is off for {} ({branch})",
                canonical_worktree_root.display()
            )
            .into());
        }
        host::verify_codex_policy_boundary(state_dir, &canonical_worktree_root, &[])?;
        let deadline = Instant::now() + Duration::from_secs(15);
        let (canonical_git_dir, canonical_git_common_dir) =
            resolve_git_dirs(&canonical_worktree_root, deadline)?;
        verify_head_branch(&canonical_worktree_root, &branch, &[], deadline)?;
        let created_at_ms = crate::clock::now_ms();
        let expires_at_ms = created_at_ms.saturating_add(ttl_ms);
        Ok(Self {
            job_id,
            workspace_id,
            canonical_worktree_root,
            canonical_git_dir,
            canonical_git_common_dir,
            branch,
            host: host_kind,
            session_id,
            created_at_ms,
            expires_at_ms,
        })
    }
}

/// Caller-supplied fields for the single typed commit operation. Authority,
/// session, parent commit, and target branch come exclusively from the bound
/// [`WorkerCommitJob`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublishInput {
    pub(crate) request_id: String,
    pub(crate) message: String,
    pub(crate) paths: Vec<String>,
}

/// Recoverable conflict item naming only paths, line numbers, session IDs, and
/// reasons — never peer file content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublishConflict {
    pub(crate) path: String,
    pub(crate) lines: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sessions: Vec<String>,
    pub(crate) reason: String,
}

/// Typed wire response returned over the confined per-job request channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublishResponse {
    /// `"committed"`, `"nothing_to_commit"`, `"conflict"`,
    /// `"reconciliation_failed"`, `"refused"`, or `"error"`.
    pub(crate) status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tree: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) left: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) conflicts: Vec<PublishConflict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
    #[serde(default)]
    pub(crate) replayed: bool,
    #[serde(default)]
    pub(crate) moved: bool,
}

impl PublishResponse {
    pub(crate) fn refused(message: impl Into<String>) -> Self {
        Self {
            status: "refused".into(),
            commit: None,
            tree: None,
            paths: Vec::new(),
            left: Vec::new(),
            conflicts: Vec::new(),
            error: Some(message.into()),
            replayed: false,
            moved: false,
        }
    }

    pub(crate) fn conflict(
        conflicts: Vec<PublishConflict>,
        left: Vec<String>,
        error: Option<String>,
        moved: bool,
    ) -> Self {
        Self {
            status: "conflict".into(),
            commit: None,
            tree: None,
            paths: Vec::new(),
            left,
            conflicts,
            error,
            replayed: false,
            moved,
        }
    }

    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self {
            status: "error".into(),
            commit: None,
            tree: None,
            paths: Vec::new(),
            left: Vec::new(),
            conflicts: Vec::new(),
            error: Some(message.into()),
            replayed: false,
            moved: false,
        }
    }

    pub(crate) fn exit_code(&self) -> u8 {
        match self.status.as_str() {
            "committed" | "nothing_to_commit" => 0,
            _ => 1,
        }
    }
}

/// Optional deterministic hooks used by tests to exercise concurrent `HEAD`
/// races, publish-time revocation, and post-commit reconciliation failures.
#[derive(Default)]
pub(crate) struct PublishHooks<'a> {
    pub(super) evidence: Option<&'a super::worker_commit_evidence::NativeEvidence>,
    pub(crate) before_update_ref: Option<&'a (dyn Fn(usize) + Sync)>,
    #[cfg(test)]
    pub(crate) after_ref: Option<&'a (dyn Fn() + Sync)>,
    #[cfg(test)]
    pub(crate) interrupt_before_ref: bool,
    pub(crate) force_reconcile_error: Option<&'a str>,
    #[cfg(test)]
    pub(crate) live_sessions: Option<&'a BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptRecord {
    request_id: String,
    payload_digest: String,
    commit: String,
    tree: String,
    paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reconciliation_error: Option<String>,
    // Present between the durable intent and the final reconciliation receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_parent: Option<String>,
    recorded_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptFile {
    version: u32,
    job_id: String,
    receipts: BTreeMap<String, ReceiptRecord>,
}

impl ReceiptFile {
    fn empty(job_id: &str) -> Self {
        Self {
            version: RECEIPT_VERSION,
            job_id: job_id.to_owned(),
            receipts: BTreeMap::new(),
        }
    }
}

struct TempCleanup(Vec<PathBuf>);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn lock_registry() -> &'static Mutex<BTreeMap<String, Arc<Mutex<()>>>> {
    static REGISTRY: OnceLock<Mutex<BTreeMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Serializes publish attempts for `(canonical_git_common_dir, branch)` across
/// both threads and processes while running `body`.
fn with_publish_lock<T>(
    state_dir: &Path,
    common_dir: &Path,
    branch: &str,
    body: impl FnOnce() -> Result<T, Error>,
) -> Result<T, Error> {
    let mut material = common_dir.as_os_str().as_encoded_bytes().to_vec();
    material.push(0);
    material.extend_from_slice(branch.as_bytes());
    let key = sha256::hex(&sha256::digest(&material));

    let mem_lock = {
        let mut map = lock_registry()
            .lock()
            .map_err(|_| Error::from("worker-commit publish lock registry was poisoned"))?;
        Arc::clone(
            map.entry(key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    };
    let _mem_guard = mem_lock
        .lock()
        .map_err(|_| Error::from("worker-commit publish mutex was poisoned"))?;
    let dir = state_dir.join(LOCKS_DIR);
    local::private_directory(&dir)?;
    let lock_file = local::private_file(&dir.join(format!("{key}.lock")), true)?;
    lock_file
        .lock()
        .map_err(|e| format!("cannot acquire worker-commit publish lock: {e}"))?;
    body()
}

fn validate_identifier(label: &str, value: &str) -> Result<(), Error> {
    if value.is_empty() || value.len() > MAX_REQUEST_ID_BYTES {
        return Err(format!("{label} must be 1 to {MAX_REQUEST_ID_BYTES} bytes").into());
    }
    if value.bytes().any(|b| b <= 0x20 || b >= 0x7f)
        || value.contains('/')
        || value.contains('\\')
        || value == "."
        || value == ".."
    {
        return Err(format!("{label} contains invalid characters").into());
    }
    Ok(())
}

/// Resolves canonical `(git_dir, git_common_dir)` for `worktree_root`.
pub(crate) fn resolve_git_dirs(
    worktree_root: &Path,
    deadline: Instant,
) -> Result<(PathBuf, PathBuf), Error> {
    let out = crate::git::output(
        worktree_root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
        deadline,
        8192,
    )
    .map_err(|e| format!("cannot locate Git directories for worktree: {e}"))?;
    let text = String::from_utf8(out).map_err(|_| "Git returned a non-UTF-8 Git directory path")?;
    let mut lines = text.lines().filter(|line| !line.is_empty());
    let (Some(git_dir), Some(common_dir)) = (lines.next(), lines.next()) else {
        return Err("Git did not report both git-dir and git-common-dir".into());
    };
    let git_dir =
        fs::canonicalize(git_dir).map_err(|e| format!("cannot resolve git-dir {git_dir}: {e}"))?;
    let common_dir = fs::canonicalize(common_dir)
        .map_err(|e| format!("cannot resolve git-common-dir {common_dir}: {e}"))?;
    if !git_dir.is_dir() || !common_dir.is_dir() {
        return Err("resolved Git metadata paths must be directories".into());
    }
    Ok((git_dir, common_dir))
}

/// Validates and canonicalizes caller-supplied in-workspace path filters.
/// Rejects absolute paths, `..`, `.git` segments, NUL/control bytes, and any
/// symlink escaping `canonical_worktree_root`.
pub(crate) fn validate_request_paths(
    canonical_worktree_root: &Path,
    paths: &[String],
) -> Result<BTreeSet<String>, Error> {
    if paths.len() > MAX_REQUEST_PATHS {
        return Err(format!("at most {MAX_REQUEST_PATHS} paths may be specified").into());
    }
    let mut out = BTreeSet::new();
    for raw in paths {
        if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
            return Err(format!("path filter {raw:?} must be 1 to {MAX_PATH_BYTES} bytes").into());
        }
        if raw.bytes().any(|b| b < 0x20 || b == 0x7f) || raw.contains('\\') {
            return Err(format!("path filter {raw:?} contains disallowed characters").into());
        }
        let rel = Path::new(raw);
        if rel.is_absolute() {
            return Err(
                format!("path filter {raw:?} must be workspace-relative, not absolute").into(),
            );
        }
        let mut normalized = Vec::new();
        for component in rel.components() {
            match component {
                Component::Normal(part) => {
                    let text = part
                        .to_str()
                        .ok_or_else(|| Error::from("path filter must be valid UTF-8"))?;
                    if text.eq_ignore_ascii_case(".git") {
                        return Err(format!(
                            "path filter {raw:?} must not reference Git metadata (.git)"
                        )
                        .into());
                    }
                    normalized.push(text.to_owned());
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(format!(
                        "path filter {raw:?} must stay inside the workspace without '..'"
                    )
                    .into());
                }
            }
        }
        if normalized.is_empty() {
            return Err(
                format!("path filter {raw:?} must name a file inside the workspace").into(),
            );
        }
        let joined = normalized.join("/");
        let mut cursor = canonical_worktree_root.to_path_buf();
        for segment in &normalized {
            cursor.push(segment);
            match fs::symlink_metadata(&cursor) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        let resolved = fs::canonicalize(&cursor).map_err(|e| {
                            format!("path filter {raw:?} contains an unresolvable symlink: {e}")
                        })?;
                        if !resolved.starts_with(canonical_worktree_root) {
                            return Err(format!(
                                "path filter {raw:?} resolves outside the workspace"
                            )
                            .into());
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => {
                    return Err(format!("cannot inspect path filter {raw:?}: {error}").into());
                }
            }
        }
        out.insert(joined);
    }
    Ok(out)
}

fn validate_message(message: &str) -> Result<String, Error> {
    if message.len() > MAX_MESSAGE_BYTES {
        return Err(format!("commit message exceeds {MAX_MESSAGE_BYTES} bytes").into());
    }
    if message.bytes().any(|b| b == 0) {
        return Err("commit message must not contain NUL bytes".into());
    }
    let cleaned = clean_message(message);
    if cleaned.is_empty() {
        return Err("a non-empty commit message is required".into());
    }
    Ok(cleaned)
}

fn payload_digest(cleaned_message: &str, paths: &BTreeSet<String>) -> Result<String, Error> {
    let paths_vec: Vec<&str> = paths.iter().map(String::as_str).collect();
    let bytes = serde_json::to_vec(&serde_json::json!({
        "message": cleaned_message,
        "paths": paths_vec,
    }))?;
    Ok(sha256::hex(&sha256::digest(&bytes)))
}

fn request_reflog(job: &WorkerCommitJob, request_id: &str) -> String {
    let key = format!("{}\0{request_id}", job.job_id);
    let hash = sha256::hex(&sha256::digest(key.as_bytes()));
    format!(
        "langspan worker-request {hash} {}",
        mine_reflog(&job.session_id)
    )
}

/// A prepared receipt establishes intent. Only Git's matching branch update
/// establishes publication after the writer is interrupted. An existing commit
/// object alone is insufficient: commit-tree wrote it before the ref moved.
fn published_in_reflog(job: &WorkerCommitJob, record: &ReceiptRecord) -> Result<bool, Error> {
    let marker = request_reflog(job, &record.request_id);
    let grep = format!("--grep-reflog={marker}");
    let log = crate::git::output(
        &job.canonical_git_common_dir,
        &[
            "--no-replace-objects",
            "--git-dir",
            ".",
            "reflog",
            "show",
            "--no-patch",
            "--fixed-strings",
            &grep,
            "--format=%H%x00%gs",
            &job.branch,
            "--",
        ],
        Instant::now() + Duration::from_secs(5),
        GIT_LIMIT,
    )?;
    Ok(log.split(|b| *b == b'\n').any(|line| {
        let mut fields = line.splitn(2, |b| *b == 0);
        fields.next() == Some(record.commit.as_bytes()) && fields.next() == Some(marker.as_bytes())
    }))
}

pub(super) fn recover_job_commits(
    state_dir: &Path,
    job: &WorkerCommitJob,
    commits: &mut Vec<String>,
) -> Result<(), Error> {
    let store = read_receipts(state_dir, &job.job_id)?;
    for record in store.receipts.values() {
        if !commits.contains(&record.commit)
            && (record.expected_parent.is_none() || published_in_reflog(job, record)?)
        {
            commits.push(record.commit.clone());
        }
    }
    Ok(())
}

fn replay_response(job: &WorkerCommitJob, record: &ReceiptRecord) -> PublishResponse {
    let (status, error) = match (&record.expected_parent, &record.reconciliation_error) {
        (Some(parent), _) => {
            let prefix = format!(
                "request {} prepared commit {} from {parent}",
                record.request_id, record.commit
            );
            let proof = published_in_reflog(job, record);
            if !matches!(proof, Ok(true)) {
                let detail = proof.err().map_or_else(
                    || "no matching branch reflog entry".to_owned(),
                    |e| e.to_string(),
                );
                let mut unknown = PublishResponse::error(format!(
                    "{prefix}. Publication is uncertain ({detail}); inspect the branch before issuing another request."
                ));
                unknown.status = "publication_unknown".into();
                unknown.replayed = true;
                return unknown;
            }
            (
                "reconciliation_unknown",
                Some(format!(
                    "{prefix}. The branch reflog confirms publication. Inspect the shared index to verify reconciliation."
                )),
            )
        }
        (_, Some(error)) => ("reconciliation_failed", Some(error.clone())),
        _ => ("committed", None),
    };
    PublishResponse {
        status: status.into(),
        commit: Some(record.commit.clone()),
        tree: Some(record.tree.clone()),
        paths: record.paths.clone(),
        left: Vec::new(),
        conflicts: Vec::new(),
        error,
        replayed: true,
        moved: false,
    }
}

fn verify_head_branch(
    root: &Path,
    expected_branch: &str,
    prefix: &[String],
    deadline: Instant,
) -> Result<(), Error> {
    let out = git_safe(
        root,
        prefix,
        &["symbolic-ref", "-q", "HEAD"],
        None,
        deadline,
        4096,
    )
    .map_err(|_| {
        Error::from(format!(
            "HEAD is detached or not on bound local branch {expected_branch}; refusing commit"
        ))
    })?;
    let current =
        String::from_utf8(out).map_err(|_| Error::from("Git returned a non-UTF-8 symbolic-ref"))?;
    let current = current.trim();
    if current != expected_branch {
        return Err(format!(
            "checkout HEAD is {current}, not bound local branch {expected_branch}; refusing commit"
        )
        .into());
    }
    Ok(())
}

fn current_head_safe(root: &Path, prefix: &[String], deadline: Instant) -> Result<String, Error> {
    let bytes = git_safe(
        root,
        prefix,
        &["rev-parse", "--verify", "HEAD"],
        None,
        deadline,
        256,
    )
    .map_err(|_| Error::from("repository has no commit yet; make the first commit directly"))?;
    let sha = String::from_utf8(bytes)
        .map_err(|_| Error::from("Git returned a non-UTF-8 HEAD commit SHA"))?;
    let sha = sha.trim();
    if sha.is_empty() {
        return Err("repository HEAD is empty".into());
    }
    Ok(sha.to_owned())
}

fn tree_of_commit(
    root: &Path,
    prefix: &[String],
    commit: &str,
    deadline: Instant,
) -> Result<String, Error> {
    let bytes = git_safe(
        root,
        prefix,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
        None,
        deadline,
        256,
    )?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

/// Verifies that the job is live, unexpired, and still allowed by the owner
/// policy file re-read from disk.
fn verify_live_authority(
    state_dir: &Path,
    job: &WorkerCommitJob,
    live_check: &dyn Fn() -> Result<(), Error>,
) -> Result<(), Error> {
    live_check()?;
    let (git_dir, common_dir) = resolve_git_dirs(
        &job.canonical_worktree_root,
        Instant::now() + Duration::from_secs(5),
    )?;
    if git_dir != job.canonical_git_dir || common_dir != job.canonical_git_common_dir {
        return Err("worker checkout no longer resolves to the enrolled Git directories".into());
    }
    if crate::clock::now_ms() >= job.expires_at_ms {
        return Err("worker-commit job has expired; refusing commit".into());
    }
    let allowed = worker_commit_policy::is_worker_commit_allowed(
        state_dir,
        &job.canonical_worktree_root,
        &job.branch,
    )?;
    if !allowed {
        return Err(format!(
            "worker-commit policy is off or revoked for {} ({})",
            job.canonical_worktree_root.display(),
            job.branch
        )
        .into());
    }
    Ok(())
}

/// Runs the strict unattended publisher with the evidence supplied by the owner of the job.
pub(crate) fn publish_with_hooks(
    state_dir: &Path,
    job: &WorkerCommitJob,
    input: &PublishInput,
    live_check: &dyn Fn() -> Result<(), Error>,
    hooks: &PublishHooks<'_>,
) -> PublishResponse {
    if let Err(error) = validate_identifier("request_id", &input.request_id) {
        return PublishResponse::refused(error.to_string());
    }
    let cleaned_message = match validate_message(&input.message) {
        Ok(msg) => msg,
        Err(error) => return PublishResponse::refused(error.to_string()),
    };
    let path_filter = match validate_request_paths(&job.canonical_worktree_root, &input.paths) {
        Ok(paths) => paths,
        Err(error) => return PublishResponse::refused(error.to_string()),
    };
    let digest = match payload_digest(&cleaned_message, &path_filter) {
        Ok(digest) => digest,
        Err(error) => return PublishResponse::error(error.to_string()),
    };
    if let Err(error) = verify_live_authority(state_dir, job, live_check) {
        return PublishResponse::refused(error.to_string());
    }
    match with_publish_lock(
        state_dir,
        &job.canonical_git_common_dir,
        &job.branch,
        || {
            publish_locked(
                state_dir,
                job,
                &input.request_id,
                &cleaned_message,
                &path_filter,
                &digest,
                live_check,
                hooks,
            )
        },
    ) {
        Ok(response) => response,
        Err(error) => PublishResponse::error(error.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
fn publish_locked(
    state_dir: &Path,
    job: &WorkerCommitJob,
    request_id: &str,
    cleaned_message: &str,
    path_filter: &BTreeSet<String>,
    digest: &str,
    live_check: &dyn Fn() -> Result<(), Error>,
    hooks: &PublishHooks<'_>,
) -> Result<PublishResponse, Error> {
    let receipts = read_receipts(state_dir, &job.job_id)?;
    if let Some(existing) = receipts.receipts.get(request_id) {
        if existing.payload_digest == digest {
            return Ok(replay_response(job, existing));
        }
        return Ok(PublishResponse::conflict(
            Vec::new(),
            Vec::new(),
            Some(format!(
                "request_id `{request_id}` was already recorded for a different commit payload"
            )),
            false,
        ));
    }

    if let Err(error) = verify_live_authority(state_dir, job, live_check) {
        return Ok(PublishResponse::refused(error.to_string()));
    }
    if let Err(error) = no_operation_under_way(&job.canonical_git_dir) {
        return Ok(PublishResponse::refused(error.to_string()));
    }

    let deadline = Instant::now() + PUBLISH_TIMEOUT;
    let mut safe_prefix = build_safe_prefix(&job.canonical_worktree_root, deadline)?;
    safe_prefix.push(format!(
        "--git-dir={}",
        job.canonical_git_dir
            .to_str()
            .ok_or("invalid Git directory")?
    ));
    safe_prefix.push(format!(
        "--work-tree={}",
        job.canonical_worktree_root
            .to_str()
            .ok_or("invalid enrolled checkout")?
    ));
    if let Err(error) = check_mandatory_hooks(&job.canonical_worktree_root, deadline) {
        return Ok(PublishResponse::refused(error.to_string()));
    }
    if let Err(error) = check_repo_controlled_config(&job.canonical_worktree_root, deadline) {
        return Ok(PublishResponse::refused(error.to_string()));
    }

    let mut moved = false;
    for attempt in 0..MAX_CAS_ATTEMPTS {
        let outcome = try_publish_once(
            state_dir,
            job,
            request_id,
            cleaned_message,
            path_filter,
            digest,
            &safe_prefix,
            live_check,
            hooks,
            attempt,
            moved,
            deadline,
        )?;
        match outcome {
            AttemptResult::Done(response) => return Ok(response),
            AttemptResult::HeadMoved => {
                moved = true;
            }
        }
    }

    Ok(PublishResponse::conflict(
        Vec::new(),
        Vec::new(),
        Some(format!(
            "HEAD moved concurrently {MAX_CAS_ATTEMPTS} times during publish; nothing was committed"
        )),
        true,
    ))
}

enum AttemptResult {
    Done(PublishResponse),
    HeadMoved,
}

enum PlanOutcome {
    Ready {
        staged: Vec<(crate::ownership::commit::FileDiff, Choice)>,
        left_paths: Vec<String>,
        entries: Vec<journal::Entry>,
    },
    Early(PublishResponse),
}

#[allow(clippy::too_many_arguments)]
fn plan_and_check_strict(
    state_dir: &Path,
    job: &WorkerCommitJob,
    expected_head: &str,
    path_filter: &BTreeSet<String>,
    safe_prefix: &[String],
    hooks: &PublishHooks<'_>,
    moved: bool,
    deadline: Instant,
) -> Result<PlanOutcome, Error> {
    let root = &job.canonical_worktree_root;
    let mut entries = journal::entries(state_dir, root);
    let mut files = diff_safe(root, safe_prefix, &[expected_head], &[], deadline)?;
    files.extend(untracked_safe(root, root, safe_prefix, &[], deadline)?);
    if !path_filter.is_empty() {
        files.retain(|file| path_filter.contains(&file.path));
        let changed: BTreeSet<&String> = files.iter().map(|file| &file.path).collect();
        let missing: Vec<PublishConflict> = path_filter
            .iter()
            .filter(|path| !changed.contains(path))
            .map(|path| PublishConflict {
                path: path.clone(),
                lines: "the whole file".into(),
                sessions: Vec::new(),
                reason: "requested path has no uncommitted change".into(),
            })
            .collect();
        if !missing.is_empty() {
            return Ok(PlanOutcome::Early(PublishResponse::conflict(
                missing,
                Vec::new(),
                Some("one or more requested paths have no uncommitted changes".into()),
                moved,
            )));
        }
    }

    if let Some(source) = hooks.evidence {
        entries.retain(|entry| entry.session_id != job.session_id || entry.adopted_from.is_some());
        for file in &files {
            match source.observed_entry(
                &job.session_id,
                expected_head,
                &file.path,
                safe_prefix,
                deadline,
            ) {
                Ok(Some(entry)) => entries.push(entry),
                Ok(None) => {}
                Err(err) => {
                    return Ok(PlanOutcome::Early(PublishResponse::conflict(
                        Vec::new(),
                        Vec::new(),
                        Some(err.to_string()),
                        moved,
                    )));
                }
            }
        }
    }
    let planned = plan_strict(&job.session_id, root, files, &entries, deadline);
    let left_paths: Vec<String> = planned.left.iter().map(|l| l.path.clone()).collect();
    if !planned.refused.is_empty() {
        let conflicts = planned
            .refused
            .iter()
            .map(|r| PublishConflict {
                path: r.path.clone(),
                lines: r.lines.clone(),
                sessions: Vec::new(),
                reason: r.reason.clone(),
            })
            .collect();
        return Ok(PlanOutcome::Early(PublishResponse::conflict(
            conflicts,
            left_paths,
            Some("ambiguous line attribution in scope; nothing was committed".into()),
            moved,
        )));
    }

    if planned.staged.is_empty() {
        if !path_filter.is_empty() {
            let conflicts = path_filter
                .iter()
                .map(|path| {
                    let sessions = planned
                        .left
                        .iter()
                        .find(|l| &l.path == path)
                        .map(|l| l.sessions.clone())
                        .unwrap_or_default();
                    PublishConflict {
                        path: path.clone(),
                        lines: "the whole file".into(),
                        sessions,
                        reason: "path has no lines positively attributed to this worker session; unattended commits never claim unobserved or peer lines".into(),
                    }
                })
                .collect();
            return Ok(PlanOutcome::Early(PublishResponse::conflict(
                conflicts,
                left_paths,
                Some(
                    "requested paths contain no positively attributed lines for this worker".into(),
                ),
                moved,
            )));
        }
        return Ok(PlanOutcome::Early(PublishResponse {
            status: "nothing_to_commit".into(),
            commit: None,
            tree: None,
            paths: Vec::new(),
            left: left_paths,
            conflicts: Vec::new(),
            error: None,
            replayed: false,
            moved,
        }));
    }

    if let Some(early) = check_strict_reverts(
        state_dir,
        job,
        &planned.staged,
        &left_paths,
        safe_prefix,
        hooks,
        moved,
        deadline,
    ) {
        return Ok(PlanOutcome::Early(early));
    }

    let staged_paths: Vec<String> = planned.staged.iter().map(|(f, _)| f.path.clone()).collect();
    if let Err(error) = check_active_path_filters(root, &staged_paths, safe_prefix, deadline) {
        return Ok(PlanOutcome::Early(PublishResponse::refused(
            error.to_string(),
        )));
    }

    Ok(PlanOutcome::Ready {
        staged: planned.staged,
        left_paths,
        entries,
    })
}

#[allow(clippy::too_many_arguments)]
fn check_strict_reverts(
    state_dir: &Path,
    job: &WorkerCommitJob,
    staged: &[(crate::ownership::commit::FileDiff, Choice)],
    left_paths: &[String],
    safe_prefix: &[String],
    hooks: &PublishHooks<'_>,
    moved: bool,
    deadline: Instant,
) -> Option<PublishResponse> {
    let root = &job.canonical_worktree_root;
    let revert_check = {
        #[cfg(test)]
        {
            match hooks.live_sessions {
                Some(live) => reverts::detect_strict_with_live(
                    state_dir,
                    root,
                    &job.session_id,
                    staged,
                    live,
                    safe_prefix,
                    deadline,
                ),
                None => reverts::detect_strict(
                    state_dir,
                    root,
                    &job.workspace_id,
                    &job.session_id,
                    staged,
                    safe_prefix,
                    deadline,
                ),
            }
        }
        #[cfg(not(test))]
        {
            let _ = hooks;
            reverts::detect_strict(
                state_dir,
                root,
                &job.workspace_id,
                &job.session_id,
                staged,
                safe_prefix,
                deadline,
            )
        }
    };
    let found_reverts = match revert_check {
        Ok(found) => found,
        Err(error) => {
            return Some(PublishResponse::refused(format!(
                "cannot verify peer revert holds with coordinator: {error}; nothing was committed"
            )));
        }
    };
    if found_reverts.is_empty() {
        return None;
    }
    let conflicts = found_reverts
        .into_iter()
        .map(|rev| PublishConflict {
            path: rev.path,
            lines: rev.lines,
            sessions: vec![rev.session_id],
            reason: "commit would remove lines written by another session; unattended commits never override holds".into(),
        })
        .collect();
    Some(PublishResponse::conflict(
        conflicts,
        left_paths.to_vec(),
        Some("peer line hold refused the commit; nothing was committed".into()),
        moved,
    ))
}

#[allow(clippy::too_many_arguments)]
fn finalize_committed_publish(
    state_dir: &Path,
    job: &WorkerCommitJob,
    request_id: &str,
    digest: &str,
    commit_sha: String,
    proposed_tree: String,
    staged: &[(crate::ownership::commit::FileDiff, Choice)],
    left_paths: Vec<String>,
    entries: &[journal::Entry],
    safe_prefix: &[String],
    hooks: &PublishHooks<'_>,
    moved: bool,
) -> PublishResponse {
    let root = &job.canonical_worktree_root;
    let staged_paths: Vec<String> = staged.iter().map(|(f, _)| f.path.clone()).collect();
    let mut record = ReceiptRecord {
        request_id: request_id.to_owned(),
        payload_digest: digest.to_owned(),
        commit: commit_sha.clone(),
        tree: proposed_tree.clone(),
        paths: staged_paths.clone(),
        reconciliation_error: None,
        expected_parent: None,
        recorded_at_ms: crate::clock::now_ms(),
    };

    let committed: Committed = staged_paths
        .iter()
        .map(|path| (path.clone(), BTreeSet::new()))
        .collect();
    let taken = taken_lines(staged);
    let reconcile_deadline = Instant::now() + Duration::from_secs(60);
    let reconcile_result = if let Some(forced) = hooks.force_reconcile_error {
        Err(Error::from(forced))
    } else {
        update_shared_index_strict(
            root,
            &job.canonical_git_dir,
            &job.session_id,
            &committed,
            entries,
            &commit_sha,
            safe_prefix,
            reconcile_deadline,
        )
    };

    let own_sessions: BTreeSet<String> = entries
        .iter()
        .filter(|entry| {
            entry.adopted_from.is_none()
                && crate::ownership::commit::is_own(&job.session_id, &entry.session_id)
        })
        .map(|entry| entry.session_id.clone())
        .collect();
    let whole_paths: BTreeSet<String> = staged_paths
        .iter()
        .filter(|path| !taken.contains_key(*path))
        .cloned()
        .collect();
    if !whole_paths.is_empty() {
        journal::forget_unadopted(state_dir, root, &own_sessions, &whole_paths);
    }
    for (path, lines) in &taken {
        journal::discount_unadopted(state_dir, root, &own_sessions, path, lines);
    }

    if let Err(reconcile_err) = reconcile_result {
        let message = format!(
            "commit {commit_sha} succeeded on {}, but shared-index reconciliation failed: {reconcile_err}",
            job.branch
        );
        record.reconciliation_error = Some(message.clone());
        let _ = save_receipt(state_dir, &job.job_id, record);
        return PublishResponse {
            status: "reconciliation_failed".into(),
            commit: Some(commit_sha),
            tree: Some(proposed_tree),
            paths: staged_paths,
            left: left_paths,
            conflicts: Vec::new(),
            error: Some(message),
            replayed: false,
            moved,
        };
    }

    if let Err(save_err) = save_receipt(state_dir, &job.job_id, record) {
        return PublishResponse {
            status: "reconciliation_failed".into(),
            commit: Some(commit_sha),
            tree: Some(proposed_tree),
            paths: staged_paths,
            left: left_paths,
            conflicts: Vec::new(),
            error: Some(format!(
                "commit succeeded on {}, but recording the idempotency receipt failed: {save_err}",
                job.branch
            )),
            replayed: false,
            moved,
        };
    }

    PublishResponse {
        status: "committed".into(),
        commit: Some(commit_sha),
        tree: Some(proposed_tree),
        paths: staged_paths,
        left: left_paths,
        conflicts: Vec::new(),
        error: None,
        replayed: false,
        moved,
    }
}

#[allow(clippy::too_many_arguments)]
fn try_publish_once(
    state_dir: &Path,
    job: &WorkerCommitJob,
    request_id: &str,
    cleaned_message: &str,
    path_filter: &BTreeSet<String>,
    digest: &str,
    safe_prefix: &[String],
    live_check: &dyn Fn() -> Result<(), Error>,
    hooks: &PublishHooks<'_>,
    attempt: usize,
    moved: bool,
    deadline: Instant,
) -> Result<AttemptResult, Error> {
    let root = &job.canonical_worktree_root;
    if let Err(error) = verify_head_branch(root, &job.branch, safe_prefix, deadline) {
        return Ok(AttemptResult::Done(PublishResponse::refused(
            error.to_string(),
        )));
    }
    let expected_head = current_head_safe(root, safe_prefix, deadline)?;
    let head_tree = tree_of_commit(root, safe_prefix, &expected_head, deadline)?;

    let (staged, left_paths, entries) = match plan_and_check_strict(
        state_dir,
        job,
        &expected_head,
        path_filter,
        safe_prefix,
        hooks,
        moved,
        deadline,
    )? {
        PlanOutcome::Ready {
            staged,
            left_paths,
            entries,
        } => (staged, left_paths, entries),
        PlanOutcome::Early(response) => return Ok(AttemptResult::Done(response)),
    };

    let (proposed_tree, commit_sha) = match build_bound_commit(
        root,
        &job.canonical_git_dir,
        &expected_head,
        &head_tree,
        &staged,
        cleaned_message,
        safe_prefix,
        hooks.evidence,
        deadline,
    )? {
        BoundCommit::Prepared { tree, commit } => (tree, commit),
        BoundCommit::Conflict(reason) => {
            return Ok(AttemptResult::Done(PublishResponse::conflict(
                Vec::new(),
                left_paths,
                Some(reason),
                moved,
            )));
        }
        BoundCommit::Nothing => {
            return Ok(AttemptResult::Done(PublishResponse {
                status: "nothing_to_commit".into(),
                commit: None,
                tree: None,
                paths: Vec::new(),
                left: left_paths,
                conflicts: Vec::new(),
                error: None,
                replayed: false,
                moved,
            }));
        }
    };

    if let Some(hook) = hooks.before_update_ref {
        hook(attempt);
    }

    // Publish-time revocation, liveness, and branch recheck immediately before
    // moving the branch ref (ADR 0062).
    if let Err(error) = verify_live_authority(state_dir, job, live_check) {
        return Ok(AttemptResult::Done(PublishResponse::refused(format!(
            "revoked or expired before publish: {error}"
        ))));
    }
    if let Err(error) = verify_head_branch(root, &job.branch, safe_prefix, deadline) {
        return Ok(AttemptResult::Done(PublishResponse::refused(
            error.to_string(),
        )));
    }

    let prepared = ReceiptRecord {
        request_id: request_id.to_owned(),
        payload_digest: digest.to_owned(),
        commit: commit_sha.clone(),
        tree: proposed_tree.clone(),
        expected_parent: Some(expected_head.clone()),
        paths: staged.iter().map(|(diff, _)| diff.path.clone()).collect(),
        reconciliation_error: None,
        recorded_at_ms: crate::clock::now_ms(),
    };
    if let Some(outcome) = publish_ref(
        state_dir,
        job,
        &prepared,
        &expected_head,
        safe_prefix,
        live_check,
        hooks,
        deadline,
    )? {
        return Ok(outcome);
    }

    Ok(AttemptResult::Done(finalize_committed_publish(
        state_dir,
        job,
        request_id,
        digest,
        commit_sha,
        proposed_tree,
        &staged,
        left_paths,
        &entries,
        safe_prefix,
        hooks,
        moved,
    )))
}

/// Record the request before moving the ref. A completed CAS continues to
/// index reconciliation. A refusal, uncertain outcome or known race returns
/// to the caller with its own result.
#[allow(clippy::too_many_arguments)]
fn publish_ref(
    state_dir: &Path,
    job: &WorkerCommitJob,
    prepared: &ReceiptRecord,
    expected_head: &str,
    safe_prefix: &[String],
    live_check: &dyn Fn() -> Result<(), Error>,
    hooks: &PublishHooks<'_>,
    deadline: Instant,
) -> Result<Option<AttemptResult>, Error> {
    let root = &job.canonical_worktree_root;
    #[cfg(not(test))]
    let _ = hooks;
    save_receipt(state_dir, &job.job_id, prepared.clone())?;
    #[cfg(test)]
    if hooks.interrupt_before_ref {
        return Err("simulated interrupt before publishing the branch".into());
    }

    // Serialize the final check and Git CAS with the owner's enable and disable.
    // Once disable returns, this request either already moved the ref or must refuse.
    let policy_guard = worker_commit_policy::lock_policy(state_dir)?;
    let current = verify_live_authority(state_dir, job, live_check)
        .and_then(|()| verify_head_branch(root, &job.branch, safe_prefix, deadline));
    if let Err(error) = current {
        discard_unpublished(state_dir, &job.job_id, prepared)?;
        return Ok(Some(AttemptResult::Done(PublishResponse::refused(
            format!("enrollment or branch changed before publish: {error}"),
        ))));
    }
    let reflog_msg = request_reflog(job, &prepared.request_id);
    let updated = git_safe(
        root,
        safe_prefix,
        &[
            "update-ref",
            "--create-reflog",
            "-m",
            &reflog_msg,
            &job.branch,
            &prepared.commit,
            expected_head,
        ],
        None,
        deadline,
        GIT_LIMIT,
    );
    #[cfg(test)]
    if updated.is_ok()
        && let Some(hook) = hooks.after_ref
    {
        hook();
    }
    drop(policy_guard);
    if let Err(update_err) = updated {
        // A Git timeout can lose the reply to a successful CAS. Check durable
        // branch evidence before replacing this request's prepared intent.
        if !published_in_reflog(job, prepared)?
            && current_head_safe(root, safe_prefix, deadline)? != expected_head
        {
            discard_unpublished(state_dir, &job.job_id, prepared)?;
            return Ok(Some(AttemptResult::HeadMoved));
        }
        let mut replay = replay_response(job, prepared);
        if replay.status == "publication_unknown" {
            replay.error = Some(format!(
                "update of {} returned {update_err}. {}",
                job.branch,
                replay.error.unwrap_or_default()
            ));
        }
        return Ok(Some(AttemptResult::Done(replay)));
    }

    Ok(None)
}

enum BoundCommit {
    Nothing,
    Conflict(String),
    Prepared { tree: String, commit: String },
}

#[allow(clippy::too_many_arguments)]
fn build_bound_commit(
    root: &Path,
    git_dir: &Path,
    expected_head: &str,
    head_tree: &str,
    staged: &[(crate::ownership::commit::FileDiff, Choice)],
    cleaned_message: &str,
    safe_prefix: &[String],
    evidence: Option<&super::worker_commit_evidence::NativeEvidence>,
    deadline: Instant,
) -> Result<BoundCommit, Error> {
    let name = private_name();
    let private_index = git_dir.join(format!("{name}.wc.index"));
    let message_file = git_dir.join(format!("{name}.wc.msg"));
    let _cleanup = TempCleanup(vec![private_index.clone(), message_file.clone()]);

    git_safe(
        root,
        safe_prefix,
        &["read-tree", expected_head],
        Some(&private_index),
        deadline,
        GIT_LIMIT,
    )?;
    stage_safe(
        root,
        git_dir,
        staged,
        Some(&private_index),
        safe_prefix,
        deadline,
    )?;
    let tree_bytes = git_safe(
        root,
        safe_prefix,
        &["write-tree"],
        Some(&private_index),
        deadline,
        256,
    )?;
    let proposed_tree = String::from_utf8(tree_bytes)
        .map_err(|_| Error::from("Git returned a non-UTF-8 tree SHA"))?
        .trim()
        .to_owned();
    if proposed_tree.is_empty() || proposed_tree == head_tree {
        return Ok(BoundCommit::Nothing);
    }

    if let Some(evidence) = evidence {
        let paths = staged
            .iter()
            .map(|(diff, _)| diff.path.clone())
            .collect::<Vec<_>>();
        if let Err(error) =
            evidence.verify_tree(expected_head, &proposed_tree, &paths, safe_prefix, deadline)
        {
            return Ok(BoundCommit::Conflict(error.to_string()));
        }
    }
    {
        use std::io::Write as _;
        let mut msg = local::new_private_file(&message_file)
            .map_err(|e| format!("cannot create temporary commit message file: {e}"))?;
        msg.write_all(cleaned_message.as_bytes())?;
    }
    let sign = super::worker_commit_safety::optional_config(
        root,
        &["config", "--bool", "--get", "commit.gpgSign"],
        deadline,
        64,
    )?
    .is_some_and(|value| value.trim_ascii() == b"true");
    let message_path = message_file.to_string_lossy().into_owned();
    let mut args = vec![
        "commit-tree",
        proposed_tree.as_str(),
        "-p",
        expected_head,
        "-F",
        message_path.as_str(),
    ];
    if sign {
        args.push("-S");
    }
    let commit_bytes = git_safe(root, safe_prefix, &args, None, deadline, 256)?;
    let commit_sha = String::from_utf8(commit_bytes)
        .map_err(|_| Error::from("Git returned a non-UTF-8 commit SHA"))?
        .trim()
        .to_owned();
    Ok(BoundCommit::Prepared {
        tree: proposed_tree,
        commit: commit_sha,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct LinkedFixture {
        base: PathBuf,
        primary: PathBuf,
        linked: PathBuf,
        remote: PathBuf,
        state: PathBuf,
    }

    impl LinkedFixture {
        fn new(name: &str) -> Self {
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            #[cfg(unix)]
            let parent = PathBuf::from("/tmp");
            #[cfg(not(unix))]
            let parent = std::env::temp_dir();
            let raw = parent.join(format!("lswc-{name}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&raw);
            fs::create_dir_all(&raw).unwrap();
            let base = fs::canonicalize(&raw).unwrap();
            let primary = base.join("primary");
            let linked = base.join("linked");
            let remote = base.join("remote.git");
            let state = base.join("state");
            fs::create_dir_all(&primary).unwrap();
            local::private_directory(&state).unwrap();

            run_git(
                &base,
                &["init", "-q", "--bare", "-b", "trunk", "remote.git"],
            );
            run_git(&primary, &["init", "-q", "-b", "main"]);
            run_git(&primary, &["config", "--local", "user.name", "Owner"]);
            run_git(
                &primary,
                &["config", "--local", "user.email", "owner@example.invalid"],
            );
            let initial = (1..=20).map(|n| format!("line {n}\n")).collect::<String>();
            fs::write(primary.join("shared.txt"), &initial).unwrap();
            fs::write(primary.join("other.txt"), "other base 1\nother base 2\n").unwrap();
            run_git(&primary, &["add", "."]);
            run_git(&primary, &["commit", "-qm", "init"]);
            run_git(
                &primary,
                &["remote", "add", "origin", remote.to_str().unwrap()],
            );
            run_git(&primary, &["push", "-q", "origin", "main:trunk"]);
            run_git(
                &primary,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "work/981",
                    linked.to_str().unwrap(),
                    "main",
                ],
            );
            let linked = fs::canonicalize(&linked).unwrap();
            worker_commit_policy::enable(&state, &linked, "work/981").unwrap();
            Self {
                base,
                primary,
                linked,
                remote,
                state,
            }
        }

        fn enroll(&self, session_id: &str, job_id: &str) -> WorkerCommitJob {
            WorkerCommitJob::enroll(
                &self.state,
                "ws-linked".into(),
                &self.linked,
                "work/981",
                Host::Codex,
                session_id.into(),
                job_id.into(),
                60_000,
            )
            .unwrap()
        }

        fn journal_edit(&self, session: &str, op: &str, rel: &str, before: &[u8], after: &[u8]) {
            fs::write(self.linked.join(rel), before).unwrap();
            journal::before_edit(&self.state, op, &self.linked, &[rel.to_owned()]);
            fs::write(self.linked.join(rel), after).unwrap();
            let n = journal::record(
                &self.state,
                &self.linked,
                session,
                &[rel.to_owned()],
                journal::Origin::Edit { operation_id: op },
            )
            .unwrap();
            assert!(n >= 1, "expected journal entry for {session} {rel}");
        }

        fn head(&self) -> String {
            String::from_utf8(run_git(&self.linked, &["rev-parse", "HEAD"]))
                .unwrap()
                .trim()
                .to_owned()
        }

        fn remote_trunk(&self) -> String {
            String::from_utf8(run_git(&self.remote, &["rev-parse", "refs/heads/trunk"]))
                .unwrap()
                .trim()
                .to_owned()
        }
    }

    impl Drop for LinkedFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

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

    fn live_set(sessions: &[&str]) -> BTreeSet<String> {
        sessions.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn path_validation_refuses_absolute_parent_git_and_symlink_escapes() {
        let fx = LinkedFixture::new("paths");
        for bad in [
            "",
            "/etc/passwd",
            "../outside.txt",
            "a/../../outside.txt",
            ".git",
            ".git/config",
            ".GIT/hooks/pre-commit",
            "sub/.git/HEAD",
            "a\\b.txt",
            "bad\nname.txt",
        ] {
            assert!(
                validate_request_paths(&fx.linked, &[bad.to_owned()]).is_err(),
                "expected {bad:?} rejected"
            );
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = fx.base.join("outside.txt");
            fs::write(&outside, "secret\n").unwrap();
            symlink(&outside, fx.linked.join("escape-link.txt")).unwrap();
            assert!(validate_request_paths(&fx.linked, &["escape-link.txt".into()]).is_err());
        }

        let ok = validate_request_paths(
            &fx.linked,
            &[
                "./shared.txt".into(),
                "other.txt".into(),
                "shared.txt".into(),
            ],
        )
        .unwrap();
        assert_eq!(
            ok.into_iter().collect::<Vec<_>>(),
            vec!["other.txt", "shared.txt"]
        );
    }

    #[test]
    fn strict_attribution_preserves_peer_staged_unstaged_unobserved_and_remote() {
        let fx = LinkedFixture::new("strict");
        let job = fx.enroll("codex.worker-1", "wcj-strict-1");
        let base_remote = fx.remote_trunk();
        let before = fs::read(fx.linked.join("shared.txt")).unwrap();

        // 1. Peer stages hunk at line 2 into the shared Git index.
        let v1 = String::from_utf8(before.clone())
            .unwrap()
            .replace("line 2\n", "line 2 PEER_STAGED_SECRET\n");
        fx.journal_edit(
            "claude-code.peer",
            "op-p1",
            "shared.txt",
            &before,
            v1.as_bytes(),
        );
        run_git(&fx.linked, &["add", "shared.txt"]);

        // 2. Peer also adds an unstaged hunk at line 7.
        let v2 = v1.replace("line 7\n", "line 7 PEER_UNSTAGED_SECRET\n");
        fx.journal_edit(
            "claude-code.peer",
            "op-p2",
            "shared.txt",
            v1.as_bytes(),
            v2.as_bytes(),
        );

        // 3. Unobserved edit (no journal entry) at line 12.
        let v3 = v2.replace("line 12\n", "line 12 UNOBSERVED_OWNER\n");
        fs::write(fx.linked.join("shared.txt"), &v3).unwrap();

        // 4. Worker edits line 18 (positively attributed to worker).
        let v4 = v3.replace("line 18\n", "line 18 WORKER_OWNED\n");
        fx.journal_edit(
            "codex.worker-1",
            "op-w1",
            "shared.txt",
            v3.as_bytes(),
            v4.as_bytes(),
        );

        // Also create an unobserved file.
        fs::write(fx.linked.join("unobserved.txt"), "unobserved content\n").unwrap();

        let live = live_set(&["codex.worker-1", "claude-code.peer"]);
        let hooks = PublishHooks {
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };

        // Naming the unobserved file must NOT claim it (claimed disabled).
        let claim_try = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-claim".into(),
                message: "try claim unobserved".into(),
                paths: vec!["unobserved.txt".into()],
            },
            &|| Ok(()),
            &hooks,
        );
        assert_eq!(claim_try.status, "conflict", "{claim_try:?}");
        assert!(claim_try.commit.is_none());

        // Now commit with path filter narrowing to shared.txt.
        let resp = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-1".into(),
                message: "worker change on line 18".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks,
        );
        assert_eq!(resp.status, "committed", "{resp:?}");
        let sha = resp.commit.clone().expect("commit sha");
        assert_eq!(fx.head(), sha);

        // Committed blob contains ONLY worker's line 18; peer staged, peer
        // unstaged, and unobserved lines are absent from the commit.
        let committed_blob =
            String::from_utf8(run_git(&fx.linked, &["show", &format!("{sha}:shared.txt")]))
                .unwrap();
        assert!(
            committed_blob.contains("line 18 WORKER_OWNED\n"),
            "{committed_blob}"
        );
        assert!(
            !committed_blob.contains("PEER_STAGED_SECRET"),
            "{committed_blob}"
        );
        assert!(
            !committed_blob.contains("PEER_UNSTAGED_SECRET"),
            "{committed_blob}"
        );
        assert!(
            !committed_blob.contains("UNOBSERVED_OWNER"),
            "{committed_blob}"
        );

        // Shared index still has peer's staged hunk, and does NOT show worker's
        // committed line 18 as a staged reversal!
        let cached_diff = String::from_utf8(run_git(&fx.linked, &["diff", "--cached"])).unwrap();
        assert!(cached_diff.contains("PEER_STAGED_SECRET"), "{cached_diff}");
        assert!(!cached_diff.contains("WORKER_OWNED"), "{cached_diff}");

        // Working tree still has all four edits intact and unobserved.txt untouched.
        let wt = fs::read_to_string(fx.linked.join("shared.txt")).unwrap();
        assert!(wt.contains("PEER_STAGED_SECRET"));
        assert!(wt.contains("PEER_UNSTAGED_SECRET"));
        assert!(wt.contains("UNOBSERVED_OWNER"));
        assert!(wt.contains("WORKER_OWNED"));
        assert_eq!(
            fs::read_to_string(fx.linked.join("unobserved.txt")).unwrap(),
            "unobserved content\n"
        );

        // Remote refs are completely untouched.
        assert_eq!(fx.remote_trunk(), base_remote);
    }

    #[test]
    fn excludes_adopted_entries_mixed_hunks_without_content_leak_and_never_overrides_holds() {
        let fx = LinkedFixture::new("holds");
        let job = fx.enroll("codex.worker-2", "wcj-holds-1");
        let live = live_set(&["codex.worker-2", "claude-code.live-peer"]);
        let hooks = PublishHooks {
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };

        // 1. Adopted entries from an ended session are excluded even after journal::reassign.
        let other_before = fs::read(fx.linked.join("other.txt")).unwrap();
        let other_after = b"other base 1\nended session line\nother base 2\n";
        fx.journal_edit(
            "claude-code.ended",
            "op-ended",
            "other.txt",
            &other_before,
            other_after,
        );
        journal::reassign(
            &fx.state,
            &fx.linked,
            "claude-code.ended",
            &[],
            "codex.worker-2",
        )
        .unwrap();
        let adopted_try = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-adopted".into(),
                message: "try commit adopted".into(),
                paths: vec!["other.txt".into()],
            },
            &|| Ok(()),
            &hooks,
        );
        assert_eq!(adopted_try.status, "conflict", "{adopted_try:?}");
        assert!(adopted_try.commit.is_none());

        // 2. Unsplit mixed hunk returns recoverable conflict without leaking peer line content.
        let before = fs::read(fx.linked.join("shared.txt")).unwrap();
        let v1 = String::from_utf8(before.clone())
            .unwrap()
            .replace("line 5\n", "line 5 PEER_CONFIDENTIAL_TOKEN_999\n");
        fx.journal_edit(
            "claude-code.live-peer",
            "op-mix1",
            "shared.txt",
            &before,
            v1.as_bytes(),
        );
        // Worker replaces the peer's own added line -> REPLACED unsplit mixed hunk!
        let v2 = v1.replace(
            "line 5 PEER_CONFIDENTIAL_TOKEN_999\n",
            "line 5 worker_replacement\n",
        );
        fx.journal_edit(
            "codex.worker-2",
            "op-mix2",
            "shared.txt",
            v1.as_bytes(),
            v2.as_bytes(),
        );
        let mixed = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-mixed".into(),
                message: "mixed hunk".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks,
        );
        assert_eq!(mixed.status, "conflict", "{mixed:?}");
        assert!(mixed.commit.is_none());
        let serialized = serde_json::to_string(&mixed).unwrap();
        assert!(
            !serialized.contains("PEER_CONFIDENTIAL_TOKEN_999"),
            "conflict must never leak peer line content: {serialized}"
        );

        // 3. Live-peer revert hold is NEVER overridden on retry.
        // Restore shared.txt and create a live-peer commit via mine_reflog, then worker deletes it.
        run_git(&fx.linked, &["checkout", "--", "shared.txt"]);
        let peer_base = fs::read_to_string(fx.linked.join("shared.txt")).unwrap();
        let with_peer = format!("{peer_base}live_peer_important_feature_line\n");
        fs::write(fx.linked.join("shared.txt"), &with_peer).unwrap();
        run_git(&fx.linked, &["add", "shared.txt"]);
        run_git(&fx.linked, &["commit", "-qm", "peer feature"]);
        let peer_head = fx.head();
        let peer_reflog = mine_reflog("claude-code.live-peer");
        run_git(
            &fx.linked,
            &["update-ref", "-m", &peer_reflog, "HEAD", &peer_head],
        );

        // Worker removes the live peer's committed line.
        let reverted_text = peer_base;
        fx.journal_edit(
            "codex.worker-2",
            "op-rev1",
            "shared.txt",
            with_peer.as_bytes(),
            reverted_text.as_bytes(),
        );
        for req_id in ["req-revert-1", "req-revert-2"] {
            let held = publish_with_hooks(
                &fx.state,
                &job,
                &PublishInput {
                    request_id: req_id.into(),
                    message: "revert peer line".into(),
                    paths: vec!["shared.txt".into()],
                },
                &|| Ok(()),
                &hooks,
            );
            assert_eq!(
                held.status, "conflict",
                "attempt {req_id} must stay held without override: {held:?}"
            );
            assert!(held.commit.is_none());
            assert!(
                held.conflicts
                    .iter()
                    .any(|c| c.sessions.iter().any(|s| s == "claude-code.live-peer")),
                "{held:?}"
            );
        }
        assert_eq!(fx.head(), peer_head);
    }

    #[test]
    fn concurrent_head_move_recomputes_cas_and_stops_at_retry_bound() {
        let fx = LinkedFixture::new("cas");
        let job = fx.enroll("codex.worker-cas", "wcj-cas-1");
        let live = live_set(&["codex.worker-cas"]);

        let before = fs::read(fx.linked.join("shared.txt")).unwrap();
        let after = String::from_utf8(before.clone())
            .unwrap()
            .replace("line 19\n", "line 19 worker_cas\n");
        fx.journal_edit(
            "codex.worker-cas",
            "op-cas",
            "shared.txt",
            &before,
            after.as_bytes(),
        );

        // Move HEAD once right before attempt 0's update-ref using a separate commit on other.txt.
        let linked_clone = fx.linked.clone();
        let moved_sha = Mutex::new(String::new());
        let move_once = |attempt: usize| {
            if attempt == 0 {
                let head = String::from_utf8(run_git(&linked_clone, &["rev-parse", "HEAD"]))
                    .unwrap()
                    .trim()
                    .to_owned();
                let tree = {
                    let idx = linked_clone.join(".git-cas-tmp");
                    let _ = fs::remove_file(&idx);
                    fs::write(linked_clone.join("peer_race.txt"), "peer race\n").unwrap();
                    let status = Command::new("git")
                        .current_dir(&linked_clone)
                        .env("GIT_INDEX_FILE", &idx)
                        .env("GIT_CONFIG_NOSYSTEM", "1")
                        .env("GIT_CONFIG_GLOBAL", "/dev/null")
                        .args(["read-tree", &head])
                        .status()
                        .unwrap();
                    assert!(status.success());
                    let status = Command::new("git")
                        .current_dir(&linked_clone)
                        .env("GIT_INDEX_FILE", &idx)
                        .env("GIT_CONFIG_NOSYSTEM", "1")
                        .env("GIT_CONFIG_GLOBAL", "/dev/null")
                        .args(["add", "peer_race.txt"])
                        .status()
                        .unwrap();
                    assert!(status.success());
                    let out = Command::new("git")
                        .current_dir(&linked_clone)
                        .env("GIT_INDEX_FILE", &idx)
                        .env("GIT_CONFIG_NOSYSTEM", "1")
                        .env("GIT_CONFIG_GLOBAL", "/dev/null")
                        .args(["write-tree"])
                        .output()
                        .unwrap();
                    let _ = fs::remove_file(&idx);
                    String::from_utf8(out.stdout).unwrap().trim().to_owned()
                };
                let commit = String::from_utf8(run_git(
                    &linked_clone,
                    &["commit-tree", &tree, "-p", &head, "-m", "concurrent peer"],
                ))
                .unwrap()
                .trim()
                .to_owned();
                run_git(
                    &linked_clone,
                    &["update-ref", "refs/heads/work/981", &commit, &head],
                );
                *moved_sha.lock().unwrap() = commit;
            }
        };

        let hooks = PublishHooks {
            before_update_ref: Some(&move_once),
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };
        let resp = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-cas-ok".into(),
                message: "worker cas retry".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks,
        );
        assert_eq!(resp.status, "committed", "{resp:?}");
        assert!(resp.moved);
        let sha = resp.commit.expect("commit sha");
        let parent = String::from_utf8(run_git(&fx.linked, &["rev-parse", &format!("{sha}^")]))
            .unwrap()
            .trim()
            .to_owned();
        assert_eq!(parent, *moved_sha.lock().unwrap());

        // Now move HEAD on EVERY attempt -> stops at MAX_CAS_ATTEMPTS with nothing committed.
        let before2 = fs::read(fx.linked.join("shared.txt")).unwrap();
        let after2 = String::from_utf8(before2.clone())
            .unwrap()
            .replace("line 20\n", "line 20 worker_cas_2\n");
        fx.journal_edit(
            "codex.worker-cas",
            "op-cas-2",
            "shared.txt",
            &before2,
            after2.as_bytes(),
        );
        let linked_clone2 = fx.linked.clone();
        let move_always = |attempt: usize| {
            let head = String::from_utf8(run_git(&linked_clone2, &["rev-parse", "HEAD"]))
                .unwrap()
                .trim()
                .to_owned();
            let tree = String::from_utf8(run_git(&linked_clone2, &["rev-parse", "HEAD^{tree}"]))
                .unwrap()
                .trim()
                .to_owned();
            let commit = String::from_utf8(run_git(
                &linked_clone2,
                &[
                    "commit-tree",
                    &tree,
                    "-p",
                    &head,
                    "-m",
                    &format!("churn {attempt}"),
                ],
            ))
            .unwrap()
            .trim()
            .to_owned();
            run_git(
                &linked_clone2,
                &["update-ref", "refs/heads/work/981", &commit, &head],
            );
        };
        let hooks2 = PublishHooks {
            before_update_ref: Some(&move_always),
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };
        let bound = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-cas-bound".into(),
                message: "exceeds retry bound".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks2,
        );
        assert_eq!(bound.status, "conflict", "{bound:?}");
        assert!(bound.moved);
        assert!(bound.commit.is_none());
    }

    #[test]
    fn retry_recovers_the_sha_after_interruption_immediately_after_ref_update() {
        let request = PublishInput {
            request_id: "interrupted-request".into(),
            message: "save the worker edit".into(),
            paths: vec!["shared.txt".into()],
        };
        const CHILD_STATE: &str = "LANGSPAN_TEST_981_CRASH_STATE";
        const CRASH_CODE: i32 = 86;
        if let Some(path) = std::env::var_os(CHILD_STATE) {
            let state = PathBuf::from(path);
            let job: WorkerCommitJob =
                serde_json::from_slice(&fs::read(state.join("job.json")).unwrap()).unwrap();
            let live = live_set(&[&job.session_id]);
            let stop = || -> () { std::process::exit(CRASH_CODE) };
            let result = publish_with_hooks(
                &state,
                &job,
                &request,
                &|| Ok(()),
                &PublishHooks {
                    after_ref: Some(&stop),
                    live_sessions: Some(&live),
                    ..PublishHooks::default()
                },
            );
            panic!("writer returned before crash checkpoint: {result:?}");
        }
        let fx = LinkedFixture::new("interrupted");
        let session = "codex.worker-interrupt";
        let job = fx.enroll(session, "wcj-interrupt");
        let live = live_set(&[session]);
        let before = fs::read(fx.linked.join("shared.txt")).unwrap();
        let after = String::from_utf8(before.clone())
            .unwrap()
            .replace("line 1\n", "worker line\n");
        fx.journal_edit(
            session,
            "op-interrupt",
            "shared.txt",
            &before,
            after.as_bytes(),
        );
        let start = fx.head();
        let before = PublishInput {
            request_id: "before-publish".into(),
            message: request.message.clone(),
            paths: request.paths.clone(),
        };
        let interrupted_before = publish_with_hooks(
            &fx.state,
            &job,
            &before,
            &|| Ok(()),
            &PublishHooks {
                live_sessions: Some(&live),
                interrupt_before_ref: true,
                ..PublishHooks::default()
            },
        );
        assert_eq!(interrupted_before.status, "error");
        assert_eq!(fx.head(), start);
        let mut known = Vec::new();
        recover_job_commits(&fx.state, &job, &mut known).unwrap();
        assert!(
            known.is_empty(),
            "a prepared object is insufficient proof of publication"
        );
        fs::write(fx.state.join("job.json"), serde_json::to_vec(&job).unwrap()).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "dispatch::worker_commit_publisher::tests::retry_recovers_the_sha_after_interruption_immediately_after_ref_update"])
            .env(CHILD_STATE, &fx.state)
            .output().unwrap();
        assert_eq!(child.status.code(), Some(CRASH_CODE), "{child:?}");
        let committed = fx.head();
        assert_ne!(start, committed);
        let replay = publish_with_hooks(
            &fx.state,
            &job,
            &request,
            &|| Ok(()),
            &PublishHooks {
                live_sessions: Some(&live),
                ..PublishHooks::default()
            },
        );
        assert!(replay.replayed, "{replay:?}");
        let mut parent_recovered = Vec::new();
        recover_job_commits(&fx.state, &job, &mut parent_recovered).unwrap();
        assert_eq!(parent_recovered, vec![committed.clone()]);
        assert_eq!(replay.commit.as_ref(), Some(&committed));
        assert_eq!(replay.status, "reconciliation_unknown");
        assert_eq!(fx.head(), committed);
        // The second request published the same change. Its reflog proof
        // cannot turn the first request's prepared object into a success.
        let unknown = publish_with_hooks(
            &fx.state,
            &job,
            &before,
            &|| Ok(()),
            &PublishHooks {
                live_sessions: Some(&live),
                ..PublishHooks::default()
            },
        );
        assert_eq!(unknown.status, "publication_unknown");
        assert!(unknown.replayed && unknown.commit.is_none());
        assert_eq!(fx.head(), committed);
    }

    #[test]
    fn publish_time_revocation_and_reconciliation_failure_with_sha_recovery() {
        let fx = LinkedFixture::new("revoke-rec");
        let job = fx.enroll("codex.worker-rr", "wcj-rr-1");
        let live = live_set(&["codex.worker-rr"]);

        let before = fs::read(fx.linked.join("shared.txt")).unwrap();
        let after = String::from_utf8(before.clone())
            .unwrap()
            .replace("line 1\n", "line 1 worker_rr\n");
        fx.journal_edit(
            "codex.worker-rr",
            "op-rr",
            "shared.txt",
            &before,
            after.as_bytes(),
        );
        let head_before = fx.head();

        // Revoke policy immediately before update-ref!
        let state_clone = fx.state.clone();
        let linked_clone = fx.linked.clone();
        let revoke_now = |_attempt: usize| {
            worker_commit_policy::disable(&state_clone, &linked_clone, "work/981").unwrap();
        };
        let hooks_revoke = PublishHooks {
            before_update_ref: Some(&revoke_now),
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };
        let refused = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-revoked".into(),
                message: "revoked right before publish".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks_revoke,
        );
        assert_eq!(refused.status, "refused", "{refused:?}");
        assert!(refused.commit.is_none());
        assert_eq!(fx.head(), head_before);

        // Re-enable policy and simulate a post-commit shared-index reconciliation failure.
        worker_commit_policy::enable(&fx.state, &fx.linked, "work/981").unwrap();
        let revoker = Mutex::new(None);
        let concurrent_revoke = || {
            assert_ne!(fx.head(), head_before);
            let state = fx.state.clone();
            let root = fx.linked.clone();
            let (probed_tx, probed_rx) = std::sync::mpsc::channel();
            let disable = std::thread::spawn(move || {
                let file =
                    local::private_file(&state.join("worker-commit-policy.lock"), true).unwrap();
                let blocked = matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock));
                drop(file);
                probed_tx.send(blocked).unwrap();
                worker_commit_policy::disable(&state, &root, "work/981")
                    .unwrap()
                    .1
            });
            assert!(
                probed_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
                "revocation must still contend on the owner lock after Git CAS"
            );
            *revoker.lock().unwrap() = Some(disable);
        };
        let hooks_reconcile = PublishHooks {
            after_ref: Some(&concurrent_revoke),
            force_reconcile_error: Some("simulated shared index lock failure"),
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };
        let failed_rec = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-rec-1".into(),
                message: "commit with reconcile fail".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks_reconcile,
        );
        assert!(revoker.into_inner().unwrap().unwrap().join().unwrap());
        assert_eq!(failed_rec.status, "reconciliation_failed", "{failed_rec:?}");
        let sha = failed_rec.commit.clone().expect("committed sha reported");
        assert_eq!(fx.head(), sha);
        assert!(
            failed_rec.error.as_deref().unwrap_or("").contains(&sha),
            "{failed_rec:?}"
        );

        // Replaying the same request_id + same payload recovers the exact recorded SHA without duplicating!
        let denied = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "after-disable".into(),
                message: "save a later change".into(),
                paths: vec![],
            },
            &|| Ok(()),
            &PublishHooks::default(),
        );
        assert_eq!(denied.status, "refused", "{denied:?}");
        assert_eq!(fx.head(), sha);
        worker_commit_policy::enable(&fx.state, &fx.linked, "work/981").unwrap();
        let replayed = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-rec-1".into(),
                message: "commit with reconcile fail".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &PublishHooks {
                live_sessions: Some(&live),
                ..PublishHooks::default()
            },
        );
        assert!(replayed.replayed, "{replayed:?}");
        assert_eq!(replayed.commit.as_deref(), Some(sha.as_str()));
        assert_eq!(fx.head(), sha);
    }

    #[test]
    fn included_local_settings_and_invalid_signing_policy_stop_publication() {
        let fx = LinkedFixture::new("config-scope");
        let deadline = Instant::now() + Duration::from_secs(10);
        let included = fx.base.join("included-config");
        fs::write(&included, "[core]\n\tfsmonitor = true\n").unwrap();
        run_git(
            &fx.linked,
            &[
                "config",
                "--local",
                "include.path",
                included.to_str().unwrap(),
            ],
        );
        assert!(
            check_repo_controlled_config(&fx.linked, deadline)
                .unwrap_err()
                .to_string()
                .contains("fsmonitor")
        );
        run_git(
            &fx.linked,
            &["config", "--local", "commit.gpgSign", "invalid-boolean"],
        );
        assert!(
            super::super::worker_commit_safety::optional_config(
                &fx.linked,
                &["config", "--bool", "--get", "commit.gpgSign"],
                deadline,
                64
            )
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn repo_controlled_hooks_filters_diff_drivers_and_local_gpg_never_run() {
        use std::os::unix::fs::PermissionsExt as _;

        let fx = LinkedFixture::new("hooks");
        let job = fx.enroll("codex.worker-h", "wcj-h-1");
        let live = live_set(&["codex.worker-h"]);
        let hooks = PublishHooks {
            live_sessions: Some(&live),
            ..PublishHooks::default()
        };

        let before = fs::read(fx.linked.join("shared.txt")).unwrap();
        let after = String::from_utf8(before.clone())
            .unwrap()
            .replace("line 3\n", "line 3 worker_h\n");
        fx.journal_edit(
            "codex.worker-h",
            "op-h",
            "shared.txt",
            &before,
            after.as_bytes(),
        );
        let head_before = fx.head();
        let sentinel = fx.base.join("hook-ran-sentinel");

        // 1. Mandatory hooks in default hooks directory must never execute.
        let hooks_dir = fx.primary.join(".git/hooks");
        fs::create_dir_all(&hooks_dir).unwrap();
        for hook_name in super::super::worker_commit_safety::MANDATORY_HOOKS {
            let hook_path = hooks_dir.join(hook_name);
            fs::write(
                &hook_path,
                format!("#!/bin/sh\necho ran > {}\nexit 0\n", sentinel.display()),
            )
            .unwrap();
            fs::set_permissions(&hook_path, fs::Permissions::from_mode(0o755)).unwrap();

            let resp = publish_with_hooks(
                &fx.state,
                &job,
                &PublishInput {
                    request_id: format!("req-{hook_name}"),
                    message: "should not run hook".into(),
                    paths: vec!["shared.txt".into()],
                },
                &|| Ok(()),
                &hooks,
            );
            assert_eq!(resp.status, "refused", "{hook_name}: {resp:?}");
            assert!(!sentinel.exists(), "hook {hook_name} must never execute");
            assert_eq!(fx.head(), head_before);
            fs::remove_file(&hook_path).unwrap();
        }

        // 2. Local clean filter must never execute and invalidates the attempt.
        run_git(
            &fx.linked,
            &[
                "config",
                "--local",
                "filter.evil.clean",
                &format!("touch {} && cat", sentinel.display()),
            ],
        );
        let filter_resp = publish_with_hooks(
            &fx.state,
            &job,
            &PublishInput {
                request_id: "req-filter".into(),
                message: "should not run filter".into(),
                paths: vec!["shared.txt".into()],
            },
            &|| Ok(()),
            &hooks,
        );
        assert_eq!(filter_resp.status, "refused", "{filter_resp:?}");
        assert!(!sentinel.exists(), "clean filter must never execute");
        assert_eq!(fx.head(), head_before);
        run_git(
            &fx.linked,
            &["config", "--local", "--unset", "filter.evil.clean"],
        );

        // 3. Local external diff driver, fsmonitor, and local gpg.program all refused.
        for (key, val) in [
            ("diff.external", "/bin/true"),
            ("core.fsmonitor", "/bin/true"),
            ("gpg.program", "/bin/true"),
        ] {
            run_git(&fx.linked, &["config", "--local", key, val]);
            let resp = publish_with_hooks(
                &fx.state,
                &job,
                &PublishInput {
                    request_id: format!("req-{}", key.replace('.', "-")),
                    message: "should refuse repo tool".into(),
                    paths: vec!["shared.txt".into()],
                },
                &|| Ok(()),
                &hooks,
            );
            assert_eq!(resp.status, "refused", "{key}: {resp:?}");
            assert_eq!(fx.head(), head_before);
            run_git(&fx.linked, &["config", "--local", "--unset", key]);
        }
    }
}
