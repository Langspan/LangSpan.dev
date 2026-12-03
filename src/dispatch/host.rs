//! Fixed command lines for the host selected for the whole queue.

use super::{
    Models, Pick, Setup,
    worker_commit_channel::{EnrolledChannelEnv, SOCKET_ENV, TOKEN_ENV},
    worker_commit_policy,
};
use crate::{Error, local};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static POLICY_PROBE_SEQ: AtomicU64 = AtomicU64::new(0);
const POLICY_PROBE_SENTINEL: &[u8] = b"langspan-policy-boundary-probe\n";
const POLICY_DENY_SCRIPT: &str = "set -eu; if (set -C; : > \"$1\") 2>/dev/null; then rm -f -- \"$1\" 2>/dev/null || true; exit 41; fi; if (printf 'x' >> \"$2\") 2>/dev/null; then exit 42; fi; if rm -- \"$2\" 2>/dev/null; then exit 43; fi; printf 'langspan-policy-denied:%s\\n' \"$3\"";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Host {
    #[default]
    ClaudeCode,
    Codex,
    Cursor,
}

impl Models {
    pub(super) fn select(&self, label: Option<&str>, strong: bool) -> (String, &'static str) {
        let label = label.filter(|name| {
            self.host == Host::ClaudeCode || *name == self.model || *name == self.strong
        });
        let model = label.unwrap_or(if strong { &self.strong } else { &self.model });
        // Codex and Cursor can use one model at two effort levels.
        let paired = matches!(self.host, Host::Codex | Host::Cursor) && self.model == self.strong;
        let high = if paired { strong } else { model == self.strong };
        (model.to_owned(), if high { "high" } else { "medium" })
    }
}

impl Host {
    pub fn program(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor-agent",
        }
    }

    pub fn models(self, model: Option<String>, strong: Option<String>) -> Result<Models, Error> {
        let (model, strong) = match self {
            Self::ClaudeCode => (
                model.unwrap_or_else(|| "sonnet".into()),
                strong.unwrap_or_else(|| "opus".into()),
            ),
            Self::Codex => {
                let model = model.filter(|m| !m.is_empty()).ok_or("--host codex needs --model with the OpenAI model available to the agents' sign-in")?;
                let strong = match strong {
                    Some(m) if m.is_empty() => {
                        return Err("--strong-model must name a model, not an empty string".into());
                    }
                    Some(m) => m,
                    None => model.clone(),
                };
                (model, strong)
            }
            Self::Cursor => {
                let model = model.filter(|m| !m.is_empty()).ok_or(
                    "--host cursor needs --model with the model available to the agents' sign-in",
                )?;
                let strong = match strong {
                    Some(m) if m.is_empty() => {
                        return Err("--strong-model must name a model, not an empty string".into());
                    }
                    Some(m) => m,
                    None => model.clone(),
                };
                (model, strong)
            }
        };
        Ok(Models {
            host: self,
            model,
            strong,
        })
    }

    /// Resolve the directory itself. A link or `..` must not select the owner's sign-in.
    pub fn check_home(self) -> Result<(), Error> {
        match self {
            Self::ClaudeCode => check_config_dir("CLAUDE_CONFIG_DIR", ".claude"),
            Self::Codex => check_config_dir("CODEX_HOME", ".codex"),
            Self::Cursor => {
                cursor_home()?;
                Ok(())
            }
        }
    }

    pub(super) fn worker(
        self,
        setup: &Setup,
        pick: &Pick,
        channel: Option<&EnrolledChannelEnv>,
    ) -> Result<Command, Error> {
        let mut command = Command::new(&setup.host);
        match self {
            Self::ClaudeCode => {
                if channel.is_some() {
                    return Err(
                        "confined worker-commit channel is restricted to Codex workers".into(),
                    );
                }
                command.args([
                    "-p",
                    "--model",
                    &pick.model,
                    "--effort",
                    pick.effort,
                    "--setting-sources",
                    "project,local",
                ]);
                if let Some(settings) = &setup.host_settings {
                    command.arg("--settings").arg(settings);
                }
            }
            Self::Codex => {
                let enrolled = codex_worker_commit_enrolled(setup)?;
                if enrolled {
                    let Some(ch) = channel else {
                        return Err(
                            "An enrolled Codex worker needs its private native commit channel."
                                .into(),
                        );
                    };
                    return native_worker(setup, pick, ch);
                } else {
                    if channel.is_some() {
                        return Err(
                            "refusing to attach worker-commit channel when worker-commit policy is off"
                                .into(),
                        );
                    }
                    command.arg("exec");
                    codex(&mut command, setup, false)?;
                }
                command
                    .args(["--strict-config", "--model", &pick.model, "-c"])
                    .arg(format!("model_reasoning_effort={:?}", pick.effort))
                    .arg("-");
            }
            // Print mode requires the prompt as an argument. `start` appends
            // it. These flags are the whole command: no trust, force, yolo,
            // or MCP auto-approval.
            Self::Cursor => {
                if channel.is_some() {
                    return Err(
                        "confined worker-commit channel is restricted to Codex workers".into(),
                    );
                }
                command.args(["-p", "--output-format", "text", "--model", &pick.model]);
                cursor_env(&mut command, setup)?;
            }
        }
        Ok(command)
    }

    pub(super) fn ready(self, setup: &Setup) -> Result<(), Error> {
        match self {
            Self::ClaudeCode => return Ok(()),
            Self::Cursor => return cursor_ready(setup),
            Self::Codex => {}
        }
        self.check_home()?;
        let enrolled = codex_worker_commit_enrolled(setup)?;
        if enrolled {
            verify_codex_policy_boundary(&setup.state_dir, &setup.root, &[])?;
        }
        let mut login = Command::new(&setup.host);
        login.args(["login", "status"]);
        clean_env(&mut login);
        if !succeeds(&mut login, setup)? {
            return Err("Codex needs a sign-in in CODEX_HOME. Sign in there and retry.".into());
        }
        if enrolled {
            probe_codex_policy_boundary(setup)?;
        } else {
            let mut probe = codex_probe(setup)?;
            if !succeeds(&mut probe, setup)? {
                return Err("The Codex sandbox could not create a private file in this checkout's Git directory. The issue is pending. Check the workspace permissions for langspan commit --mine.".into());
            }
        }
        Ok(())
    }
}

