use super::{oid, revision, text};
use crate::{Error, fs::local, git};
use std::{
    fs::TryLockError,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub(crate) struct FetchError(pub(crate) String);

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
    let common = match git::own_checkout::identity(root, deadline) {
        Some(found) => found.common_dir,
        None => {
            let ask = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
            text(root, &ask, deadline)?.into()
        }
    };
    if common.join("shallow").try_exists()? {
        return Err("this clone is shallow; combining branches needs their history: run `git fetch --unshallow`, then try again. Nothing was fetched, combined or pushed".into());
    }
    let lock = local::private_file(&common.join("langspan-fetch.lock"), true)?;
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
    let args = [
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-auto-maintenance",
        "--no-write-fetch-head",
        "--refmap=",
        remote,
        &refspec,
    ];
    let fetch = || {
        let done = git::network_output_in_c(root, &args, deadline, 8192);
        done.map_err(|e| failed(&e.to_string()))
    };
    let (mut status, _, mut said) = fetch()?;
    let landed_meanwhile = said.contains("cannot lock ref") && said.contains("but expected");
    if landed_meanwhile {
        (status, _, said) = fetch()?;
    }
    if !status.success() {
        return Err(failed(&format!("{status}. Git reported: {said}")).into());
    }
    Ok(oid(text(
        root,
        &["rev-parse", "--verify", &local],
        deadline,
    )?)?)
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

    pub(crate) fn is_final(&self) -> bool {
        self.cause.contains("declined") || crate::git::remote::permanent(&self.cause)
    }
}

