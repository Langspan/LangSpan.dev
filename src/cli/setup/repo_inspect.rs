use super::{Error, POLICY};
use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

pub(super) fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

pub(super) fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(info) => Ok(Some(info)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn git(root: &Path, args: &[&str], limit: usize) -> Result<Option<String>, Error> {
    let (status, out) = crate::git::run_with_env(root, args, &[], deadline(), limit)?;
    match status.code() {
        Some(0) => Ok(Some(String::from_utf8(out)?.trim_end().to_owned())),
        Some(1) => Ok(None),
        _ => Err(format!("Could not read the repository ({status}). Check its Git state.").into()),
    }
}

pub(super) fn remotes(root: &Path) -> Result<Vec<String>, Error> {
    let out = git(root, &["remote"], 8192)?.ok_or("Could not read the configured Git remotes.")?;
    Ok(out
        .lines()
        .filter(|r| crate::checks::integrate::revision(r).is_ok())
        .map(str::to_owned)
        .collect())
}

pub(super) fn remote_head(root: &Path, remote: &str) -> Result<Option<String>, Error> {
    let prefix = format!("refs/remotes/{remote}/");
    let reference = format!("{prefix}HEAD");
    Ok(
        git(root, &["symbolic-ref", "--quiet", &reference], 4096)?.and_then(|s| {
            s.strip_prefix(&prefix)
                .and_then(|name| crate::checks::integrate::revision(name).ok())
                .map(str::to_owned)
        }),
    )
}

pub(super) fn branch(root: &Path, remote: &str, name: &str) -> Result<Option<String>, Error> {
    if crate::checks::integrate::revision(name).is_err()
        || name == "HEAD"
        || name.starts_with("refs/")
    {
        return Ok(None);
    }
    for reference in [
        format!("refs/remotes/{remote}/{name}"),
        format!("refs/heads/{name}"),
    ] {
        if git(root, &["show-ref", "--verify", "--quiet", &reference], 128)?.is_some() {
            return Ok(Some(reference));
        }
    }
    Ok(None)
}

pub(super) fn suggestion(root: &Path, remote: &str) -> Result<Option<(String, String)>, Error> {
    let Some(default) = remote_head(root, remote)? else {
        return Ok(None);
    };
    for name in ["trunk", "develop"] {
        if name != default
            && let Some(reference) = branch(root, remote, name)?
        {
            return Ok(Some((name.to_owned(), reference)));
        }
    }
    Ok(None)
}

fn kind(root: &Path, revision: &str, path: &str) -> Result<Option<String>, Error> {
    if revision == "HEAD" && !has_commits(root)? {
        return Ok(None);
    }
    let entries = git(root, &["ls-tree", revision, "--", path], 4096)?
        .ok_or_else(|| format!("Could not inspect {revision} for {path}."))?;
    Ok(Some(entries))
}

pub(super) fn has_commits(root: &Path) -> Result<bool, Error> {
    Ok(git(root, &["rev-parse", "--verify", "--quiet", "HEAD"], 128)?.is_some())
}

pub(super) fn regular_blob(root: &Path, revision: &str, path: &str) -> Result<bool, Error> {
    Ok(kind(root, revision, path)?
        .is_some_and(|v| v.starts_with("100644 blob ") || v.starts_with("100755 blob ")))
}

pub(super) fn in_index(root: &Path) -> Result<bool, Error> {
    let entry = git(root, &["ls-files", "--stage", "--", POLICY], 4096)?
        .ok_or("Could not read the Git index for .langspan/land.json.")?;
    Ok(!entry.is_empty())
}

pub(super) fn policy_at(
    root: &Path,
    revision: &str,
) -> Result<Option<crate::checks::landing::gate::Config>, Error> {
    let Some(record) = kind(root, revision, POLICY)?.filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    if !record.starts_with("100644 blob ") && !record.starts_with("100755 blob ") {
        return Err(format!("{POLICY} on {revision} is not a regular file.").into());
    }
    Ok(Some(crate::checks::landing::gate::read(
        root,
        revision,
        deadline(),
    )?))
}
