use super::{Check, GIT_BUDGET, Target};
use crate::{Error, fs::local, git, integrate};
use std::{fs, path::Path, time::Instant};

pub(super) fn run<T>(
    state_dir: &Path,
    root: &Path,
    target: &Target,
    commit: &str,
    check: &Check,
    body: impl FnOnce(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
    let deadline = Instant::now() + GIT_BUDGET;
    if check.log.is_none() {
        return integrate::with_checkout(root, commit, deadline, body);
    }
    let state = fs::canonicalize(state_dir)?;
    let cache = state.join("gate-checkouts");
    local::private_directory(&cache)?;
    let cache = cache.join(crate::ids::wire_id(
        "gate",
        &[
            &root.to_string_lossy(),
            &target.workspace_id,
            &target.remote,
            &target.onto,
        ],
    ));
    local::private_directory(&cache)?;
    let lock = local::private_file(&cache.join("lock"), true)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return integrate::with_checkout(root, commit, deadline, body);
        }
        Err(fs::TryLockError::Error(error)) => return Err(error.into()),
    }
    let (name, reused) = take_checkout(&cache, commit)?;
    let dir = cache.join(&name);
    prepare(root, &dir, &name, reused, commit, deadline)?;
    let result = body(&dir)?;
    local::replace_private(&cache, "ready", name.as_bytes())?;
    Ok(result)
}

fn take_checkout(cache: &Path, commit: &str) -> Result<(String, bool), Error> {
    let ready = cache.join("ready");
    match local::read_private(&ready, 64)? {
        Some(bytes) => {
            let name = String::from_utf8(bytes)?;
            if !name
                .strip_prefix("lsh1-tree-")
                .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err("the gate checkout record is invalid; inspect the gate cache".into());
            }
            fs::remove_file(ready)?;
            Ok((name, true))
        }
        None => Ok((super::fresh_id(commit, "tree", &[]), false)),
    }
}

fn prepare(
    root: &Path,
    dir: &Path,
    name: &str,
    reused: bool,
    commit: &str,
    deadline: Instant,
) -> Result<(), Error> {
    let path = git::plain(dir.as_os_str());
    let path = path.to_str().ok_or("gate checkout path is not UTF-8")?;
    let create = || {
        command(
            root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                "--no-checkout",
                path,
                commit,
            ],
            deadline,
        )
    };
    if !reused || !dir.try_exists()? {
        create()?;
    }
    let shared = git::identity(root, deadline)?.common_dir;
    let checkout = git::identity(dir, deadline)?;
    let admin = git::output(dir, &["rev-parse", "--absolute-git-dir"], deadline, 8192)?;
    let admin = fs::canonicalize(std::str::from_utf8(&admin)?.trim_end())?;
    if checkout.root != dir
        || checkout.common_dir != shared
        || admin != shared.join("worktrees").join(name)
    {
        return Err(
            "the gate checkout no longer belongs to this workspace; inspect its Git registration"
                .into(),
        );
    }
    if reused
        && (dir.join(".gitmodules").try_exists()? || admin.join("config.worktree").try_exists()?)
    {
        command(root, &["worktree", "remove", "--force", path], deadline)?;
        create()?;
    }
    command(
        dir,
        &["checkout", "--quiet", "--force", "--detach", commit],
        deadline,
    )?;
    command(dir, &["clean", "-ffdxq"], deadline)?;
    let head = git::output(dir, &["rev-parse", "HEAD"], deadline, 128)?;
    if head.trim_ascii_end() != commit.as_bytes() {
        return Err(
            "the gate checkout is on a different commit; inspect its Git registration".into(),
        );
    }
    let status = git::output(
        dir,
        &[
            "status",
            "--porcelain=v1",
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        deadline,
        8192,
    )?;
    if !status.is_empty() {
        return Err("the gate checkout still contains changes after cleanup; inspect the checkout before retrying".into());
    }
    Ok(())
}

fn command(cwd: &Path, args: &[&str], deadline: Instant) -> Result<(), Error> {
    let (status, _, errors) = git::run_with_errors(cwd, args, &[], deadline, 8192)?;
    if !status.success() {
        return Err(format!(
            "Git could not prepare the gate checkout: {}",
            git::said(&errors)
        )
        .into());
    }
    Ok(())
}
