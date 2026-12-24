use super::GIT_BUDGET;
use crate::{Error, checks::integrate, git, git::landing_policy::Policy};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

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

/// The index stays with us and the check gets a copy: what a check tells Git to overlook is
/// overlooked in its copy alone, and nothing has to be read again to know that.
struct Checkout<'a> {
    root: &'a Path,
    dir: PathBuf,
    index: PathBuf,
}

/// A check may write settings too, and the repository's own reach every checkout.
const LOOK_AT_ALL: [&str; 12] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.splitIndex=false",
    "-c",
    "core.sparseCheckout=false",
    "-c",
    "core.trustctime=true",
    "-c",
    "core.checkStat=default",
];

pub(super) fn run<T>(
    own: &Path,
    root: &Path,
    commit: &str,
    body: impl FnOnce(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
    super::disk::has_room(own)?;
    let own = fs::canonicalize(own)?;
    let checkout = Checkout {
        root,
        dir: own.join("checkout"),
        index: own.join("checkout.index"),
    };
    if checkout.reuse(commit).is_err() {
        checkout.make(commit)?;
    }
    body(&checkout.dir)
}

pub(super) fn left(own: &Path, dir: &Path) -> Result<String, Error> {
    let index = own.join("checkout.index");
    let ask = ["status", "--porcelain", "-z", "--no-renames"];
    let index = [("GIT_INDEX_FILE", index.as_os_str())];
    let until = Instant::now() + GIT_BUDGET;
    let args = [&LOOK_AT_ALL, ask.as_slice()].concat();
    let left = git::output_with_env(dir, &args, &index, until, 1 << 20)?;
    let left = String::from_utf8_lossy(&left);
    let names = left.split_terminator('\0').filter_map(|one| one.get(3..));
    let names: Vec<_> = names.map(|one| format!("{one:?}")).collect();
    let first = names.chunks(3).next().unwrap_or_default().join(", ");
    Ok(match names.len() {
        0 => String::new(),
        all => format!(
            ". It passed with {all} changed or new file(s) that main does not hold: {first}"
        ),
    })
}

impl Checkout<'_> {
    fn git(&self, args: &[&str]) -> Result<Vec<u8>, Error> {
        let args = [&LOOK_AT_ALL, args].concat();
        let index = [("GIT_INDEX_FILE", self.index.as_os_str())];
        let until = Instant::now() + GIT_BUDGET;
        Ok(git::output_with_env(&self.dir, &args, &index, until, 8192)?)
    }

    fn make(&self, commit: &str) -> Result<(), Error> {
        let path = self.dir.to_str().ok_or("the path is not UTF-8")?;
        let until = Instant::now() + GIT_BUDGET;
        let remove = ["worktree", "remove", "--force", path];
        let _ = git::run_with_errors(self.root, &remove, &[], until, 8192);
        if self.dir.try_exists()? {
            fs::remove_dir_all(&self.dir)?;
        }
        for left in [self.index.clone(), self.index.with_extension("index.lock")] {
            if left.exists() {
                fs::remove_file(left)?;
            }
        }
        let add = ["worktree", "add", "-q", "-f", "--no-checkout", "--detach"];
        let add = [add.as_slice(), &[path, commit]].concat();
        prepared(git::network(self.root, &add, until)?)?;
        self.puts(commit)
    }

    fn reuse(&self, commit: &str) -> Result<(), Error> {
        let there = git::identity(&self.dir, Instant::now() + GIT_BUDGET)?;
        let ours = git::identity(self.root, Instant::now() + GIT_BUDGET)?;
        if there.root != self.dir || there.common_dir != ours.common_dir || !self.index.exists() {
            return Err("the check's checkout belongs to another repository".into());
        }
        if self.dir.join(".gitmodules").try_exists()?
            || self.git_dir()?.join("config.worktree").try_exists()?
        {
            return Err("a check left submodules or settings of its own".into());
        }
        self.puts(commit)
    }

    fn git_dir(&self) -> Result<PathBuf, Error> {
        let there = fs::read_to_string(self.dir.join(".git"))?;
        let there = there.trim_end().strip_prefix("gitdir: ");
        Ok(self.dir.join(there.ok_or("no Git directory")?))
    }

    fn puts(&self, commit: &str) -> Result<(), Error> {
        let checkout = ["checkout", "--quiet", "--force", "--detach", commit];
        prepared(git::network_in(
            (self.root, &self.dir),
            &[&LOOK_AT_ALL, checkout.as_slice()].concat(),
            &[("GIT_INDEX_FILE", self.index.as_os_str())],
            Instant::now() + GIT_BUDGET,
        )?)?;
        self.git(&["clean", "-ffdxq"])?;
        self.is_exactly(commit)?;
        let theirs = self.git_dir()?.join("index");
        for old in [theirs.with_extension("lock"), theirs.clone()] {
            if old.exists() {
                fs::remove_file(old)?;
            }
        }
        Ok(fs::copy(&self.index, theirs).map(drop)?)
    }

    fn is_exactly(&self, commit: &str) -> Result<(), Error> {
        let status = self.git(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ])?;
        let status = String::from_utf8_lossy(&status);
        let (about, changed): (Vec<_>, Vec<_>) =
            status.lines().partition(|line| line.starts_with("# "));
        if !about.contains(&&*format!("# branch.oid {commit}")) || !changed.is_empty() {
            let root = self.root.display();
            return Err(format!(
                "the check's checkout of {root} is not exactly {commit}; nothing was checked"
            )
            .into());
        }
        Ok(())
    }
}

fn prepared((status, said): (std::process::ExitStatus, String)) -> Result<(), Error> {
    match status.success() {
        true => Ok(()),
        false => Err(format!("Git could not prepare the check's checkout: {said}").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkout_that_differs_after_cleaning_is_refused() {
        let base = std::env::temp_dir().join(format!("ls-checkout-{}", std::process::id()));
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        let base = fs::canonicalize(base).unwrap();
        let until = Instant::now() + GIT_BUDGET;
        let git = |args: &[&str]| git::output(&root, args, until, 8192).unwrap();
        git(&["init", "-q"]);
        fs::write(root.join("a.txt"), "a\n").unwrap();
        git(&["add", "a.txt"]);
        let who = [
            "-c",
            "user.name=Dev",
            "-c",
            "user.email=dev@example.invalid",
        ];
        git(&[&who, ["commit", "-q", "-m", "base"].as_slice()].concat());
        let commit = String::from_utf8(git(&["rev-parse", "HEAD"])).unwrap();
        let checkout = Checkout {
            root: &root,
            dir: base.join("checkout"),
            index: base.join("checkout.index"),
        };
        checkout.make(commit.trim()).unwrap();
        for (file, text) in [("a.txt", "b\n"), ("new.txt", "")] {
            fs::write(checkout.dir.join(file), text).unwrap();
            let refused = checkout.is_exactly(commit.trim()).unwrap_err();
            assert!(refused.to_string().contains("is not exactly"), "{refused}");
            checkout.reuse(commit.trim()).unwrap();
        }
        fs::remove_dir_all(base).unwrap();
    }
}
