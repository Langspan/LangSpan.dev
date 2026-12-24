//! Checks bound to exact trees, combining branches without a working tree,
//! and landing a result that has current evidence. Every Git write here is
//! an object, a ref under `refs/langspan/`, or a temporary detached worktree
//! in the system temporary directory. The owner's working tree, index, HEAD
//! and branches are never changed. See ADR 0007.
//!
//! The one exception is `catch_up`, which the owner runs to bring the
//! checkout's own branch, index and files up to date (issue #728).

mod transport;
pub(crate) use transport::{push_candidate, remote_tip};

pub mod catch_up;
mod working_tree;
pub(crate) use working_tree::rehashed_tree;
pub use working_tree::working_tree;

use crate::git::oid::Oid;
use crate::{git, git::revision, process::group::ProcessGroup};
use std::{
    collections::BTreeMap,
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
/// process: the daemon's automatic checks run on several threads.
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

enum TreeMerge {
    Clean(String),
    Conflict(String, Vec<String>, BTreeMap<String, Vec<String>>),
}

fn raw_merge_tree(
    root: &Path,
    extra: &[&str],
    sides: [&str; 2],
    max_bytes: usize,
    deadline: Instant,
) -> Result<Option<TreeMerge>, crate::Error> {
    let mut args = git::MERGE_SETTINGS.to_vec();
    args.extend(["merge-tree", "--write-tree", "--name-only", "-z"]);
    args.extend_from_slice(extra);
    args.extend(sides);
    let (status, output) = git::run_with_env(root, &args, &[], deadline, max_bytes)?;
    let output = String::from_utf8(output).map_err(|_| "Git output is not UTF-8")?;
    let mut fields = output.split('\0');
    let tree = oid(fields.next().unwrap_or_default().to_owned());
    match status.code() {
        Some(0) => Ok(Some(TreeMerge::Clean(tree?))),
        Some(1) => {
            let paths = fields
                .by_ref()
                .take_while(|f| !f.is_empty())
                .map(str::to_owned)
                .collect();
            Ok(Some(TreeMerge::Conflict(
                tree?,
                paths,
                conflict_kinds(fields),
            )))
        }
        _ => Ok(None),
    }
}

const SIDE_WINS_LISTING: usize = 4 * 1024 * 1024;

/// The merge of `theirs`, the incoming upstream, into `head` where it wins
/// each conflict between their commits (`catch-up --upstream-wins`): Git's
/// `-X theirs` for content, and its version (or its deletion) for a change
/// against a deletion.
/// Any other kind of conflict, such as a rename against a rename, stays a
/// conflict.
pub(crate) fn upstream_wins(
    root: &Path,
    head: &str,
    theirs: &str,
    deadline: Instant,
) -> Result<Merge, crate::Error> {
    let (tree, paths, kinds) = match raw_merge_tree(
        root,
        &["-X", "theirs"],
        [head, theirs],
        SIDE_WINS_LISTING,
        deadline,
    )? {
        Some(TreeMerge::Clean(tree)) => return Ok(Merge::Clean(tree)),
        Some(TreeMerge::Conflict(t, p, k)) => (t, p, k),
        None => {
            return Err(format!("Git could not combine {theirs}; nothing was changed").into());
        }
    };
    let settled = |path: &String| {
        kinds
            .get(path)
            .is_some_and(|ks| ks.iter().all(|k| k == "modify/delete"))
    };
    if !paths.iter().all(settled) {
        let paths = paths.into_iter().filter(|p| !settled(p)).collect();
        return Ok(Merge::Conflict(paths));
    }
    let temp = OwnTempDir::new("side-wins")?;
    let index = temp.path().join("index");
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    let result = (|| -> Result<String, crate::Error> {
        let run = |args: &[&str]| -> Result<Vec<u8>, crate::Error> {
            let (status, out) = git::run_with_env(root, args, &env, deadline, SIDE_WINS_LISTING)?;
            if status.success() {
                Ok(out)
            } else {
                Err(format!(
                    "Git could not settle the conflict with {theirs} (git {}); nothing was changed",
                    args.first().unwrap_or(&"")
                )
                .into())
            }
        };
        run(&["read-tree", &tree])?;
        for path in &paths {
            let listed = run(&["ls-tree", "-z", theirs, "--", path])?;
            let listed = String::from_utf8_lossy(&listed);
            let mut words = listed.split(['\t', ' ']);
            match (words.next(), words.next(), words.next()) {
                (Some(mode), Some("blob"), Some(id)) if !mode.is_empty() => {
                    run(&[
                        "update-index",
                        "--add",
                        "--cacheinfo",
                        &format!("{mode},{id},{path}"),
                    ])?;
                }
                _ => {
                    run(&["update-index", "--force-remove", "--", path])?;
                }
            }
        }
        let written = run(&["write-tree"])?;
        Ok(oid(String::from_utf8_lossy(&written).trim().to_owned())?)
    })();
    drop(temp);
    Ok(Merge::Clean(result?))
}

fn merge_tree(root: &Path, ours: &str, theirs: &str, deadline: Instant) -> Result<Merge, String> {
    match raw_merge_tree(root, &[], [ours, theirs], 1024 * 1024, deadline)
        .map_err(|e| e.to_string())?
    {
        Some(TreeMerge::Clean(tree)) => Ok(Merge::Clean(tree)),
        Some(TreeMerge::Conflict(_, mut paths, _)) => {
            paths.truncate(CONFLICT_PATHS);
            Ok(Merge::Conflict(paths))
        }
        None => Err(format!("Git could not combine {theirs}")),
    }
}

/// Git's conflict type per path, from `merge-tree -z` messages, keeping only
/// conflicts (`CONFLICT (contents)` becomes `contents`).
fn conflict_kinds<'a>(mut fields: impl Iterator<Item = &'a str>) -> BTreeMap<String, Vec<String>> {
    let mut kinds = BTreeMap::<String, Vec<String>>::new();
    while let Some(count) = fields.next().and_then(|c| c.parse::<usize>().ok()) {
        let paths: Vec<&str> = fields.by_ref().take(count).collect();
        let (Some(kind), Some(_message)) = (fields.next(), fields.next()) else {
            break;
        };
        let Some(kind) = kind
            .strip_prefix("CONFLICT (")
            .and_then(|k| k.strip_suffix(')'))
        else {
            continue;
        };
        for path in paths {
            let known = kinds.entry(path.to_owned()).or_default();
            if !known.iter().any(|k| k == kind) && known.len() < 4 {
                known.push(kind.chars().take(40).collect());
            }
        }
    }
    kinds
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

/// Run the owner's check command in `dir`, without a shell, and return its
/// combined output as well, passed on to standard error as it comes: `None`
/// when it was longer than `test_output::MAX_OUTPUT_BYTES`, or did not end
/// within a second of the command's process group.
pub fn run_command_reading(
    dir: &Path,
    argv: &[String],
    limit: Duration,
) -> Result<(Ran, u64, Option<Vec<u8>>), String> {
    run_reading(dir, argv, limit)
}

fn run_reading(
    dir: &Path,
    argv: &[String],
    limit: Duration,
) -> Result<(Ran, u64, Option<Vec<u8>>), String> {
    use std::io::{Read, Write};
    let pipe_err = |e| format!("cannot create a pipe for the check's output: {e}");
    let (mut reader, writer) = std::io::pipe().map_err(pipe_err)?;
    let error_writer = writer.try_clone().map_err(pipe_err)?;
    let started = Instant::now();
    let (mut child, group) = spawn_group(dir, argv, &[], writer.into(), error_writer.into())
        .map_err(|e| e.to_string())?;
    let (done, read) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
    let reading = std::thread::Builder::new()
        .name("langspan-check-output".into())
        .spawn(move || {
            let mut kept = Some(Vec::new());
            let mut buffer = [0_u8; 8192];
            let mut stderr = std::io::stderr();
            while let Ok(count) = reader.read(&mut buffer)
                && count > 0
            {
                let Some(got) = buffer.get(..count) else {
                    break;
                };
                let _ = stderr.write_all(got);
                if let Some(bytes) = &mut kept {
                    bytes.extend_from_slice(got);
                    if bytes.len() > crate::checks::test_output::MAX_OUTPUT_BYTES {
                        kept = None;
                    }
                }
            }
            let _ = done.send(kept);
        });
    if let Err(error) = reading {
        let _ = child.kill();
        let _ = child.wait();
        let _ = group.kill();
        return Err(format!("cannot read the check's output: {error}"));
    }
    let (ran, duration_ms) =
        wait_bounded(&mut child, &group, started, limit).map_err(|e| e.to_string())?;
    let output = read.recv_timeout(Duration::from_secs(1)).ok().flatten();
    Ok((ran, duration_ms, output))
}

pub(crate) const NOTED: &str = "LANGSPAN_CHECK_NOTED";

/// As [`run_command`], with its combined output written to `log` instead
/// of standard error, for `land COMMIT...` (issue #725), and `env` added to
/// its environment.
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
    Ok(wait_bounded(&mut child, &group, started, limit)?.0)
}