/// Push `commit` to the remote's `onto` branch, and nothing that the owner's settings add.
/// Nothing is rewritten: the branch must still be at `main`, which `commit` descends from. Their hooks
/// run, as for any push of their code; `no_hook_file` says that the file is LangSpan's own.
pub(crate) fn push_candidate(
    root: &Path,
    (remote, address, onto): (&str, &str, &str),
    (main, commit): (&str, &str),
    no_hook_file: bool,
    deadline: Instant,
) -> Result<Option<Refusal>, Error> {
    let destination = format!("refs/heads/{}", revision(onto)?);
    if !super::is_ancestor(root, main, commit, deadline)? {
        return Ok(Some(Refusal {
            cause: format!("{commit} does not descend from {main}"),
            status: WriteStatus::Stale,
        }));
    }
    let target = format!("{commit}:{destination}");
    let still = format!("--force-with-lease={destination}:{main}");
    let no_file = if no_hook_file {
        ["-c", "core.hooksPath=/dev/null"].as_slice()
    } else {
        &[]
    };
    let push = [
        "push",
        "--porcelain",
        "--quiet",
        "--no-follow-tags",
        "--recurse-submodules=no",
        &still,
        address,
        &target,
    ];
    let (status, out, said) = git::network_output_in_c(
        root,
        &[
            &["-c", crate::git::PUSH_CHECKED, "-c", "push.pushOption="],
            no_file,
            &push,
        ]
        .concat(),
        deadline,
        64 * 1024,
    )?;
    if status.success() {
        return Ok(None);
    }
    let written = write_status(&out, &destination);
    let summary = written
        .as_ref()
        .map(|(_, summary)| git::said(summary.as_bytes()))
        .unwrap_or_default();
    let reported = [summary.as_str(), said.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    let cause = format!("push to {remote:?} failed ({status}). Git reported: {reported}");
    let transport = status.code() == Some(128) || said.contains("error: RPC failed");
    if transport && !crate::git::remote::permanent(&said) {
        return Err(cause.into());
    }
    let status = written.map_or(WriteStatus::Other, |(status, _)| status);
    Ok(Some(Refusal { cause, status }))
}

// Only Git's `[rejected]` reasons are its own text; a hook's fake line or any second line for
// the destination makes it Other. With --quiet a succeeding push URL prints no line, so a mixed
// multi-URL write is judged by the ancestry check against the fetch URL's tip.
fn write_status(out: &[u8], destination: &str) -> Option<(WriteStatus, String)> {
    let text = String::from_utf8_lossy(out);
    let lines: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let (flag, refs, summary) = (fields.next()?, fields.next()?, fields.next()?);
            let flag = matches!(flag, " " | "+" | "-" | "*" | "!" | "=").then_some(flag)?;
            (refs.rsplit_once(':').map(|(_, to)| to) == Some(destination))
                .then_some((flag, summary))
        })
        .collect();
    let status = match lines.as_slice() {
        [] => return None,
        [
            (
                "!",
                "[rejected] (fetch first)"
                | "[rejected] (non-fast-forward)"
                | "[rejected] (stale info)",
            ),
        ] => WriteStatus::Stale,
        [("!", summary)] if summary.starts_with("[remote rejected]") => WriteStatus::RemoteRejected,
        _ => WriteStatus::Other,
    };
    let summaries: Vec<&str> = lines.iter().map(|(_, summary)| *summary).collect();
    Some((status, summaries.join("; ")))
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
    fn the_push_whose_answer_is_read_runs_in_the_c_locale() {
        let show = [
            "-c",
            "alias.show-it=!echo $LC_ALL $LANG.$LANGUAGE",
            "show-it",
        ];
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let here = std::path::Path::new("/");
        let (_, out, _) = crate::git::network_output_in_c(here, &show, soon, 1024).unwrap();
        assert_eq!(out, b"C C.\n");
    }

    #[test]
    fn a_commit_that_would_take_something_off_the_branch_is_never_sent() {
        let base = super::super::OwnTempDir::new("descends").unwrap();
        let root = &*base.0;
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=a", "-c", "user.email=a@example.invalid"];
            let soon = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let said = crate::git::output(root, &[&who, args].concat(), soon, 4096);
            String::from_utf8(said.unwrap()).unwrap()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["init", "-q", "--bare", "hub"]);
        let commit = ["commit", "-q", "--allow-empty", "-m"];
        for name in ["one", "two", "three"] {
            git(&[&commit[..], &[name]].concat());
        }
        git(&["push", "-q", "./hub", "HEAD^:refs/heads/main"]);
        let id = |name| git(&["rev-parse", name]).trim().to_owned();
        let (main, tree) = (id("HEAD^"), id("HEAD^{tree}"));
        let beside = git(&["commit-tree", "-p", "HEAD~2", "-m", "beside", &tree]);
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let send = |commit: &str| {
            let to = ("hub", "./hub", "main");
            super::push_candidate(root, to, (&main, commit), true, soon).unwrap()
        };
        assert!(send(beside.trim()).unwrap().stale());
        assert_eq!(
            git(&["ls-remote", "./hub"]).split('\t').next(),
            Some(&*main)
        );
        assert!(send(&id("HEAD")).is_none());
    }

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

    #[test]
    fn more_than_one_status_line_for_the_destination_is_other() {
        let stale = "!\tHEAD:refs/heads/trunk\t[rejected] (fetch first)\n";
        let declined = "!\tHEAD:refs/heads/trunk\t[remote rejected] (pre-receive hook declined)\n";
        let stale_then_quiet_success =
            format!("To ../hub2.git\n{stale}Done\nTo ../hub.git\nDone\n");
        assert_eq!(
            write_status(stale_then_quiet_success.as_bytes(), "refs/heads/trunk")
                .map(|(status, _)| status),
            Some(WriteStatus::Stale)
        );
        for out in [
            format!("To ../hub.git\n{stale}{declined}Done\n"),
            format!("{stale}To ../hub.git\n{declined}Done\n"),
        ] {
            let got = write_status(out.as_bytes(), "refs/heads/trunk").map(|(status, _)| status);
            assert_eq!(got, Some(WriteStatus::Other), "{out}");
        }
        for flag in ["?", "!!", "x", ""] {
            let out = format!("{flag}\tHEAD:refs/heads/trunk\t[rejected] (fetch first)\n");
            assert_eq!(
                write_status(out.as_bytes(), "refs/heads/trunk"),
                None,
                "{out}"
            );
        }
        let bad_flag_then_stale = format!("?{}{stale}", &declined[1..]);
        assert_eq!(
            write_status(bad_flag_then_stale.as_bytes(), "refs/heads/trunk")
                .map(|(status, _)| status),
            Some(WriteStatus::Stale)
        );
    }
}
