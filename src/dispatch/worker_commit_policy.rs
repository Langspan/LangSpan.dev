//! Owner-only, default-off per-worktree and per-branch worker-commit policy
//! store (ADR 0062, issue #981).
//!
//! Grants live in `STATE_DIR/worker-commit-policy.json` (`0600`, atomically
//! replaced through `crate::fs::local::replace_private`). Every check re-reads
//! the file from disk without caching so revoking a grant takes effect at once.

use crate::{Error, fs::local};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

/// File name inside `STATE_DIR` that stores owner worker-commit grants.
pub(super) const POLICY_FILE: &str = "worker-commit-policy.json";
const POLICY_VERSION: u32 = 1;
const POLICY_LIMIT: u64 = 64 << 10;
const MAX_GRANTS: usize = 256;
const MAX_BRANCH_BYTES: usize = 255;

/// Special or symbolic Git ref names that never name a local work branch.
const FORBIDDEN_REFS: [&str; 9] = [
    "HEAD",
    "FETCH_HEAD",
    "ORIG_HEAD",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REBASE_HEAD",
    "BISECT_HEAD",
    "AUTO_MERGE",
    "@",
];

/// One owner grant for an exact canonical worktree root and exact local branch
/// (`refs/heads/<branch>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkerCommitGrant {
    pub(super) worktree_root: String,
    pub(super) branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyFile {
    version: u32,
    grants: Vec<WorkerCommitGrant>,
}

impl PolicyFile {
    fn empty() -> Self {
        Self {
            version: POLICY_VERSION,
            grants: Vec::new(),
        }
    }
}

/// Returns the path to the worker-commit policy file inside `state_dir`.
pub(super) fn policy_path(state_dir: &Path) -> PathBuf {
    state_dir.join(POLICY_FILE)
}

/// Validates and normalizes `branch` into an exact local branch ref
/// (`refs/heads/<branch>`). Rejects detached `HEAD`, symbolic/special refs,
/// non-local refs (`refs/remotes/...`, `refs/tags/...`), option-like names,
/// and invalid Git ref names.
pub(super) fn normalize_local_branch(branch: &str) -> Result<String, Error> {
    if branch.is_empty() {
        return Err("branch name is required; pass an exact local branch name".into());
    }
    if branch.len() > MAX_BRANCH_BYTES {
        return Err(format!("branch name exceeds {MAX_BRANCH_BYTES} bytes").into());
    }
    let short = if let Some(rest) = branch.strip_prefix("refs/heads/") {
        rest
    } else if branch.starts_with("refs/") {
        return Err(format!(
            "branch {branch:?} is not a local branch; pass a branch under refs/heads/<branch>"
        )
        .into());
    } else {
        branch
    };
    if short.is_empty() || FORBIDDEN_REFS.contains(&short) {
        return Err(format!(
            "branch {branch:?} is not a local branch; pass an exact local branch name, not HEAD or a symbolic ref"
        )
        .into());
    }
    if short.starts_with('-') {
        return Err(format!("branch {branch:?} must not begin with '-'").into());
    }
    if short.starts_with('/')
        || short.ends_with('/')
        || short.starts_with('.')
        || short.ends_with('.')
        || short.contains("..")
        || short.contains("//")
        || short.contains("@{")
    {
        return Err(format!("branch {branch:?} is not a valid local branch name").into());
    }
    for byte in short.bytes() {
        if byte <= 0x1f
            || byte == 0x7f
            || matches!(byte, b' ' | b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        {
            return Err(format!(
                "branch {branch:?} contains a character invalid in a Git branch name"
            )
            .into());
        }
    }
    for segment in short.split('/') {
        if segment.is_empty()
            || segment.starts_with('.')
            || segment.ends_with('.')
            || segment.ends_with(".lock")
        {
            return Err(format!("branch {branch:?} is not a valid local branch name").into());
        }
    }
    Ok(format!("refs/heads/{short}"))
}

/// Validates `worktree_root` as an exact canonical absolute directory path.
/// Rejects relative paths, `.`/`..` components, symbolic links, non-canonical
/// aliases, and (when `must_exist` is true) missing paths.
pub(super) fn validate_worktree_root(
    worktree_root: &Path,
    must_exist: bool,
) -> Result<String, Error> {
    if worktree_root.as_os_str().is_empty() || !worktree_root.is_absolute() {
        return Err(format!(
            "worktree root {} must be an absolute canonical path",
            worktree_root.display()
        )
        .into());
    }
    for component in worktree_root.components() {
        if matches!(component, Component::CurDir | Component::ParentDir) {
            return Err(format!(
                "worktree root {} must not contain '.' or '..' segments",
                worktree_root.display()
            )
            .into());
        }
    }
    match fs::symlink_metadata(worktree_root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "worktree root {} must not be a symbolic link; pass its canonical path",
                    worktree_root.display()
                )
                .into());
            }
            if !meta.is_dir() {
                return Err(format!(
                    "worktree root {} must be a directory",
                    worktree_root.display()
                )
                .into());
            }
            let canonical = fs::canonicalize(worktree_root).map_err(|error| {
                format!(
                    "cannot resolve worktree root {}: {error}",
                    worktree_root.display()
                )
            })?;
            if canonical != worktree_root {
                return Err(format!(
                    "worktree root {} is not canonical (resolves to {}); pass the canonical path",
                    worktree_root.display(),
                    canonical.display()
                )
                .into());
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && !must_exist => {}
        Err(error) => {
            return Err(format!(
                "cannot inspect worktree root {}: {error}",
                worktree_root.display()
            )
            .into());
        }
    }
    let text = worktree_root
        .to_str()
        .ok_or("worktree root must be a valid UTF-8 path")?;
    Ok(text.to_owned())
}

