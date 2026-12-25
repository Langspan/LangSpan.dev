//! Running a check, combining branches without a working tree,
//! and landing a result that has current evidence. Every Git write here is
//! an object, a ref under `refs/langspan/`, or a temporary detached worktree
//! in the system temporary directory. The owner's working tree, index, HEAD
//! and branches are never changed. See ADR 0007.
//!
//! The one exception is `catch_up`, which the owner runs to bring the
//! checkout's own branch, index and files up to date (issue #728).

mod transport;
pub(crate) use transport::{FetchError, push_candidate, remote_tip};

pub mod catch_up;

use crate::git::oid::Oid;
use crate::{git, git::revision, process::group::ProcessGroup};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

fn text(root: &Path, args: &[&str], deadline: Instant) -> Result<String, String> {
    let bytes = git::output(root, args, deadline, 64 * 1024)?;
    let text = String::from_utf8(bytes).map_err(|_| "Git output is not UTF-8")?;
    Ok(text.trim_end_matches('\n').to_owned())
}

fn oid(text: String) -> Result<String, String> {
    Oid::try_from(text)
        .map(String::from)
        .map_err(|_| "Git did not return an object ID".into())
}

fn tree_of(root: &Path, commit: &str, deadline: Instant) -> Result<String, String> {
    oid(text(
        root,
        &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
        deadline,
    )?)
}

pub(crate) fn is_ancestor(
    root: &Path,
    ancestor: &str,
    of: &str,
    deadline: Instant,
) -> Result<bool, String> {
    let args = ["merge-base", "--is-ancestor", ancestor, of];
    match git::run_with_env(root, &args, &[], deadline, 256)?.0.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err("Git could not compare the two commits".into()),
    }
}

/// Distinguishes temporary files and private indexes created at once by one
/// process: checks may run on several threads.
static SNAPSHOTS: AtomicU64 = AtomicU64::new(0);

fn unique_tag(prefix: &str) -> String {
    let n = SNAPSHOTS.fetch_add(1, Ordering::Relaxed);
    format!("langspan-{prefix}-{}-{n}", std::process::id())
}

struct OwnTempDir(PathBuf);

