use super::GIT_BUDGET;
use crate::{
    Error, checks::integrate, fs::file_state::read_within, git, git::landing_policy::Policy,
    ids::sha256,
};
use std::{
    collections::HashMap,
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

const LARGEST: u64 = 1 << 30;

pub(super) fn run<T>(
    own: &Path,
    root: &Path,
    commit: &str,
    body: impl FnOnce(&Path) -> Result<T, Error>,
) -> Result<T, Error> {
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
    let (_, left) = at_and_shown(dir, &index, &[])?;
    let names = not_as_when_new(dir, &index, left);
    let names: Vec<_> = names.map(|name| format!("{name:?}")).collect();
    let first = names.chunks(3).next().unwrap_or_default().join(", ");
    Ok(match names.len() {
        0 => String::new(),
        all => format!(
            ". It passed with {all} changed or new file(s) that main does not hold: {first}"
        ),
    })
}

fn at_and_shown(
    dir: &Path,
    index: &Path,
    more: &[&str],
) -> Result<(String, Vec<(String, String)>), Error> {
    let ask = ["status", "--porcelain=v2", "-z", "--no-renames", "--branch"];
    let args = [LOOK_AT_ALL.as_slice(), &ask, more].concat();
    let env = [("GIT_INDEX_FILE", index.as_os_str())];
    let status = git::output_with_env(dir, &args, &env, Instant::now() + GIT_BUDGET, 16 << 20)?;
    let status = String::from_utf8_lossy(&status);
    let (mut at, mut files) = (String::new(), vec![]);
    for one in status.split_terminator('\0') {
        if let Some(about) = one.strip_prefix("# ") {
            at.extend(about.strip_prefix("branch.oid "));
            continue;
        }
        let words = match one.as_bytes().first() {
            Some(b'1') => 9,
            Some(b'u') => 11,
            _ => 2,
        };
        let name = one.splitn(words, ' ').last().unwrap_or(one);
        files.push((one.to_owned(), name.to_owned()));
    }
    Ok((at, files))
}

fn holds(dir: &Path, name: &str, limit: u64) -> Option<String> {
    if let Ok(target) = fs::read_link(dir.join(name)) {
        return Some(format!("link {}", target.display()));
    }
    let bytes = read_within(dir, name, limit)??;
    let digest = sha256::hex(&sha256::digest(&bytes));
    Some(format!("{} {digest}", bytes.len()))
}

fn not_as_when_new(
    dir: &Path,
    index: &Path,
    shown: Vec<(String, String)>,
) -> impl Iterator<Item = String> {
    let kept = fs::read_to_string(index.with_extension("shown")).unwrap_or_default();
    let mut kept = kept.split_terminator('\0');
    let when_new: HashMap<_, _> = std::iter::from_fn(|| kept.next().zip(kept.next()))
        .map(|(one, held)| (one.to_owned(), held.to_owned()))
        .collect();
    let is_as_new = move |one: &str, name: &str| {
        when_new.get(one).is_some_and(|held| {
            let length = held
                .split(' ')
                .next()
                .and_then(|length| length.parse().ok());
            holds(dir, name, length.unwrap_or(0)).as_ref() == Some(held)
        })
    };
    let changed = move |(one, name): &(String, String)| !is_as_new(one, name);
    shown.into_iter().filter(changed).map(|(_, name)| name)
}

impl Checkout<'_> {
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
        self.puts(commit, true)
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
        self.puts(commit, false)
    }

    fn git_dir(&self) -> Result<PathBuf, Error> {
        let there = fs::read_to_string(self.dir.join(".git"))?;
        let there = there.trim_end().strip_prefix("gitdir: ");
        Ok(self.dir.join(there.ok_or("no Git directory")?))
    }

    fn puts(&self, commit: &str, is_new: bool) -> Result<(), Error> {
        let many = ["-c", "checkout.workers=8"];
        let checkout = ["checkout", "--quiet", "--force", "--detach", commit];
        prepared(git::network_in(
            (self.root, &self.dir),
            &[&LOOK_AT_ALL, many.as_slice(), &checkout].concat(),
            &[("GIT_INDEX_FILE", self.index.as_os_str())],
            Instant::now() + GIT_BUDGET,
        )?)?;
        let clean = [&LOOK_AT_ALL, ["clean", "-ffdxq"].as_slice()].concat();
        let index = [("GIT_INDEX_FILE", self.index.as_os_str())];
        git::output_with_env(&self.dir, &clean, &index, Instant::now() + GIT_BUDGET, 8192)?;
        self.is_exactly(commit, is_new)?;
        let theirs = self.git_dir()?.join("index");
        for old in [theirs.with_extension("lock"), theirs.clone()] {
            if old.exists() {
                fs::remove_file(old)?;
            }
        }
        Ok(fs::copy(&self.index, theirs).map(drop)?)
    }

    fn is_exactly(&self, commit: &str, is_new: bool) -> Result<(), Error> {
        let all = [
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ];
        let (at, files) = at_and_shown(&self.dir, &self.index, &all)?;
        if is_new && !files.is_empty() {
            self.has_two_names_for_one_file()?;
        }
        let is_shown = |(one, _): &(String, String)| one.starts_with("1 .M ");
        let only_changed = files.iter().all(is_shown);
        if is_new {
            let held = files.iter().filter_map(|(one, name)| {
                let held = holds(&self.dir, name, LARGEST)?;
                Some(format!("{one}\0{held}\0"))
            });
            fs::write(self.index.with_extension("shown"), held.collect::<String>())?;
        }
        let is_as_new = || {
            not_as_when_new(&self.dir, &self.index, files)
                .next()
                .is_none()
        };
        if at == commit && (is_new && only_changed || is_as_new()) {
            return Ok(());
        }
        let root = self.root.display();
        Err(
            format!("the check's checkout of {root} is not exactly {commit}; nothing was checked")
                .into(),
        )
    }

    fn has_two_names_for_one_file(&self) -> Result<(), Error> {
        let index = [("GIT_INDEX_FILE", self.index.as_os_str())];
        let until = Instant::now() + GIT_BUDGET;
        let all = git::output_with_env(&self.dir, &["ls-files", "-z"], &index, until, 1 << 28)?;
        let all = String::from_utf8_lossy(&all);
        let mut seen = HashMap::new();
        for name in all.split_terminator('\0') {
            if let Some(other) = seen.insert(name.to_lowercase(), name)
                && other != name
                && is_one_file(&self.dir.join(other), &self.dir.join(name))
            {
                return Err(format!("{other} and {name} are one file on this disk").into());
            }
        }
        Ok(())
    }
}