fn check_policy_file_metadata(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!(
                    "{} must be an owner-only regular file, not a symbolic link or directory",
                    path.display()
                )
                .into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                if meta.nlink() > 1 {
                    return Err(
                        format!("{} must not have multiple hard links", path.display()).into(),
                    );
                }
            }
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{}: {error}", path.display()).into()),
    }
}

fn parse_policy(path: &Path, bytes: &[u8]) -> Result<PolicyFile, Error> {
    let policy: PolicyFile = serde_json::from_slice(bytes).map_err(|error| {
        format!(
            "{} is not a valid worker-commit policy: {error}",
            path.display()
        )
    })?;
    if policy.version != POLICY_VERSION {
        return Err(format!(
            "{} uses unsupported version {} (expected {POLICY_VERSION})",
            path.display(),
            policy.version
        )
        .into());
    }
    if policy.grants.len() > MAX_GRANTS {
        return Err(format!(
            "{} lists {} grants; at most {MAX_GRANTS}",
            path.display(),
            policy.grants.len()
        )
        .into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for grant in &policy.grants {
        let root = Path::new(&grant.worktree_root);
        if grant.worktree_root.is_empty()
            || !root.is_absolute()
            || root
                .components()
                .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
        {
            return Err(format!(
                "{} contains an invalid worktree_root {:?}",
                path.display(),
                grant.worktree_root
            )
            .into());
        }
        let normalized = normalize_local_branch(&grant.branch)?;
        if normalized != grant.branch {
            return Err(format!(
                "{} contains a non-canonical branch {:?} (expected {normalized:?})",
                path.display(),
                grant.branch
            )
            .into());
        }
        if !seen.insert((grant.worktree_root.as_str(), grant.branch.as_str())) {
            return Err(format!(
                "{} contains a duplicate grant for {} ({})",
                path.display(),
                grant.worktree_root,
                grant.branch
            )
            .into());
        }
    }
    Ok(policy)
}

fn read_policy(state_dir: &Path) -> Result<PolicyFile, Error> {
    let path = policy_path(state_dir);
    if !check_policy_file_metadata(&path)? {
        return Ok(PolicyFile::empty());
    }
    local::check_private_directory(state_dir).map_err(|error| {
        format!(
            "state directory {} must be owner-only (0700) and not a symbolic link for worker-commit policy: {error}",
            state_dir.display()
        )
    })?;
    let Some(bytes) = local::read_private(&path, POLICY_LIMIT)? else {
        return Ok(PolicyFile::empty());
    };
    parse_policy(&path, &bytes)
}

// Lock a separate file because each policy update replaces the JSON inode.
pub(super) fn lock_policy(state_dir: &Path) -> Result<fs::File, Error> {
    local::check_private_directory(state_dir)?;
    let file = local::private_file(&state_dir.join("worker-commit-policy.lock"), true)?;
    file.lock()?;
    Ok(file)
}

fn write_policy(state_dir: &Path, policy: &mut PolicyFile) -> Result<(), Error> {
    if policy.grants.len() > MAX_GRANTS {
        return Err(format!("worker-commit policy allows at most {MAX_GRANTS} grants").into());
    }
    policy.grants.sort();
    policy.grants.dedup();
    let mut bytes = serde_json::to_vec_pretty(policy)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > POLICY_LIMIT {
        return Err(format!(
            "{} would exceed {POLICY_LIMIT} bytes",
            policy_path(state_dir).display()
        )
        .into());
    }
    local::replace_private(state_dir, POLICY_FILE, &bytes)
}

/// Re-reads `STATE_DIR/worker-commit-policy.json` from disk (never cached) and
/// returns whether the owner has granted worker-commit permission for this exact
/// `(canonical_worktree_root, local_branch)`.
///
/// Absent policy file or absent grant returns `Ok(false)`. Any symlink, open
/// permissions, hard link, corrupt policy file, non-canonical worktree root, or
/// non-local branch fails closed with `Err`.
pub(crate) fn is_worker_commit_allowed(
    state_dir: &Path,
    canonical_worktree_root: &Path,
    local_branch: &str,
) -> Result<bool, Error> {
    let worktree_root = validate_worktree_root(canonical_worktree_root, true)?;
    let branch = normalize_local_branch(local_branch)?;
    let policy = read_policy(state_dir)?;
    Ok(policy
        .grants
        .iter()
        .any(|grant| grant.worktree_root == worktree_root && grant.branch == branch))
}

/// Records an explicit owner grant for `(canonical_worktree_root, local_branch)`
/// using atomic `0600` replacement in `state_dir`.
pub(super) fn enable(
    state_dir: &Path,
    canonical_worktree_root: &Path,
    local_branch: &str,
) -> Result<WorkerCommitGrant, Error> {
    let grant = WorkerCommitGrant {
        worktree_root: validate_worktree_root(canonical_worktree_root, true)?,
        branch: normalize_local_branch(local_branch)?,
    };
    let _lock = lock_policy(state_dir)?;
    let mut policy = read_policy(state_dir)?;
    if !policy.grants.contains(&grant) {
        policy.grants.push(grant.clone());
    }
    write_policy(state_dir, &mut policy)?;
    Ok(grant)
}

/// Revokes the owner grant for `(worktree_root, local_branch)` using atomic
/// `0600` replacement. Returns the normalized grant and whether an entry was
/// removed.
pub(super) fn disable(
    state_dir: &Path,
    worktree_root: &Path,
    local_branch: &str,
) -> Result<(WorkerCommitGrant, bool), Error> {
    let grant = WorkerCommitGrant {
        worktree_root: validate_worktree_root(worktree_root, false)?,
        branch: normalize_local_branch(local_branch)?,
    };
    if !state_dir.try_exists()? {
        return Ok((grant, false));
    }
    let _lock = lock_policy(state_dir)?;
    let mut policy = read_policy(state_dir)?;
    let before = policy.grants.len();
    policy.grants.retain(|existing| existing != &grant);
    let removed = policy.grants.len() != before;
    if removed {
        write_policy(state_dir, &mut policy)?;
    }
    Ok((grant, removed))
}

/// Lists every active owner grant stored in `state_dir`, re-read from disk.
pub(super) fn grants(state_dir: &Path) -> Result<Vec<WorkerCommitGrant>, Error> {
    Ok(read_policy(state_dir)?.grants)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let raw =
                std::env::temp_dir().join(format!("ls-wcp-{name}-{}-{seq}", std::process::id()));
            let _ = fs::remove_dir_all(&raw);
            fs::create_dir_all(&raw).unwrap();
            let path = fs::canonicalize(&raw).unwrap();
            Self(path)
        }

        fn private_state(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            local::private_directory(&dir).unwrap();
            dir
        }

        fn worktree(&self, name: &str) -> PathBuf {
            let dir = self.0.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::canonicalize(&dir).unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn concurrent_grants_preserve_each_owners_changes() {
        let scratch = Scratch::new("concurrent");
        let state = scratch.private_state("state");
        let root = scratch.worktree("worktree");
        enable(&state, &root, "old").unwrap();
        let ready = std::sync::Barrier::new(12);
        std::thread::scope(|scope| {
            for n in 0..12 {
                let (state, root, ready) = (&state, &root, &ready);
                scope.spawn(move || {
                    ready.wait();
                    if n == 0 {
                        assert!(disable(state, root, "old").unwrap().1);
                    } else {
                        enable(state, root, &format!("new-{n}")).unwrap();
                    }
                });
            }
        });
        assert!(!is_worker_commit_allowed(&state, &root, "old").unwrap());
        assert_eq!(grants(&state).unwrap().len(), 11);
    }

    #[test]
    fn default_off_crud_and_live_revocation_without_restart() {
        let scratch = Scratch::new("crud");
        let missing_state = scratch.0.join("missing-state");
        let state = scratch.private_state("state");
        let wt1 = scratch.worktree("wt1");
        let wt2 = scratch.worktree("wt2");

        // Off by default when state dir or policy file is absent.
        assert!(!is_worker_commit_allowed(&missing_state, &wt1, "work/981").unwrap());
        assert!(!is_worker_commit_allowed(&state, &wt1, "work/981").unwrap());
        assert!(grants(&state).unwrap().is_empty());

        // Enable exact (wt1, refs/heads/work/981); persisted atomically with 0600 mode.
        let added = enable(&state, &wt1, "work/981").unwrap();
        assert_eq!(added.worktree_root, wt1.to_str().unwrap());
        assert_eq!(added.branch, "refs/heads/work/981");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::symlink_metadata(policy_path(&state))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Exact match allowed (accepts short name or refs/heads/<name>); other
        // worktree or other branch stays denied.
        assert!(is_worker_commit_allowed(&state, &wt1, "work/981").unwrap());
        assert!(is_worker_commit_allowed(&state, &wt1, "refs/heads/work/981").unwrap());
        assert!(!is_worker_commit_allowed(&state, &wt1, "other-branch").unwrap());
        assert!(!is_worker_commit_allowed(&state, &wt2, "work/981").unwrap());

        // Idempotent re-enable keeps one entry.
        enable(&state, &wt1, "refs/heads/work/981").unwrap();
        assert_eq!(grants(&state).unwrap().len(), 1);

        // Live revocation: disabling takes effect on the very next disk re-read.
        let (_, removed) = disable(&state, &wt1, "work/981").unwrap();
        assert!(removed);
        assert!(!is_worker_commit_allowed(&state, &wt1, "work/981").unwrap());
        assert!(grants(&state).unwrap().is_empty());

        // Disabling an already-absent grant reports removed=false.
        let (_, removed_again) = disable(&state, &wt1, "work/981").unwrap();
        assert!(!removed_again);

        // Revoking a grant after its worktree directory was deleted still works.
        let ephemeral = scratch.worktree("ephemeral");
        enable(&state, &ephemeral, "feat-ephemeral").unwrap();
        fs::remove_dir_all(&ephemeral).unwrap();
        let (_, removed_deleted) = disable(&state, &ephemeral, "feat-ephemeral").unwrap();
        assert!(removed_deleted);
        assert!(grants(&state).unwrap().is_empty());
    }

    #[test]
    fn rejects_relative_paths_symlinks_non_local_refs_and_detached_head() {
        let scratch = Scratch::new("reject");
        let state = scratch.private_state("state");
        let wt = scratch.worktree("wt");

        // Relative paths and parent segments refused.
        assert!(enable(&state, Path::new("relative/wt"), "work").is_err());
        assert!(is_worker_commit_allowed(&state, Path::new("relative/wt"), "work").is_err());
        assert!(enable(&state, &wt.join("..").join("wt"), "work").is_err());

        // Non-directory and missing paths refused.
        let file = scratch.0.join("not-a-dir");
        fs::write(&file, "x").unwrap();
        assert!(enable(&state, &file, "work").is_err());
        assert!(enable(&state, &scratch.0.join("does-not-exist"), "work").is_err());

        // Symlink worktree and intermediate symlink alias refused.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = scratch.0.join("wt-link");
            symlink(&wt, &link).unwrap();
            assert!(enable(&state, &link, "work").is_err());
            assert!(is_worker_commit_allowed(&state, &link, "work").is_err());

            let parent_link = scratch.0.join("parent-link");
            symlink(&scratch.0, &parent_link).unwrap();
            let aliased = parent_link.join("wt");
            assert!(enable(&state, &aliased, "work").is_err());
            assert!(is_worker_commit_allowed(&state, &aliased, "work").is_err());
        }

        // Detached HEAD, special refs, non-local refs, and bad ref formats refused.
        for bad_branch in [
            "",
            "HEAD",
            "refs/heads/HEAD",
            "FETCH_HEAD",
            "ORIG_HEAD",
            "MERGE_HEAD",
            "@",
            "refs/remotes/origin/trunk",
            "refs/tags/v1.0.0",
            "refs/stash",
            "refs/heads/",
            "refs/",
            "-bad",
            "--delete",
            "a..b",
            "a//b",
            "a@{0}",
            "/leading",
            "trailing/",
            ".hidden",
            "a/.hidden",
            "branch.lock",
            "a/b.lock/c",
            "bad space",
            "bad~1",
            "bad^2",
            "bad:name",
            "bad?name",
            "bad*name",
            "bad[0]",
            "bad\\name",
            "bad\nname",
        ] {
            assert!(
                enable(&state, &wt, bad_branch).is_err(),
                "expected branch {bad_branch:?} to be refused"
            );
            assert!(
                is_worker_commit_allowed(&state, &wt, bad_branch).is_err(),
                "expected check for {bad_branch:?} to fail closed"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_hardlink_widened_mode_and_corrupt_policy_files() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let scratch = Scratch::new("tamper");
        let wt = scratch.worktree("wt");

        // Widened policy file mode (0644) fails closed.
        let state_mode = scratch.private_state("state-mode");
        enable(&state_mode, &wt, "work").unwrap();
        let path = policy_path(&state_mode);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let err = is_worker_commit_allowed(&state_mode, &wt, "work")
            .unwrap_err()
            .to_string();
        assert!(err.contains("owner-only"), "{err}");

        // Widened state dir mode (0755) fails closed when policy file exists.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&state_mode, fs::Permissions::from_mode(0o755)).unwrap();
        let err = is_worker_commit_allowed(&state_mode, &wt, "work")
            .unwrap_err()
            .to_string();
        assert!(err.contains("owner-only"), "{err}");

        // Symlink policy file fails closed on both read and write.
        let state_link = scratch.private_state("state-link");
        let outside = scratch.0.join("outside-policy.json");
        fs::write(&outside, r#"{"version":1,"grants":[]}"#).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&outside, policy_path(&state_link)).unwrap();
        assert!(is_worker_commit_allowed(&state_link, &wt, "work").is_err());
        assert!(enable(&state_link, &wt, "work").is_err());

        // Symlink state directory fails closed when policy file exists inside target.
        let real_state = scratch.private_state("real-state");
        enable(&real_state, &wt, "work").unwrap();
        let state_alias = scratch.0.join("state-alias");
        symlink(&real_state, &state_alias).unwrap();
        assert!(is_worker_commit_allowed(&state_alias, &wt, "work").is_err());

        // Hard-linked policy file fails closed.
        let state_hard = scratch.private_state("state-hard");
        enable(&state_hard, &wt, "work").unwrap();
        fs::hard_link(policy_path(&state_hard), scratch.0.join("hard-copy")).unwrap();
        let err = is_worker_commit_allowed(&state_hard, &wt, "work")
            .unwrap_err()
            .to_string();
        assert!(err.contains("hard links"), "{err}");

        // Corrupt JSON / unknown field / wrong version fail closed.
        let state_corrupt = scratch.private_state("state-corrupt");
        for bad in [
            b"{not json" as &[u8],
            br#"{"version":2,"grants":[]}"#,
            br#"{"version":1,"grants":[],"extra":true}"#,
            br#"{"version":1,"grants":[{"worktree_root":"relative","branch":"refs/heads/x"}]}"#,
            br#"{"version":1,"grants":[{"worktree_root":"/abs","branch":"x"}]}"#,
        ] {
            local::replace_private(&state_corrupt, POLICY_FILE, bad).unwrap();
            assert!(
                is_worker_commit_allowed(&state_corrupt, &wt, "work").is_err(),
                "expected corrupt policy {:?} to fail closed",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