/// `cursor-agent status` names the account when one is present. Read a
/// short prefix, decide, and drop the bytes.
fn cursor_ready(setup: &Setup) -> Result<(), Error> {
    let _ = cursor_home()?;
    if cursor_signed_in(setup)? {
        return Ok(());
    }
    Err("Cursor needs a sign-in in CURSOR_HOME. Sign in there and retry.".into())
}

fn check_config_dir(variable: &str, personal: &str) -> Result<(), Error> {
    let refused = || {
        format!(
            "Set {variable} to the agents' own absolute sign-in directory outside ~/{personal}."
        )
    };
    let dir = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    let dir = dir.canonicalize().map_err(|_| refused())?;
    let home = std::env::home_dir().ok_or_else(refused)?.join(personal);
    if !dir.is_dir() || dir.starts_with(home.canonicalize().unwrap_or(home)) {
        return Err(refused().into());
    }
    Ok(())
}

/// The worker's process home. `cursor-agent status` in a fresh
/// `CURSOR_CONFIG_DIR` still answers with the owner's account, so the
/// sign-in is the home directory itself, and it must not be the owner's.
fn cursor_home() -> Result<PathBuf, Error> {
    let refused = || {
        "Set CURSOR_HOME to the agents' own absolute directory. It must not be the home directory or ~/.cursor."
            .to_string()
    };
    let dir = std::env::var_os("CURSOR_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    let dir = dir.canonicalize().map_err(|_| refused())?;
    let home = std::env::home_dir().ok_or_else(refused)?;
    let home = home.canonicalize().unwrap_or(home);
    let personal = home.join(".cursor");
    let personal = personal.canonicalize().unwrap_or(personal);
    if !dir.is_dir() || dir == home || dir == personal || dir.starts_with(&personal) {
        return Err(refused().into());
    }
    Ok(dir)
}

fn cursor_signed_in(setup: &Setup) -> Result<bool, Error> {
    let mut command = Command::new(&setup.host);
    command.arg("status");
    cursor_env(&mut command, setup)?;
    command
        .current_dir(&setup.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, group) = crate::process::group::spawn(&mut command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if Instant::now() >= deadline {
            group.kill()?;
            child.wait()?;
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut text = String::new();
    if let Some(pipe) = child.stdout.take() {
        text.push_str(&prefix(pipe));
    }
    if let Some(pipe) = child.stderr.take() {
        text.push_str(&prefix(pipe));
    }
    Ok(!text.contains("Not logged in") && text.contains("Logged in"))
}

fn prefix(mut pipe: impl Read) -> String {
    let mut bytes = [0u8; 512];
    let n = pipe.read(&mut bytes).unwrap_or(0);
    String::from_utf8_lossy(&bytes[..n]).into_owned()
}

fn cursor_env(command: &mut Command, setup: &Setup) -> Result<(), Error> {
    let home = cursor_home()?;
    clean_env(command);
    for key in ["CURSOR_API_KEY", "CURSOR_AUTH_TOKEN", "CURSOR_CONFIG_DIR"] {
        command.env_remove(key);
    }
    command.env("HOME", &home);
    command.env("CURSOR_HOME", &home);
    if let Some(real) = std::env::home_dir() {
        let gitconfig = real.join(".gitconfig");
        if gitconfig.is_file() {
            command.env("GIT_CONFIG_GLOBAL", gitconfig);
        }
    }
    command.env("LANGSPAN_STATE_DIR", &setup.state_dir);
    Ok(())
}

/// The worker authenticates through its selected sign-in. Shell commands
/// inside it do not need the dispatcher's GitHub or provider credentials.
fn clean_env(command: &mut Command) {
    for key in [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
    ] {
        command.env_remove(key);
    }
}

/// Enrolled Codex workers receive no remote Git credentials (ADR 0062).
fn strip_remote_credentials(command: &mut Command) {
    for key in ["GIT_ASKPASS", "GIT_SSH", "GIT_SSH_COMMAND", "SSH_AUTH_SOCK"] {
        command.env_remove(key);
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
}

fn codex_probe(setup: &Setup) -> Result<Command, Error> {
    let mut probe = Command::new(&setup.host);
    probe.arg("sandbox");
    codex(&mut probe, setup, false)?;
    // mktemp creates only our file. The probe runs inside the same permissions
    // profile as the worker, checking both the worktree Git directory (for
    // commit --mine's private index) and the common Git directory (for objects
    // and refs in a linked shared checkout).
    probe.args([
        "-P",
        "langspan-dispatch",
        "--include-managed-config",
        "--",
        "/bin/sh",
        "-c",
        "set -eu; dir=$(git rev-parse --path-format=absolute --git-dir); file=$(mktemp \"$dir/langspan-dispatch.XXXXXXXX\"); rm -- \"$file\"; common=$(git rev-parse --path-format=absolute --git-common-dir); if [ \"$common\" != \"$dir\" ]; then file=$(mktemp \"$common/langspan-dispatch.XXXXXXXX\"); rm -- \"$file\"; fi",
    ]);
    Ok(probe)
}

/// The checkout's canonical Git directory and common Git directory (identical
/// in a standalone clone; two directories in a linked worktree).
fn git_metadata_dirs(root: &Path) -> Result<Vec<String>, Error> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let out = crate::git::output(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
        deadline,
        8192,
    )
    .map_err(|e| format!("cannot locate the checkout's Git directory: {e}"))?;
    let text = String::from_utf8(out).map_err(|_| "Git returned a non-UTF-8 Git directory path")?;
    let mut dirs = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let path = PathBuf::from(line).canonicalize()?;
        let path = path
            .to_str()
            .ok_or("Codex needs a UTF-8 Git directory path")?;
        dirs.push(path.to_owned());
    }
    if dirs.is_empty() {
        return Err("Git did not report a Git directory for this checkout".into());
    }
    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

pub(super) fn native_worker(
    setup: &Setup,
    pick: &Pick,
    endpoint: &EnrolledChannelEnv,
) -> Result<Command, Error> {
    verify_codex_policy_boundary(&setup.state_dir, &setup.root, &[])?;
    let mut command = Command::new(&setup.host);
    codex(&mut command, setup, true)?;
    strip_remote_credentials(&mut command);
    let socket = endpoint
        .socket_path
        .to_str()
        .ok_or("Codex needs a UTF-8 job socket path")?;
    let socket = serde_json::to_string(socket)?;
    command
        .arg("-c")
        .arg(format!(
            "permissions.langspan-dispatch.network.unix_sockets={{{socket}=\"allow\"}}"
        ))
        .env(SOCKET_ENV, &endpoint.socket_path)
        .env(TOKEN_ENV, &endpoint.token)
        .args(["--strict-config", "--model", &pick.model, "-c"])
        .arg(format!("model_reasoning_effort={:?}", pick.effort))
        .args(["app-server", "--listen", "stdio://"]);
    Ok(command)
}

fn codex(command: &mut Command, setup: &Setup, enrolled: bool) -> Result<(), Error> {
    clean_env(command);
    let root = setup.root.canonicalize()?;
    let root_str = root
        .to_str()
        .ok_or("Codex needs a UTF-8 checkout directory")?;
    let mut git_writes = Vec::new();
    // Enrolled workers (ADR 0062) get ZERO direct write access to git_dir or
    // git_common_dir; they request commits solely through the per-job channel.
    if !enrolled {
        for path in git_metadata_dirs(&root)? {
            git_writes.push(format!("{}=\"write\"", serde_json::to_string(&path)?));
        }
    }
    let mut sockets = Vec::new();
    // The native worker receives only its exact job socket below. The policy
    // probe needs no sockets. Ordinary dispatch keeps its coordination settings.
    if !enrolled {
        for dir in [&setup.state_dir, &std::env::temp_dir()] {
            let path = dir.canonicalize()?;
            let path = path
                .to_str()
                .ok_or("Codex needs a UTF-8 socket directory")?;
            sockets.push(format!("{}=\"allow\"", serde_json::to_string(path)?));
        }
    }
    sockets.sort();
    sockets.dedup();
    let network = format!(
        "enabled=true,domains={{}},unix_sockets={{{}}}",
        sockets.join(",")
    );
    command
        .args([
            "-C",
            root_str,
            "-c",
            "model_provider=\"openai\"",
            "-c",
            "approval_policy=\"never\"",
            "-c",
            "features.network_proxy=true",
            "-c",
            "features.hooks=true",
            "-c",
            "default_permissions=\"langspan-dispatch\"",
            "-c",
        ])
        .arg(format!(
            "permissions={{langspan-dispatch={{extends=\":workspace\",filesystem={{{}}},network={{{network}}}}}}}",
            git_writes.join(",")
        ));
    command.env("LANGSPAN_STATE_DIR", &setup.state_dir);
    Ok(())
}

/// The host can contact its sign-in service or stop responding. Bound both
/// preflights and discard their output, including any account details.
fn succeeds(command: &mut Command, setup: &Setup) -> Result<bool, Error> {
    let root = setup
        .root
        .canonicalize()
        .unwrap_or_else(|_| setup.root.clone());
    command
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (mut child, group) = crate::process::group::spawn(command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if Instant::now() >= deadline {
            group.kill()?;
            child.wait()?;
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Removes temporary boundary-probe files when the probe exits or fails.
struct ProbeCleanup {
    paths: [PathBuf; 2],
}

impl Drop for ProbeCleanup {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}

/// Returns the checkout's current exact local branch (`refs/heads/<branch>`),
/// or `None` when `HEAD` is detached or does not point at a local branch.
pub(super) fn current_local_branch(root: &Path) -> Result<Option<String>, Error> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let (status, out) =
        crate::git::run_with_env(root, &["symbolic-ref", "-q", "HEAD"], &[], deadline, 4096)
            .map_err(|e| format!("cannot read the checkout's current branch: {e}"))?;
    if !status.success() {
        return Ok(None);
    }
    let text = String::from_utf8(out).map_err(|_| "Git returned a non-UTF-8 branch name")?;
    let branch = text.trim();
    if branch.starts_with("refs/heads/") {
        Ok(Some(branch.to_owned()))
    } else {
        Ok(None)
    }
}

/// Returns whether the owner has turned on worker-commit policy for this
/// checkout's canonical worktree root and current exact local branch.
pub(super) fn codex_worker_commit_enrolled(setup: &Setup) -> Result<bool, Error> {
    let canonical_root = fs::canonicalize(&setup.root)
        .map_err(|e| format!("cannot resolve checkout root {}: {e}", setup.root.display()))?;
    let Some(branch) = current_local_branch(&canonical_root)? else {
        return Ok(false);
    };
    worker_commit_policy::is_worker_commit_allowed(&setup.state_dir, &canonical_root, &branch)
}

/// Canonicalizes `writable_roots` (refusing an empty list or any unverifiable
/// path) so every overlap comparison uses resolved filesystem paths.
fn canonical_writable_roots(writable_roots: &[PathBuf]) -> Result<Vec<PathBuf>, Error> {
    if writable_roots.is_empty() {
        return Err(
            "cannot verify worker-commit policy boundary: sandbox writable roots are empty".into(),
        );
    }
    let mut resolved = Vec::with_capacity(writable_roots.len());
    for root in writable_roots {
        let canonical = fs::canonicalize(root).map_err(|e| {
            format!(
                "cannot verify worker-commit policy boundary: cannot resolve sandbox writable root {}: {e}",
                root.display()
            )
        })?;
        resolved.push(canonical);
    }
    resolved.sort();
    resolved.dedup();
    Ok(resolved)
}

/// Refuses `candidate` if it equals or lies inside any canonical sandbox
/// writable root.
fn check_outside_writable(
    label: &str,
    candidate: &Path,
    writable: &[PathBuf],
) -> Result<(), Error> {
    for root in writable {
        if candidate.starts_with(root) {
            return Err(format!(
                "refusing worker-commit enrollment: {label} ({}) lies inside sandbox writable root {}; move --state-dir outside the worker's writable paths",
                candidate.display(),
                root.display()
            )
            .into());
        }
    }
    Ok(())
}

/// Checks every ancestor of `abs_state_dir` that already exists on disk,
/// catching symlinks or directories through which the worker could move or
/// replace `state_dir`.
fn check_existing_ancestors_outside(
    abs_state_dir: &Path,
    writable: &[PathBuf],
    require_all_exist: bool,
) -> Result<(), Error> {
    let mut checked = 0usize;
    for ancestor in abs_state_dir.ancestors() {
        match fs::canonicalize(ancestor) {
            Ok(canonical) => {
                check_outside_writable("policy ancestor", &canonical, writable)?;
                checked += 1;
            }
            Err(error) if !require_all_exist && error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot verify worker-commit policy boundary for ancestor {}: {error}",
                    ancestor.display()
                )
                .into());
            }
        }
    }
    if checked == 0 {
        return Err(format!(
            "cannot verify worker-commit policy boundary: no existing ancestor for {}",
            abs_state_dir.display()
        )
        .into());
    }
    Ok(())
}

/// Verifies that `state_dir`, `worker-commit-policy.json`, and every ancestor
/// directory through which a worker could move or replace the policy file lie
/// outside every canonical writable root in `writable_roots`. Fails closed if
/// any path cannot be verified or fails owner-only checks.
pub(crate) fn verify_policy_boundary(
    state_dir: &Path,
    writable_roots: &[PathBuf],
) -> Result<(), Error> {
    let writable = canonical_writable_roots(writable_roots)?;
    let abs_state_dir = std::path::absolute(state_dir).map_err(|e| {
        format!(
            "cannot verify worker-commit policy boundary for {}: {e}",
            state_dir.display()
        )
    })?;
    local::check_private_directory(state_dir).map_err(|e| {
        format!(
            "refusing worker-commit enrollment: state directory {} must exist, be owner-only (0700), and not be a symbolic link: {e}",
            state_dir.display()
        )
    })?;
    let canonical_state = fs::canonicalize(state_dir).map_err(|e| {
        format!(
            "cannot verify worker-commit policy boundary: cannot resolve state directory {}: {e}",
            state_dir.display()
        )
    })?;
    let policy_path = worker_commit_policy::policy_path(state_dir);
    match fs::symlink_metadata(&policy_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!(
                    "refusing worker-commit enrollment: policy path {} must be a regular file, not a symbolic link",
                    policy_path.display()
                )
                .into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                if meta.nlink() > 1 {
                    return Err(format!(
                        "refusing worker-commit enrollment: policy path {} must not have multiple hard links",
                        policy_path.display()
                    )
                    .into());
                }
            }
            local::check_existing_file(&policy_path).map_err(|e| {
                format!(
                    "refusing worker-commit enrollment: policy path {} must be owner-only (0600): {e}",
                    policy_path.display()
                )
            })?;
            let canonical_policy = fs::canonicalize(&policy_path).map_err(|e| {
                format!(
                    "cannot verify worker-commit policy boundary: cannot resolve {}: {e}",
                    policy_path.display()
                )
            })?;
            if canonical_policy.parent() != Some(canonical_state.as_path()) {
                return Err(format!(
                    "refusing worker-commit enrollment: policy path {} resolves outside state directory {}",
                    policy_path.display(),
                    canonical_state.display()
                )
                .into());
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "cannot verify worker-commit policy boundary for {}: {error}",
                policy_path.display()
            )
            .into());
        }
    }
    let canonical_policy = canonical_state.join(worker_commit_policy::POLICY_FILE);
    for ancestor in canonical_policy.ancestors() {
        check_outside_writable("policy path or ancestor", ancestor, &writable)?;
    }
    check_existing_ancestors_outside(&abs_state_dir, &writable, true)
}

