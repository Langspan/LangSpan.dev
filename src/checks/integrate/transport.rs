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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteStatus {
    Stale,
    RemoteRejected,
    Other,
}

#[derive(Debug)]
pub(crate) struct Refusal {
    pub(crate) cause: String,
    pub(crate) status: WriteStatus,
}

impl Refusal {
    pub(crate) fn stale(&self) -> bool {
        self.status == WriteStatus::Stale
    }
}

pub(crate) fn push_candidate(
    root: &Path,
    remote: &str,
    onto: &str,
    commit: &str,
    deadline: Instant,
) -> Result<Option<Refusal>, Error> {
    let destination = format!("refs/heads/{}", revision(onto)?);
    let target = format!("{commit}:{destination}");
    let (status, out, said) = git::network_output_in_c(
        root,
        &["push", "--porcelain", "--quiet", revision(remote)?, &target],
        deadline,
        64 * 1024,
    )?;
    if status.success() {
        return Ok(None);
    }
    let written = write_status(&out, &destination);
    let reported = match &written {
        Some((_, summary)) => format!("{} | {said}", git::said(summary.as_bytes())),
        None => said.clone(),
    };
    let cause = format!("push to {remote:?} failed ({status}). Git reported: {reported}");
    let transport = status.code() == Some(128) || said.contains("error: RPC failed");
    if transport && !crate::git::remote::permanent(&said) {
        return Err(cause.into());
    }
    let status = written.map_or(WriteStatus::Other, |(status, _)| status);
    Ok(Some(Refusal { cause, status }))
}

// Git's porcelain status line for the one destination: `flag TAB from:to TAB
// summary`, never translated. Server text arrives on standard error, not here.
fn write_status(out: &[u8], destination: &str) -> Option<(WriteStatus, String)> {
    String::from_utf8_lossy(out).lines().find_map(|line| {
        let mut fields = line.splitn(3, '\t');
        let (flag, refs, summary) = (fields.next()?, fields.next()?, fields.next()?);
        if flag.len() != 1 || refs.rsplit_once(':').map(|(_, to)| to) != Some(destination) {
            return None;
        }
        let status = match (flag, summary) {
            (
                "!",
                "[rejected] (fetch first)"
                | "[rejected] (non-fast-forward)"
                | "[rejected] (stale info)",
            ) => WriteStatus::Stale,
            ("!", summary) if summary.starts_with("[remote rejected]") => {
                WriteStatus::RemoteRejected
            }
            _ => WriteStatus::Other,
        };
        Some((status, summary.to_owned()))
    })
}

#[cfg(test)]
mod write_status_tests {
    use super::{WriteStatus, write_status};

    const GIT_2_50_PORCELAIN: &[(&str, Option<WriteStatus>)] = &[
        ("Done\n", None),
        (
            "To ../hub.git\n!\tHEAD:refs/heads/trunk\t[rejected] (non-fast-forward)\nDone\n",
            Some(WriteStatus::Stale),
        ),
        (
            "To ../hub.git\n!\t3218cafe44e7fdf03c592e8f1c38eb30cdb17344:refs/heads/trunk\t[rejected] (fetch first)\nDone\n",
            Some(WriteStatus::Stale),
        ),
        (
            "To ../hub.git\n!\t3218cafe44e7fdf03c592e8f1c38eb30cdb17344:refs/heads/trunk\t[rejected] (stale info)\nDone\n",
            Some(WriteStatus::Stale),
        ),
        (
            "To ../hub.git\n!\tHEAD:refs/heads/trunk\t[remote rejected] (pre-receive hook declined)\nDone\n",
            Some(WriteStatus::RemoteRejected),
        ),
        (
            "To ../hub.git\n=\tHEAD:refs/heads/trunk\t[up to date]\nDone\n",
            Some(WriteStatus::Other),
        ),
        (
            "To ../hub.git\n \tHEAD:refs/heads/trunk\t0e1f2a3..4b5c6d7\nDone\n",
            Some(WriteStatus::Other),
        ),
        (
            "To ../hub.git\n!\tHEAD:refs/heads/trunk\t[rejected] (already exists)\nDone\n",
            Some(WriteStatus::Other),
        ),
    ];

    #[test]
    fn the_status_comes_from_the_porcelain_line_for_the_destination() {
        for (out, want) in GIT_2_50_PORCELAIN {
            let got = write_status(out.as_bytes(), "refs/heads/trunk").map(|(status, _)| status);
            assert_eq!(got, *want, "{out}");
        }
        let other_ref = "To hub\n!\tHEAD:refs/heads/main\t[rejected] (fetch first)\nDone\n";
        assert_eq!(write_status(other_ref.as_bytes(), "refs/heads/trunk"), None);
        let human = " ! [rejected]        HEAD -> trunk (fetch first)\nremote: !\tx:refs/heads/trunk\t[rejected] (fetch first)\n";
        assert_eq!(write_status(human.as_bytes(), "refs/heads/trunk"), None);
    }
}