fn is_one_file(one: &Path, other: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let file = |path: &Path| {
        let file = fs::symlink_metadata(path).ok()?;
        Some((file.dev(), file.ino()))
    };
    file(one).is_some_and(|one| file(other) == Some(one))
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
    use std::time::{Duration, SystemTime};

    fn world(name: &str) -> (PathBuf, impl Fn(&[&str]) -> String) {
        let base = std::env::temp_dir().join(format!("ls-{name}-{}", std::process::id()));
        fs::create_dir_all(base.join("root")).unwrap();
        let base = fs::canonicalize(base).unwrap();
        let root = base.join("root");
        let git = move |args: &[&str]| {
            let who = [
                "-c",
                "user.name=Dev",
                "-c",
                "user.email=dev@example.invalid",
            ];
            let until = Instant::now() + GIT_BUDGET;
            let said = git::output(&root, &[&who, args].concat(), until, 8192).unwrap();
            String::from_utf8(said).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        (base, git)
    }

    fn checkout<'a>(base: &Path, root: &'a Path) -> Checkout<'a> {
        Checkout {
            root,
            dir: base.join("checkout"),
            index: base.join("checkout.index"),
        }
    }

    #[test]
    fn a_checkout_that_differs_after_cleaning_is_refused() {
        let (base, git) = world("checkout");
        let root = base.join("root");
        fs::write(root.join("a.txt"), "a\n").unwrap();
        fs::write(root.join("old.txt"), "a\r\n").unwrap();
        git(&["add", "."]);
        fs::write(root.join(".gitattributes"), "*.txt text\n").unwrap();
        git(&["add", ".gitattributes"]);
        git(&["commit", "-q", "-m", "base"]);
        let commit = git(&["rev-parse", "HEAD"]);
        let checkout = checkout(&base, &root);
        checkout.make(&commit).unwrap();
        assert_eq!(left(&base, &checkout.dir).unwrap(), "");
        for (file, text) in [("a.txt", "b\n"), ("old.txt", "b\r\n"), ("new.txt", "")] {
            fs::write(checkout.dir.join(file), text).unwrap();
            let refused = checkout.is_exactly(&commit, false).unwrap_err();
            assert!(refused.to_string().contains("is not exactly"), "{refused}");
            let named = left(&base, &checkout.dir).unwrap();
            assert!(named.ends_with(&format!(": {file:?}")), "{named}");
            checkout.reuse(&commit).unwrap();
            assert_eq!(left(&base, &checkout.dir).unwrap(), "");
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn what_a_check_leaves_is_named_and_not_read() {
        let (base, git) = world("unread");
        let root = base.join("root");
        git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        let commit = git(&["rev-parse", "HEAD"]);
        let checkout = checkout(&base, &root);
        checkout.make(&commit).unwrap();
        let file = fs::File::create(checkout.dir.join("new.txt")).unwrap();
        file.set_len(10).unwrap();
        let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let times = fs::FileTimes::new().set_accessed(long_ago);
        file.set_times(times).unwrap();
        let named = left(&base, &checkout.dir).unwrap();
        assert!(named.ends_with(": \"new.txt\""), "{named}");
        let read = file.metadata().unwrap().accessed().unwrap();
        assert_eq!(read, long_ago);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn what_a_filter_writes_is_not_held_against_a_check() {
        let (base, git) = world("filter");
        let root = base.join("root");
        fs::write(root.join(".gitattributes"), "*.txt filter=stamp\n").unwrap();
        fs::write(root.join("a.txt"), "a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        git(&["config", "filter.stamp.smudge", "cat; echo $$"]);
        let commit = git(&["rev-parse", "HEAD"]);
        let checks = |body: &dyn Fn(&Path)| {
            run(&base, &root, &commit, |dir| {
                body(dir);
                left(&base, dir)
            })
        };
        for _ in 0..2 {
            assert_eq!(checks(&|_| ()).unwrap(), "");
        }
        let named = checks(&|dir| fs::write(dir.join("a.txt"), "b\n").unwrap()).unwrap();
        assert!(named.ends_with(": \"a.txt\""), "{named}");
        assert_eq!(checks(&|_| ()).unwrap(), "");
        fs::remove_dir_all(base).unwrap();
    }
}