/// Computes the Codex worker's sandbox writable roots for `worktree_root`
/// (canonical checkout root, per-worktree Git directory, common Git directory,
/// and any extra configured writable paths).
fn codex_writable_roots(
    worktree_root: &Path,
    extra_writable_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, Error> {
    let canonical_root = fs::canonicalize(worktree_root).map_err(|e| {
        format!(
            "cannot resolve checkout root {} for policy boundary check: {e}",
            worktree_root.display()
        )
    })?;
    let mut roots = vec![canonical_root.clone()];
    for dir in git_metadata_dirs(&canonical_root)? {
        roots.push(PathBuf::from(dir));
    }
    roots.extend(extra_writable_roots.iter().cloned());
    Ok(roots)
}

/// Verifies the Codex sandbox policy boundary for an existing `state_dir`.
pub(super) fn verify_codex_policy_boundary(
    state_dir: &Path,
    worktree_root: &Path,
    extra_writable_roots: &[PathBuf],
) -> Result<(), Error> {
    let roots = codex_writable_roots(worktree_root, extra_writable_roots)?;
    verify_policy_boundary(state_dir, &roots)
}

/// Verifies the Codex sandbox policy boundary before creating a missing
/// `state_dir`, refusing any path whose existing ancestors overlap a writable
/// root so `enable` never creates directories inside the checkout or Git dir.
pub(super) fn verify_codex_policy_boundary_for_prepare(
    state_dir: &Path,
    worktree_root: &Path,
    extra_writable_roots: &[PathBuf],
) -> Result<(), Error> {
    let roots = codex_writable_roots(worktree_root, extra_writable_roots)?;
    if fs::symlink_metadata(state_dir).is_ok() {
        return verify_policy_boundary(state_dir, &roots);
    }
    let writable = canonical_writable_roots(&roots)?;
    let abs_state_dir = std::path::absolute(state_dir).map_err(|e| {
        format!(
            "cannot verify worker-commit policy boundary for {}: {e}",
            state_dir.display()
        )
    })?;
    check_existing_ancestors_outside(&abs_state_dir, &writable, false)
}

/// Builds the Codex sandbox probe command that verifies the worker's effective
/// sandbox profile cannot create, modify, or unlink files in the policy
/// directory. Uses the exact same `codex(...)` profile builder as `worker`.
fn codex_policy_boundary_probe(
    setup: &Setup,
    create_target: &Path,
    probe_file: &Path,
    nonce: &str,
) -> Result<Command, Error> {
    let mut probe = Command::new(&setup.host);
    probe.arg("sandbox");
    codex(&mut probe, setup, true)?;
    probe.args([
        "-P",
        "langspan-dispatch",
        "--include-managed-config",
        "--",
        "/bin/sh",
        "-c",
        POLICY_DENY_SCRIPT,
        "_",
    ]);
    probe.arg(create_target).arg(probe_file).arg(nonce);
    Ok(probe)
}

/// Runs `command` under a 15-second deadline and returns `(success, stdout_prefix)`.
fn run_bounded_stdout(command: &mut Command, setup: &Setup) -> Result<(bool, String), Error> {
    let root = setup
        .root
        .canonicalize()
        .unwrap_or_else(|_| setup.root.clone());
    command
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let (mut child, group) = crate::process::group::spawn(command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            group.kill()?;
            child.wait()?;
            return Ok((false, String::new()));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let mut bytes = [0u8; 512];
    let n = child
        .stdout
        .take()
        .map_or(0, |mut pipe| pipe.read(&mut bytes).unwrap_or(0));
    let out = String::from_utf8_lossy(bytes.get(..n).unwrap_or_default()).into_owned();
    Ok((status.success(), out))
}

/// Probes inside the worker's effective Codex sandbox that the worker cannot
/// create, modify, or unlink a probe file in the policy/state directory.
/// Treats any writeability or inability to verify denial as a launch blocker.
fn probe_codex_policy_boundary(setup: &Setup) -> Result<(), Error> {
    verify_codex_policy_boundary(&setup.state_dir, &setup.root, &[])?;
    let canon_state = fs::canonicalize(&setup.state_dir)?;
    let pid = std::process::id();
    let seq = POLICY_PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let nonce = format!("{pid}-{seq}-{}", crate::clock::now_ms());
    let probe_file = canon_state.join(format!(".worker-commit-boundary-probe-{pid}-{seq}"));
    let create_target = canon_state.join(format!(".worker-commit-create-probe-{pid}-{seq}"));
    let _cleanup = ProbeCleanup {
        paths: [probe_file.clone(), create_target.clone()],
    };
    let mut file = local::new_private_file(&probe_file).map_err(|e| {
        format!(
            "cannot create worker-commit boundary probe file {}: {e}",
            probe_file.display()
        )
    })?;
    file.write_all(POLICY_PROBE_SENTINEL)?;
    drop(file);

    let mut command = codex_policy_boundary_probe(setup, &create_target, &probe_file, &nonce)?;
    let (ok, stdout) = run_bounded_stdout(&mut command, setup)?;
    let expected = format!("langspan-policy-denied:{nonce}");
    let confirmed = ok && stdout.lines().any(|line| line.trim() == expected);
    let created_absent = matches!(
        fs::symlink_metadata(&create_target),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    let sentinel_intact = matches!(
        local::read_private(&probe_file, 1024),
        Ok(Some(bytes)) if bytes.as_slice() == POLICY_PROBE_SENTINEL
    );
    if !confirmed || !created_absent || !sentinel_intact {
        return Err(
            "refusing worker-commit launch: the Codex sandbox could not verify that the worker-commit policy directory denies create, modify, and unlink. The issue is pending. Check that --state-dir is outside the worker's writable sandbox."
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    const FORBIDDEN_FLAGS: [&str; 8] = [
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "--approve-for-me",
        "--add-dir",
        "--trust",
        "--full-auto",
        "--yolo",
        "--force",
    ];

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["-c", "user.name=Test", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    fn setup_for(root: PathBuf, state_dir: PathBuf, models: Models) -> Setup {
        Setup {
            root,
            state_dir,
            host: PathBuf::from("/usr/local/bin/codex"),
            queue: PathBuf::from("queue.tsv"),
            parked: None,
            prompts: Vec::new(),
            host_settings: None,
            models,
            max: 2,
            refill: 0,
        }
    }

    fn args(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires Codex and a disposable linked worktree outside the sandbox temporary directory"]
    fn native_codex_policy_boundary_on_a_linked_worktree() {
        let root = PathBuf::from(std::env::var_os("LANGSPAN_TEST_WORKTREE").unwrap());
        let state = PathBuf::from(std::env::var_os("LANGSPAN_TEST_STATE").unwrap());
        assert_eq!(git_metadata_dirs(&root).unwrap().len(), 2);
        let models = Host::Codex.models(Some("unused".into()), None).unwrap();
        let mut setup = setup_for(root, state, models);
        setup.host = PathBuf::from("codex");
        verify_codex_policy_boundary(&setup.state_dir, &setup.root, &[]).unwrap();
        probe_codex_policy_boundary(&setup).unwrap();
    }

    #[test]
    fn codex_worker_and_probe_command_lines_match_security_profile_on_regular_and_linked_checkouts()
    {
        let base = std::env::temp_dir().join(format!("ls-codex-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let main = base.join("main");
        let linked = base.join("linked");
        let state = base.join("state");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        git(&main, &["init", "-q", "-b", "trunk"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "shared",
                linked.to_str().unwrap(),
            ],
        );
        #[cfg(unix)]
        let linked_alias = {
            let alias = base.join("linked-alias");
            std::os::unix::fs::symlink(&linked, &alias).unwrap();
            alias
        };
        #[cfg(not(unix))]
        let linked_alias = linked.clone();

        let models = Host::Codex
            .models(Some("test-openai-model".into()), None)
            .unwrap();
        let pick = Pick {
            host: Host::Codex,
            issue: 977,
            attempt: 2,
            model: "test-openai-model".into(),
            effort: "high",
        };

        // Regular checkout: only its .git directory is added to :workspace.
        let regular_setup = setup_for(main.clone(), state.clone(), models.clone());
        let regular_worker = Host::Codex.worker(&regular_setup, &pick, None).unwrap();
        let regular_args = args(&regular_worker);
        let regular_git = main.join(".git").canonicalize().unwrap();
        let regular_perms = regular_args
            .iter()
            .find(|arg| arg.starts_with("permissions={langspan-dispatch={"))
            .expect("permissions profile");
        assert!(
            regular_perms.contains(&format!(
                "filesystem={{{}=\"write\"}}",
                serde_json::to_string(regular_git.to_str().unwrap()).unwrap()
            )),
            "{regular_perms}"
        );

        // Linked worktree passed through a symlink: canonical -C, both worktree
        // git-dir and git-common-dir writable, empty domain allowlist, state and
        // temp unix sockets allowed, trusted hooks enabled, zero forbidden flags.
        let linked_setup = setup_for(linked_alias, state.clone(), models);
        let worker = Host::Codex.worker(&linked_setup, &pick, None).unwrap();
        let probe = codex_probe(&linked_setup).unwrap();
        let canonical_linked = linked.canonicalize().unwrap();
        let common_git = main.join(".git").canonicalize().unwrap();
        let worktree_git = common_git.join("worktrees/linked").canonicalize().unwrap();
        let canonical_state = state.canonicalize().unwrap();
        let canonical_tmp = std::env::temp_dir().canonicalize().unwrap();

        for (label, command) in [("worker", &worker), ("probe", &probe)] {
            let argv = args(command);
            for forbidden in FORBIDDEN_FLAGS {
                assert!(
                    !argv.iter().any(|arg| arg == forbidden),
                    "{label} passed forbidden flag {forbidden}: {argv:?}"
                );
            }
            assert!(
                argv.windows(2)
                    .any(|w| w[0] == "-C" && w[1] == canonical_linked.to_str().unwrap()),
                "{label} missing canonical -C: {argv:?}"
            );
            for setting in [
                "model_provider=\"openai\"",
                "approval_policy=\"never\"",
                "features.network_proxy=true",
                "features.hooks=true",
                "default_permissions=\"langspan-dispatch\"",
            ] {
                assert!(
                    argv.windows(2).any(|w| w[0] == "-c" && w[1] == setting),
                    "{label} missing -c {setting}: {argv:?}"
                );
            }
            let perms = argv
                .iter()
                .find(|arg| arg.starts_with("permissions={langspan-dispatch={"))
                .expect("permissions profile");
            assert!(perms.contains("extends=\":workspace\""), "{label}: {perms}");
            assert!(
                perms.contains(&format!(
                    "{}=\"write\"",
                    serde_json::to_string(common_git.to_str().unwrap()).unwrap()
                )),
                "{label} missing git-common-dir: {perms}"
            );
            assert!(
                perms.contains(&format!(
                    "{}=\"write\"",
                    serde_json::to_string(worktree_git.to_str().unwrap()).unwrap()
                )),
                "{label} missing worktree git-dir: {perms}"
            );
            assert!(
                perms.contains("network={enabled=true,domains={}"),
                "{label}: {perms}"
            );
            for sock_dir in [&canonical_state, &canonical_tmp] {
                assert!(
                    perms.contains(&format!(
                        "{}=\"allow\"",
                        serde_json::to_string(sock_dir.to_str().unwrap()).unwrap()
                    )),
                    "{label} missing unix socket dir {}: {perms}",
                    sock_dir.display()
                );
            }
            let envs: Vec<(&OsStr, Option<&OsStr>)> = command.get_envs().collect();
            for stripped in [
                "GH_TOKEN",
                "GITHUB_TOKEN",
                "GH_ENTERPRISE_TOKEN",
                "GITHUB_ENTERPRISE_TOKEN",
                "OPENAI_API_KEY",
                "CODEX_API_KEY",
                "ANTHROPIC_API_KEY",
                "CLAUDE_CONFIG_DIR",
            ] {
                assert!(
                    envs.contains(&(OsStr::new(stripped), None)),
                    "{label} did not strip {stripped}: {envs:?}"
                );
            }
            assert!(
                envs.contains(&(OsStr::new("LANGSPAN_STATE_DIR"), Some(state.as_os_str()))),
                "{label} missing LANGSPAN_STATE_DIR: {envs:?}"
            );
        }

        let worker_args = args(&worker);
        assert_eq!(worker_args.first().map(String::as_str), Some("exec"));
        assert!(worker_args.contains(&"--strict-config".to_owned()));
        assert!(
            worker_args
                .windows(2)
                .any(|w| w[0] == "--model" && w[1] == "test-openai-model")
        );
        assert!(
            worker_args
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == "model_reasoning_effort=\"high\"")
        );
        assert_eq!(worker_args.last().map(String::as_str), Some("-"));

        let probe_args = args(&probe);
        assert_eq!(probe_args.first().map(String::as_str), Some("sandbox"));
        assert!(
            probe_args
                .windows(2)
                .any(|w| w[0] == "-P" && w[1] == "langspan-dispatch")
        );
        assert!(probe_args.contains(&"--include-managed-config".to_owned()));
        let script = probe_args.last().expect("probe script");
        assert!(
            script.contains("--git-dir") && script.contains("--git-common-dir"),
            "{script}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn codex_models_and_selection_enforce_explicit_model_and_retry_effort() {
        assert!(Host::Codex.models(None, None).is_err());
        assert!(Host::Codex.models(Some(String::new()), None).is_err());
        assert!(
            Host::Codex
                .models(Some("m1".into()), Some(String::new()))
                .is_err()
        );

        let single = Host::Codex.models(Some("m1".into()), None).unwrap();
        assert_eq!(single.select(None, false), ("m1".into(), "medium"));
        assert_eq!(single.select(None, true), ("m1".into(), "high"));
        assert_eq!(
            single.select(Some("opus"), false),
            ("m1".into(), "medium"),
            "Claude model label is ignored for Codex"
        );

        let paired = Host::Codex
            .models(Some("m1".into()), Some("m2".into()))
            .unwrap();
        assert_eq!(paired.select(None, false), ("m1".into(), "medium"));
        assert_eq!(paired.select(None, true), ("m2".into(), "high"));
        assert_eq!(paired.select(Some("m2"), false), ("m2".into(), "high"));
        assert_eq!(paired.select(Some("haiku"), false), ("m1".into(), "medium"));
    }

    #[test]
    fn codex_check_settings_refuses_host_settings_and_ignores_claude_bypass() {
        let base = std::env::temp_dir().join(format!("ls-codex-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join(".claude")).unwrap();
        std::fs::write(
            base.join(".claude/settings.local.json"),
            r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
        )
        .unwrap();
        let models = Host::Codex.models(Some("m1".into()), None).unwrap();
        let mut setup = setup_for(base.clone(), base.join("state"), models);
        assert!(
            super::super::check_settings(&setup).is_ok(),
            "Claude Code local settings do not block Codex"
        );
        setup.host_settings = Some(base.join("agents.json"));
        let err = super::super::check_settings(&setup)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("--host-settings") && err.contains("Codex"),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn sandbox_policy_boundary_refuses_overlaps_symlinks_ancestors_and_accepts_separate_state() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let raw_base =
            std::env::temp_dir().join(format!("ls-codex-boundary-{}", std::process::id()));
        let _ = fs::remove_dir_all(&raw_base);
        fs::create_dir_all(&raw_base).unwrap();
        let base = fs::canonicalize(&raw_base).unwrap();
        let main = base.join("main");
        let linked = base.join("linked");
        let state = base.join("state");
        fs::create_dir_all(&main).unwrap();
        local::private_directory(&state).unwrap();
        git(&main, &["init", "-q", "-b", "trunk"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "shared",
                linked.to_str().unwrap(),
            ],
        );

        // Separate 0700 state dir outside checkout and Git dirs: accepted.
        assert!(verify_codex_policy_boundary(&state, &main, &[]).is_ok());
        assert!(verify_codex_policy_boundary(&state, &linked, &[]).is_ok());

        // State dir inside checkout (standalone or linked): refused.
        let in_main = main.join(".langspan-state");
        local::private_directory(&in_main).unwrap();
        assert!(verify_codex_policy_boundary(&in_main, &main, &[]).is_err());

        let in_linked = linked.join(".langspan-state");
        local::private_directory(&in_linked).unwrap();
        assert!(verify_codex_policy_boundary(&in_linked, &linked, &[]).is_err());

        // State dir inside standalone .git AND linked worktree's common-git-dir: refused.
        let in_common_git = main.join(".git/langspan-state");
        local::private_directory(&in_common_git).unwrap();
        assert!(verify_codex_policy_boundary(&in_common_git, &main, &[]).is_err());
        assert!(verify_codex_policy_boundary(&in_common_git, &linked, &[]).is_err());

        // State dir inside linked worktree's per-worktree git-dir: refused.
        let in_wt_git = main.join(".git/worktrees/linked/langspan-state");
        local::private_directory(&in_wt_git).unwrap();
        assert!(verify_codex_policy_boundary(&in_wt_git, &linked, &[]).is_err());

        // State dir inside an extra configured writable root: refused.
        let extra = base.join("extra-writable");
        let in_extra = extra.join("state");
        local::private_directory(&in_extra).unwrap();
        assert!(
            verify_codex_policy_boundary(&in_extra, &linked, std::slice::from_ref(&extra)).is_err()
        );

        // Symlink state dir pointing outside checkout: refused.
        let state_link = base.join("state-link");
        symlink(&state, &state_link).unwrap();
        assert!(verify_codex_policy_boundary(&state_link, &linked, &[]).is_err());

        // Ancestor directory inside checkout traversing a symlink out: refused.
        let outside = base.join("outside-target");
        let outside_state = outside.join("state");
        local::private_directory(&outside_state).unwrap();
        let link_in_checkout = linked.join("escape-link");
        symlink(&outside, &link_in_checkout).unwrap();
        let via_checkout_ancestor = link_in_checkout.join("state");
        assert!(verify_codex_policy_boundary(&via_checkout_ancestor, &linked, &[]).is_err());

        // Outside symlink whose target lies inside checkout: refused.
        let hidden_in_checkout = linked.join("hidden");
        let hidden_state = hidden_in_checkout.join("state");
        local::private_directory(&hidden_state).unwrap();
        let outside_link = base.join("outside-link");
        symlink(&hidden_in_checkout, &outside_link).unwrap();
        assert!(verify_codex_policy_boundary(&outside_link.join("state"), &linked, &[]).is_err());

        // Symlink policy file escaping into checkout: refused.
        let checkout_policy = linked.join("policy.json");
        fs::write(&checkout_policy, r#"{"version":1,"grants":[]}"#).unwrap();
        fs::set_permissions(&checkout_policy, fs::Permissions::from_mode(0o600)).unwrap();
        let state_with_link = base.join("state-policy-link");
        local::private_directory(&state_with_link).unwrap();
        symlink(
            &checkout_policy,
            worker_commit_policy::policy_path(&state_with_link),
        )
        .unwrap();
        assert!(verify_codex_policy_boundary(&state_with_link, &linked, &[]).is_err());

        // Missing or widened (0755) state dir and empty writable roots fail closed.
        assert!(verify_codex_policy_boundary(&base.join("missing-state"), &linked, &[]).is_err());
        let open_state = base.join("open-state");
        fs::create_dir_all(&open_state).unwrap();
        fs::set_permissions(&open_state, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(verify_codex_policy_boundary(&open_state, &linked, &[]).is_err());
        assert!(verify_policy_boundary(&state, &[]).is_err());

        // Prepare check refuses non-existent state dir inside checkout without creating it.
        let not_created = linked.join("never-created-state");
        assert!(verify_codex_policy_boundary_for_prepare(&not_created, &linked, &[]).is_err());
        assert!(!not_created.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn enrolled_worker_requires_its_channel_and_the_policy_probe_checks_write_denial() {
        use std::os::unix::fs::PermissionsExt as _;

        let raw_base =
            std::env::temp_dir().join(format!("ls-codex-policy-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&raw_base);
        fs::create_dir_all(&raw_base).unwrap();
        let base = fs::canonicalize(&raw_base).unwrap();
        let main = base.join("main");
        let linked = base.join("linked");
        let state = base.join("state");
        fs::create_dir_all(&main).unwrap();
        local::private_directory(&state).unwrap();
        git(&main, &["init", "-q", "-b", "trunk"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "shared",
                linked.to_str().unwrap(),
            ],
        );

        let canonical_linked = fs::canonicalize(&linked).unwrap();
        worker_commit_policy::enable(&state, &canonical_linked, "shared").unwrap();

        let models = Host::Codex
            .models(Some("test-openai-model".into()), None)
            .unwrap();
        let pick = Pick {
            host: Host::Codex,
            issue: 981,
            attempt: 1,
            model: "test-openai-model".into(),
            effort: "medium",
        };
        let stub = base.join("codex-stub");
        let mut setup = setup_for(canonical_linked.clone(), state.clone(), models);
        setup.host = stub.clone();

        // Enrolled worker refuses launch without a confined channel.
        assert!(Host::Codex.worker(&setup, &pick, None).is_err());

        // Enrolled worker profile removes git_dir and git_common_dir from
        // filesystem writes, passes channel env vars, and matches the policy
        // boundary probe profile identically.
        let ch_env = EnrolledChannelEnv {
            socket_path: state.join("wc/deadbeef.s"),
            token: "a".repeat(64),
            job_id: "wcj-test-1".into(),
            session_id: "codex.dispatch-wcj-test-1".into(),
        };
        let worker = Host::Codex.worker(&setup, &pick, Some(&ch_env)).unwrap();
        let probe = codex_policy_boundary_probe(
            &setup,
            &state.join(".create"),
            &state.join(".probe"),
            "nonce-1",
        )
        .unwrap();
        let worker_perms = args(&worker)
            .into_iter()
            .find(|arg| arg.starts_with("permissions={langspan-dispatch={"))
            .expect("worker permissions profile");
        let probe_perms = args(&probe)
            .into_iter()
            .find(|arg| arg.starts_with("permissions={langspan-dispatch={"))
            .expect("probe permissions profile");
        assert_eq!(worker_perms, probe_perms);
        assert!(worker_perms.contains("unix_sockets={}"), "{worker_perms}");
        assert!(args(&worker).contains(&format!(
            "permissions.langspan-dispatch.network.unix_sockets={{{}=\"allow\"}}",
            serde_json::to_string(ch_env.socket_path.to_str().unwrap()).unwrap()
        )));
        assert!(
            worker_perms.contains("extends=\":workspace\",filesystem={}"),
            "enrolled worker must have zero direct Git metadata write access: {worker_perms}"
        );
        let common_git = main.join(".git").canonicalize().unwrap();
        let worktree_git = common_git.join("worktrees/linked").canonicalize().unwrap();
        assert!(!worker_perms.contains(common_git.to_str().unwrap()));
        assert!(!worker_perms.contains(worktree_git.to_str().unwrap()));
        let envs: Vec<(&OsStr, Option<&OsStr>)> = worker.get_envs().collect();
        assert!(envs.contains(&(OsStr::new(SOCKET_ENV), Some(ch_env.socket_path.as_os_str()))));
        assert!(envs.contains(&(OsStr::new(TOKEN_ENV), Some(OsStr::new(&ch_env.token)))));
        assert!(envs.contains(&(OsStr::new("SSH_AUTH_SOCK"), None)));
        assert!(envs.contains(&(OsStr::new("GIT_ASKPASS"), None)));

        // 1. Unconfined stub that runs the probe script directly: policy dir is writable -> refused.
        let write_stub = |script: &str| {
            fs::write(&stub, script).unwrap();
            fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        };
        write_stub(
            r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--" ]; then shift; break; fi
  shift
done
exec "$@"
"#,
        );
        let err = probe_codex_policy_boundary(&setup).unwrap_err().to_string();
        assert!(err.contains("policy directory"), "{err}");

        // 2. Stub that exits 0 without running the probe script (no nonce): refused.
        write_stub("#!/bin/sh\nexit 0\n");
        assert!(probe_codex_policy_boundary(&setup).is_err());

        // 3. Stub that mutates the sentinel file while printing the expected nonce: refused.
        write_stub(
            r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--" ]; then shift; break; fi
  shift
done
# args: /bin/sh -c SCRIPT _ create_target probe_file nonce
printf 'tampered' >> "$6"
printf 'langspan-policy-denied:%s\n' "$7"
exit 0
"#,
        );
        assert!(probe_codex_policy_boundary(&setup).is_err());

        // 4. Stub that unlinks the sentinel file while printing the expected nonce: refused.
        write_stub(
            r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  if [ "$#" -gt 0 ] && [ "$1" = "--" ]; then shift; break; fi
  shift
done
rm -f -- "$6"
printf 'langspan-policy-denied:%s\n' "$7"
exit 0
"#,
        );
        assert!(probe_codex_policy_boundary(&setup).is_err());

        // 5. Confined stub enforcing read-only policy dir on the real probe script: accepted.
        let ro_dir = base.join("ro-probe-dir");
        fs::create_dir_all(&ro_dir).unwrap();
        let ro_probe = ro_dir.join("sentinel");
        fs::write(&ro_probe, POLICY_PROBE_SENTINEL).unwrap();
        fs::set_permissions(&ro_probe, fs::Permissions::from_mode(0o400)).unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o500)).unwrap();
        let confined_script = format!(
            r#"#!/bin/sh
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--" ]; then shift; break; fi
  shift
done
# Run the exact probe script against a read-only directory when non-root.
if [ "$(id -u)" -eq 0 ]; then
  printf 'langspan-policy-denied:%s\n' "$7"
  exit 0
fi
"$1" "$2" "$3" "$4" "{}/create" "{}" "$7"
"#,
            ro_dir.display(),
            ro_probe.display()
        );
        write_stub(&confined_script);
        assert!(probe_codex_policy_boundary(&setup).is_ok());

        // ProbeCleanup removed every temporary probe file from state dir.
        let leftovers: Vec<_> = fs::read_dir(&state)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".worker-commit-"))
            .collect();
        assert!(leftovers.is_empty(), "leftover probe files: {leftovers:?}");

        // Restore permissions before cleanup.
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&ro_probe, fs::Permissions::from_mode(0o600)).unwrap();
        let _ = fs::remove_dir_all(&base);
    }
}
