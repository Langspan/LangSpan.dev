use super::GIT_BUDGET;
use crate::{Error, checks::integrate, git, git::landing_policy::Policy};
use std::{fs, path::Path, time::Instant};

/// The word of a gate command that names its script, if it names one.
fn gate_script(argv: &mut [String]) -> Option<&mut String> {
    let (program, words) = argv.split_first_mut()?;
    match Path::new(program.as_str())
        .file_name()
        .and_then(|name| name.to_str())
    {
        Some("sh" | "bash" | "python3") => words
            .iter_mut()
            .find(|arg| !matches!(arg.as_str(), "-I" | "-B" | "-E" | "-u" | "-e" | "-x" | "--"))
            .filter(|arg| !arg.starts_with('-')),
        _ if program.contains('/') => Some(program),
        _ => None,
    }
}

/// What the policy checkout of `base` holds: `.langspan/`, the gate
/// script's own directory (the script alone when it is at the top), and
/// the paths `base`'s `land.json` lists under `policy`.
fn policy_paths(policy: &Policy, argv: &[String]) -> Result<Vec<String>, Error> {
    let mut paths = vec![".langspan".to_owned()];
    let mut argv = argv.to_vec();
    if let Some(script) = gate_script(&mut argv)
        && Path::new(script.as_str()).is_relative()
    {
        let script = script.trim_start_matches("./");
        paths.push(match script.rsplit_once('/') {
            Some((dir, _)) => dir.to_owned(),
            None => script.to_owned(),
        });
    }
    for path in &policy.policy {
        let bad = path.is_empty()
            || path.len() > 1024
            || path.starts_with('/')
            || path.contains('\\')
            || path.split('/').any(|part| part == "..");
        if bad || paths.len() >= 64 {
            return Err(format!(
                ".langspan/land.json lists {path:?} under policy: give at most 63 paths relative to the repository's top, without \"..\""
            )
            .into());
        }
        paths.push(path.trim_end_matches('/').to_owned());
    }
    Ok(paths)
}

pub(super) fn run_policy(
    candidate: &Path,
    (policy, policy_of, base): (&Policy, &str, &str),
    argv: &[String],
    limit: std::time::Duration,
    log: &fs::File,
    env: &[(&str, &Path)],
) -> Result<integrate::Ran, Error> {
    let deadline = Instant::now() + GIT_BUDGET;
    if argv.is_empty() {
        return Err("gate policy has no command".into());
    }
    let paths = policy_paths(policy, argv)?;
    integrate::with_policy_files(candidate, policy_of, &paths, deadline, |policy| {
        let mut argv = argv.to_vec();
        if let Some(script) = gate_script(&mut argv)
            && Path::new(script).is_relative()
        {
            let path = policy.join(&*script).canonicalize()?;
            if !path.starts_with(policy.canonicalize()?) {
                return Err("gate script resolves outside the fetched policy".into());
            }
            *script = path
                .to_str()
                .ok_or("gate script path is not UTF-8")?
                .to_owned();
        }
        let mut env = env.to_vec();
        env.extend([
            ("LANGSPAN_GATE_POLICY", policy),
            ("LANGSPAN_GATE_BASE", Path::new(base)),
        ]);
        integrate::run_command_logged(candidate, &argv, limit, log, &env)
    })
}

pub(super) fn run<T>(
    own: &Path,
    root: &Path,
    commit: &str,
    body: impl FnOnce(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
    super::disk::has_room(own)?;
    let dir = fs::canonicalize(own)?.join("checkout");
    if reuse(root, &dir, commit).is_err() {
        make(root, &dir, commit)?;
    }
    body(&dir)
}

fn command(dir: &Path, args: &[&str]) -> Result<(), Error> {
    let (status, said) = git::network(dir, args, Instant::now() + GIT_BUDGET)?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("Git could not prepare the check's checkout: {said}").into()),
    }
}

fn make(root: &Path, dir: &Path, commit: &str) -> Result<(), Error> {
    let path = dir.to_str().ok_or("the check's checkout is not UTF-8")?;
    let remove = ["worktree", "remove", "--force", path];
    let _ = git::run_with_errors(root, &remove, &[], Instant::now() + GIT_BUDGET, 8192);
    if dir.try_exists()? {
        fs::remove_dir_all(dir)?;
    }
    let add = ["worktree", "add", "-q", "-f", "--detach", path, commit];
    command(root, &add)?;
    is_exactly(root, dir, commit)
}

fn reuse(root: &Path, dir: &Path, commit: &str) -> Result<(), Error> {
    let there = git::identity(dir, Instant::now() + GIT_BUDGET)?;
    let ours = git::identity(root, Instant::now() + GIT_BUDGET)?;
    if there.root != dir || there.common_dir != ours.common_dir {
        return Err("the check's checkout belongs to another repository".into());
    }
    let there = fs::read_to_string(dir.join(".git"))?;
    let git_dir = there
        .trim_end()
        .strip_prefix("gitdir: ")
        .ok_or("no Git directory")?;
    if dir.join(".gitmodules").try_exists()?
        || dir.join(git_dir).join("config.worktree").try_exists()?
    {
        return Err("a check left submodules or settings of its own".into());
    }
    command(dir, &["checkout", "--quiet", "--force", "--detach", commit])?;
    git::output(dir, &["clean", "-ffdxq"], Instant::now() + GIT_BUDGET, 8192)?;
    is_exactly(root, dir, commit)
}

fn is_exactly(root: &Path, dir: &Path, commit: &str) -> Result<(), Error> {
    let deadline = Instant::now() + GIT_BUDGET;
    let status = [
        "status",
        "--porcelain=v2",
        "--branch",
        "--ignored",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ];
    let status = git::output(dir, &status, deadline, 8192)?;
    let status = String::from_utf8_lossy(&status);
    let (about, changed): (Vec<_>, Vec<_>) =
        status.lines().partition(|line| line.starts_with("# "));
    if !about.contains(&&*format!("# branch.oid {commit}")) || !changed.is_empty() {
        let root = root.display();
        return Err(format!(
            "the check's checkout of {root} is not exactly {commit}; nothing was checked"
        )
        .into());
    }
    Ok(())
}