impl OwnTempDir {
    fn new(prefix: &str) -> Result<Self, crate::Error> {
        use std::hash::{BuildHasher, RandomState};
        let parent = std::env::temp_dir();
        let mut created = Err(std::io::ErrorKind::AlreadyExists.into());
        for _ in 0..16 {
            let salt = RandomState::new().hash_one(()) as u32;
            let path = parent.join(format!("{}-{salt:08x}", unique_tag(prefix)));
            created = crate::fs::local::new_private_directory(&path).map(|()| Self(path));
            if !matches!(&created, Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists) {
                break;
            }
        }
        Ok(created.map_err(|e| format!("cannot create a temporary directory: {e}"))?)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for OwnTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) enum Merge {
    Clean(String),
    Conflict(Vec<String>),
}

const CONFLICT_PATHS: usize = 64;

fn merge_tree(
    root: &Path,
    ours: &str,
    theirs: &str,
    deadline: Instant,
) -> Result<Merge, crate::Error> {
    let mut args = git::MERGE_SETTINGS.to_vec();
    args.extend(["merge-tree", "--write-tree", "--name-only", "--no-messages"]);
    args.extend(["-z", ours, theirs]);
    let (status, output) = git::run_with_env(root, &args, &[], deadline, 1024 * 1024)?;
    let output = String::from_utf8(output).map_err(|_| "Git output is not UTF-8")?;
    let mut fields = output.split_terminator('\0');
    let tree = oid(fields.next().unwrap_or_default().to_owned());
    match status.code() {
        Some(0) => Ok(Merge::Clean(tree?)),
        Some(1) => {
            let paths = fields.filter(|path| !path.is_empty());
            let paths = paths.take(CONFLICT_PATHS).map(str::to_owned);
            Ok(Merge::Conflict(paths.collect()))
        }
        _ => Err(format!("Git could not combine {theirs}").into()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    Exited(i32),
    /// Killed by a signal or at the time limit: no result.
    Unfinished,
}

fn spawn_group(
    dir: &Path,
    argv: &[String],
    env: &[(&str, &Path)],
    stdout: Stdio,
    stderr: Stdio,
) -> Result<(Child, ProcessGroup), crate::Error> {
    let (program, args) = argv.split_first().ok_or("give a command after --")?;
    crate::process::group::spawn(
        Command::new(program)
            .args(args)
            .envs(env.iter().copied())
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr),
    )
    .map_err(|e| format!("cannot start {program:?}: {e}").into())
}

pub(crate) const NOTED: &str = "LANGSPAN_CHECK_NOTED";

/// Run a check command in `dir`, without a shell, its output going to `log`.
pub(crate) fn run_command_logged(
    dir: &Path,
    argv: &[String],
    limit: Duration,
    log: &fs::File,
    env: &[(&str, &Path)],
) -> Result<Ran, crate::Error> {
    let sink = || {
        log.try_clone()
            .map_err(|e| format!("cannot write the check's output to its log: {e}"))
    };
    let started = Instant::now();
    let (mut child, group) = spawn_group(dir, argv, env, sink()?.into(), sink()?.into())?;
    if let Some((_, file)) = env.iter().find(|(name, _)| *name == NOTED) {
        crate::process::group::note(&child, file)?;
    }
    Ok(wait_bounded(&mut child, &group, started + limit)?)
}

/// Wait for `child` until `limit`, then stop
/// its whole process group: whatever it left running, on time-out or after
/// a normal exit, would go on changing the tree after its result was taken.
fn wait_bounded(child: &mut Child, group: &ProcessGroup, limit: Instant) -> std::io::Result<Ran> {
    let ran = loop {
        match child.try_wait()? {
            Some(status) => break status.code().map(Ran::Exited).unwrap_or(Ran::Unfinished),
            None if Instant::now() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                break Ran::Unfinished;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = group.kill();
    Ok(ran)
}

/// Check out `commit` into a temporary detached worktree, run `body` there,
/// and remove it again whatever happened.
pub(crate) fn with_checkout<T>(
    root: &Path,
    commit: &str,
    deadline: Instant,
    body: impl FnOnce(&Path) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let own = OwnTempDir::new("check")?;
    let dir = own.path().join("checkout");
    let path = dir.to_str().ok_or("temporary directory is not UTF-8")?;
    let added = git::network(
        root,
        &["worktree", "add", "--detach", "--quiet", path, commit],
        deadline,
    );
    let result = match added {
        Ok((status, _)) if status.success() => body(&dir),
        Ok((_, said)) => Err(format!(
            "Git could not create a temporary checkout of the combined result. Git said: \"{said}\""
        )
        .into()),
        Err(e) => Err(e.into()),
    };
    let removal = Instant::now() + Duration::from_secs(30);
    let _ = git::run_network(root, &["worktree", "remove", "--force", path], removal);
    drop(own);
    let _ = git::run_network(root, &["worktree", "remove", "--force", path], removal);
    result
}

/// Run `body` in a temporary folder that holds only `paths` of `commit`
/// (directories or files; those it lacks are skipped), so a gate that reads
/// anything else from it fails instead of finding a whole project there
/// (issue #1886).
pub(crate) fn with_policy_files<T>(
    root: &Path,
    commit: &str,
    paths: &[String],
    deadline: Instant,
    body: impl FnOnce(&Path) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let own = OwnTempDir::new("policy")?;
    let dir = own.path().join("checkout");
    fs::create_dir(&dir)?;
    let mut args = vec!["ls-tree", "-z", "--name-only", "--full-tree", commit, "--"];
    args.extend(paths.iter().map(String::as_str));
    let there = String::from_utf8(git::output(root, &args, deadline, 128 * 1024)?)?;
    if there.is_empty() {
        return body(&dir);
    }
    let common = git::identity(root, deadline)?.common_dir;
    let common = common
        .to_str()
        .ok_or("the repository's path is not UTF-8")?;
    let (from, source) = (format!("--git-dir={common}"), format!("--source={commit}"));
    let index = own.path().join("index");
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    let mut args = vec![&*from, "--work-tree=.", "--literal-pathspecs", "restore"];
    args.extend([&*source, "--staged", "--worktree", "--"]);
    args.extend(there.split_terminator('\0'));
    let (status, said) = git::network_in((root, &dir), &args, &env, deadline)?;
    if !status.success() {
        return Err(format!(
            "Git could not check the gate's policy out of {commit}. Git said: \"{said}\""
        )
        .into());
    }
    body(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};

    #[test]
    fn a_check_at_its_time_limit_leaves_nothing_running() {
        let own = OwnTempDir::new("limit").unwrap();
        let log = fs::File::create(own.path().join("log")).unwrap();
        let argv = ["sh", "-c", "sleep 30 & echo $! > child; wait"].map(String::from);
        let limit = Duration::from_millis(500);
        let ran = run_command_logged(own.path(), &argv, limit, &log, &[]).unwrap();
        assert_eq!(ran, Ran::Unfinished);
        let child = fs::read_to_string(own.path().join("child")).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let gone = crate::process::bounded::poll_until(until, Duration::from_millis(10), || {
            let asked = Command::new("kill").args(["-0", child.trim()]).output()?;
            Ok((!asked.status.success()).then_some(()))
        });
        assert_eq!(gone.unwrap(), Some(()), "the check's child runs on");
    }

    fn repository() -> (PathBuf, impl Fn(&[&str]) -> String) {
        let repo = std::env::temp_dir().join(format!(
            "ls-integrate-checkout-{:016x}",
            RandomState::new().hash_one(())
        ));
        fs::create_dir(&repo).unwrap();
        let at = repo.clone();
        let git = move |args: &[&str]| {
            let who = [
                "-c",
                "user.name=Dev",
                "-c",
                "user.email=dev@example.invalid",
            ];
            let ran = Command::new("git")
                .arg("-C")
                .arg(&at)
                .args(who)
                .args(args)
                .output();
            let ran = ran.unwrap();
            assert!(ran.status.success(), "git {args:?}");
            String::from_utf8(ran.stdout).unwrap()
        };
        git(&["init", "--quiet"]);
        (repo, git)
    }

    #[test]
    fn a_folder_of_the_persons_that_is_away_stays_known() {
        let (repo, git) = repository();
        git(&["commit", "--quiet", "--allow-empty", "-m", "base"]);
        let away = repo.join("away");
        git(&[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            away.to_str().unwrap(),
        ]);
        fs::rename(&away, repo.join("elsewhere")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        with_checkout(&repo, "HEAD", deadline, |_| Ok(())).unwrap();
        let known = git(&["worktree", "list", "--porcelain"]);
        let _ = fs::remove_dir_all(&repo);
        assert!(known.contains("/away\n"), "{known}");
        assert_eq!(known.matches("worktree ").count(), 2, "{known}");
    }

    #[test]
    fn a_checkout_git_refuses_names_gits_own_reason() {
        let (repo, _) = repository();
        let missing = "1".repeat(40);
        let deadline = Instant::now() + Duration::from_secs(30);
        let refused = with_checkout(&repo, &missing, deadline, |_| -> Result<(), crate::Error> {
            panic!("no checkout to run in")
        });
        let _ = fs::remove_dir_all(&repo);
        let said = refused.unwrap_err().to_string();
        assert!(
            said.contains("Git could not create a temporary checkout"),
            "{said}"
        );
        let git_said = said.split_once("Git said: ").map_or("", |(_, rest)| rest);
        assert!(git_said.contains(&missing), "{said}");
    }
}