/// Wait for `child` until `limit` has passed since `started`, then stop
/// its whole process group: whatever it left running, on time-out or after
/// a normal exit, would go on changing the tree after its result was taken.
fn wait_bounded(
    child: &mut Child,
    group: &ProcessGroup,
    started: Instant,
    limit: Duration,
) -> std::io::Result<(Ran, u64)> {
    let ran = loop {
        match child.try_wait()? {
            Some(status) => break status.code().map(Ran::Exited).unwrap_or(Ran::Unfinished),
            None if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                break Ran::Unfinished;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let _ = group.kill();
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok((ran, duration_ms))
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
    let _ = git::run_network(root, &["worktree", "prune"], removal);
    result
}

/// Run `body` in a temporary checkout of `commit` that holds only
/// `paths` (directories or files; those `commit` lacks are skipped), so a
/// gate that reads anything else from it fails instead of finding a whole
/// project there (issue #1886).
pub(crate) fn with_policy_checkout<T>(
    root: &Path,
    commit: &str,
    paths: &[String],
    deadline: Instant,
    body: impl FnOnce(&Path) -> Result<T, crate::Error>,
) -> Result<T, crate::Error> {
    let own = OwnTempDir::new("policy")?;
    let dir = own.path().join("checkout");
    let path = dir.to_str().ok_or("temporary directory is not UTF-8")?;
    let added = git::network(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            "--no-checkout",
            "--quiet",
            path,
            commit,
        ],
        deadline,
    );
    let result = match added {
        Ok((status, _)) if status.success() => (|| {
            let source = format!("--source={commit}");
            let mut args = vec!["restore", &source, "--staged", "--worktree", "--"];
            let present = |path: &&String| {
                let object = format!("{commit}:{path}");
                git::output(root, &["cat-file", "-e", &object], deadline, 0).is_ok()
            };
            let specs: Vec<String> = paths
                .iter()
                .filter(present)
                .map(|p| format!(":(literal){p}"))
                .collect();
            if specs.is_empty() {
                return body(&dir);
            }
            args.extend(specs.iter().map(String::as_str));
            let (status, said) = git::network(&dir, &args, deadline)?;
            if !status.success() {
                return Err(format!(
                    "Git could not check the gate's policy out of {commit}. Git said: \"{said}\""
                )
                .into());
            }
            body(&dir)
        })(),
        Ok((_, said)) => Err(format!(
            "Git could not create a temporary checkout of the gate's policy. Git said: \"{said}\""
        )
        .into()),
        Err(e) => Err(e.into()),
    };
    let removal = Instant::now() + Duration::from_secs(30);
    let _ = git::run_network(root, &["worktree", "remove", "--force", path], removal);
    drop(own);
    let _ = git::run_network(root, &["worktree", "prune"], removal);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, RandomState};

    #[test]
    fn a_checkout_git_refuses_names_gits_own_reason() {
        let repo = std::env::temp_dir().join(format!(
            "ls-integrate-checkout-{:016x}",
            RandomState::new().hash_one(())
        ));
        fs::create_dir(&repo).unwrap();
        let git = |args: &[&str]| {
            let ran = Command::new("git").arg("-C").arg(&repo).args(args).output();
            assert!(ran.unwrap().status.success(), "git {args:?}");
        };
        git(&["init", "--quiet"]);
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
