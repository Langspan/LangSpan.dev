use super::{oid, revision, text};
use crate::{Error, fs::local, git};
use std::{
    fs::TryLockError,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub(crate) struct FetchError(String);

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FetchError {}

pub(crate) fn remote_tip(
    root: &Path,
    remote: &str,
    onto: &str,
    deadline: Instant,
) -> Result<String, Error> {
    let (remote, onto) = (revision(remote)?, revision(onto)?);
    if text(root, &["rev-parse", "--is-shallow-repository"], deadline)? != "false" {
        return Err("this clone is shallow; combining branches needs their history: run `git fetch --unshallow`, then try again. Nothing was fetched, combined or pushed".into());
    }
    let common = text(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        deadline,
    )?;
    let lock = local::private_file(&Path::new(&common).join("langspan-fetch.lock"), true)?;
    crate::process::bounded::poll_until(deadline, Duration::from_millis(20), || {
        match lock.try_lock() {
            Ok(()) => Ok(Some(())),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    })?
    .ok_or_else(|| {
        FetchError(format!(
            "timed out waiting to fetch {onto:?} from {remote:?}"
        ))
    })?;
    let local = format!("refs/langspan/land/{remote}/{onto}");
    let refspec = format!("+refs/heads/{onto}:{local}");
    let failed = |why: &str| FetchError(format!("could not fetch {onto:?} from {remote:?}: {why}"));
    let (status, said) = git::network(
        root,
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--refmap=",
            remote,
            &refspec,
        ],
        deadline,
    )
    .map_err(|e| failed(&e.to_string()))?;
    if !status.success() {
        return Err(failed(&format!("{status}. Git reported: {said}")).into());
    }
    Ok(oid(text(
        root,
        &["rev-parse", "--verify", &local],
        deadline,
    )?)?)
}

/// Push `commit` to the remote's `onto` branch. Never forced: if the branch
/// moved since `remote_tip`, the remote refuses and `Ok(false)` is returned.
/// The owner's pre-push hooks run, as for any push of their code.
pub(crate) fn push(
    root: &Path,
    remote: &str,
    onto: &str,
    commit: &str,
    deadline: Instant,
) -> Result<bool, crate::Error> {
    Ok(push_status(root, remote, onto, commit, deadline)?
        .0
        .success())
}

fn push_status(
    root: &Path,
    remote: &str,
    onto: &str,
    commit: &str,
    deadline: Instant,
) -> Result<(std::process::ExitStatus, String), crate::Error> {
    let target = format!("{commit}:refs/heads/{}", revision(onto)?);
    Ok(git::network(
        root,
        &["push", "--quiet", revision(remote)?, &target],
        deadline,
    )?)
}

pub(crate) fn push_candidate(
    root: &Path,
    remote: &str,
    onto: &str,
    commit: &str,
    deadline: Instant,
) -> Result<Option<String>, Error> {
    let (status, said) = push_status(root, remote, onto, commit, deadline)?;
    if status.success() {
        return Ok(None);
    }
    let cause = format!("push to {remote:?} failed ({status}). Git reported: {said}");
    let transport = status.code() == Some(128) || said.contains("error: RPC failed");
    if transport && !crate::git::remote::permanent(&said) {
        return Err(cause.into());
    }
    Ok(Some(cause))
}
