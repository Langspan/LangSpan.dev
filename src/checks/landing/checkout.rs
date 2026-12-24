use super::{Check, GIT_BUDGET, Target};
use crate::{Error, checks::integrate, fs::local, git};
use std::{fs, path::Path, time::Instant};

pub(super) fn policy_tree(root: &Path, base: &str) -> Result<String, Error> {
    let spec = format!("{base}^{{tree}}");
    let bytes = git::output(
        root,
        &["rev-parse", "--verify", &spec],
        Instant::now() + GIT_BUDGET,
        128,
    )?;
    Ok(String::from_utf8(bytes)?.trim().to_owned())
}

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
fn policy_paths(
    root: &Path,
    base: &str,
    argv: &[String],
    deadline: Instant,
) -> Result<Vec<String>, Error> {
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
    let listed = crate::git::landing_policy::File::read(root, base, deadline)
        .ok()
        .and_then(|file| file.policy)
        .unwrap_or_default();
    for path in listed {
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

/// Whether a gate of `argv` would run the same policy taken from `a` as
/// from `b`: the same policy paths, each with the same content (or absent
/// from both).
pub(super) fn same_policy(
    root: &Path,
    (a, b): (&str, &str),
    argv: &[String],
    deadline: Instant,
) -> Result<bool, Error> {
    let paths = policy_paths(root, a, argv, deadline)?;
    if paths != policy_paths(root, b, argv, deadline)? {
        return Ok(false);
    }
    let object = |revision: &str, path: &str| {
        git::output(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{revision}:{path}"),
            ],
            deadline,
            128,
        )
        .ok()
    };
    Ok(paths.iter().all(|path| object(a, path) == object(b, path)))
}

fn index_tree(dir: &Path, deadline: Instant) -> Result<String, Error> {
    let bytes = git::output(dir, &["write-tree"], deadline, 128)?;
    Ok(String::from_utf8(bytes)?.trim().to_owned())
}

pub(super) fn run_policy(
    candidate: &Path,
    base: &str,
    argv: &[String],
    limit: std::time::Duration,
    log: &fs::File,
    env: &[(&str, &Path)],
) -> Result<(integrate::Ran, u64), Error> {
    let deadline = Instant::now() + GIT_BUDGET;
    if argv.is_empty() {
        return Err("gate policy has no command".into());
    }
    let paths = policy_paths(candidate, base, argv, deadline)?;
    integrate::with_policy_checkout(candidate, base, &paths, deadline, |policy| {
        if integrate::rehashed_tree(policy, deadline)?.1 != index_tree(policy, deadline)?
            || git::output(
                policy,
                &[
                    "diff",
                    "--cached",
                    "--name-only",
                    "--diff-filter=ACMRT",
                    "HEAD",
                    "--",
                ],
                deadline,
                4096,
            )
            .map_or(true, |changed| !changed.is_empty())
        {
            return Err("the checked-out gate policy differs from the fetched tree".into());
        }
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

pub(super) fn execute(
    state_dir: &Path,
    dir: &Path,
    merged: &integrate::Merged,
    check: &Check,
    before: &str,
    failures: Option<&Path>,
    quarantine: &super::quarantine::Quarantine,
) -> Result<(integrate::Ran, u64), Error> {
    let limit = std::time::Duration::from_secs(check.timeout_s);
    let Some(path) = &check.log else {
        return Ok(integrate::run_command(
            dir,
            &check.argv,
            limit,
            Some(state_dir),
        )?);
    };
    if before != merged.tree {
        super::baseline::empty(path)?;
        return Ok((integrate::Ran::Unfinished, 0));
    }
    if !quarantine.problems.is_empty() {
        return super::quarantine::refuse_before_the_gate(path, quarantine);
    }
    let env: Vec<(&str, &Path)> = failures
        .into_iter()
        .map(|failures| (super::baseline::FAILURES, failures))
        .collect();
    let log = crate::fs::local::private_file(path, true)?;
    log.set_len(0)?;
    if check.baseline {
        let base = merged.inputs.first().ok_or("landing has no policy base")?;
        run_policy(dir, base, &check.argv, limit, &log, &env)
    } else {
        integrate::run_command_logged(dir, &check.argv, limit, &log, &env)
    }
}

pub(super) fn run<T>(
    state_dir: &Path,
    root: &Path,
    target: &Target,
    commit: &str,
    check: &Check,
    body: impl FnOnce(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
    let deadline = Instant::now() + GIT_BUDGET;
    let key = check.log.as_ref().map(|_| {
        crate::ids::wire_id(
            "gate",
            &[
                &root.to_string_lossy(),
                &target.workspace_id,
                &target.remote,
                &target.onto,
            ],
        )
    });
    let state = fs::canonicalize(state_dir)?;
    let Some((cache, _lock)) = super::retention::before_build(&state, key.as_deref())? else {
        return integrate::with_checkout(root, commit, deadline, body);
    };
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
    let path = dir.to_str().ok_or("gate checkout path is not UTF-8")?;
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
