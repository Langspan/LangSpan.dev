use super::status;
use proptest::{prelude::*, test_runner::FileFailurePersistence};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime},
};

const STATUS: [&str; 6] = [
    "status",
    "--porcelain=v2",
    "--branch",
    "-z",
    "--untracked-files=all",
    "--no-renames",
];

struct Checkout(PathBuf);

impl Checkout {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!("ls-kept-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("state")).unwrap();
        fs::create_dir_all(base.join("work/one/two")).unwrap();
        let checkout = Self(fs::canonicalize(base).unwrap());
        for path in FILES {
            fs::write(checkout.root().join(path), "a\n").unwrap();
        }
        checkout.git(&["init", "-q"]);
        checkout.commit();
        checkout
    }

    fn root(&self) -> PathBuf {
        self.0.join("work")
    }

    fn git(&self, args: &[&str]) {
        Command::new("git")
            .arg("-C")
            .arg(self.root())
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["-c", "core.hooksPath=/dev/null", "commit", "-qm", "c"]);
    }

    fn asked(&self) -> Vec<u8> {
        let (root, state) = (self.root(), self.0.join("state"));
        let deadline = Instant::now() + Duration::from_secs(30);
        status(
            &state,
            (&root, &root.join(".git")),
            &STATUS,
            deadline,
            1 << 20,
        )
        .unwrap()
    }

    fn plain(&self) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(30);
        crate::git::output(&self.root(), &STATUS, deadline, 1 << 20).unwrap()
    }

    /// Every directory as if it last changed long ago, so that Git trusts
    /// what it noted of it.
    fn settle(&self) {
        let then = SystemTime::now() - Duration::from_secs(3600);
        let mut waiting = vec![self.root()];
        while let Some(folder) = waiting.pop() {
            for entry in fs::read_dir(&folder).unwrap().flatten() {
                if entry.path().is_dir() && entry.file_name() != ".git" {
                    waiting.push(entry.path());
                }
            }
            times(&folder, then);
        }
    }

    fn copies(&self) -> Vec<PathBuf> {
        fs::read_dir(self.0.join("state/git-index"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const FILES: [&str; 6] = [
    "a.txt",
    "b.log",
    "one/a.txt",
    "one/c.txt",
    "one/two/a.txt",
    "one/two/d.log",
];
const RULES: [&str; 3] = [".gitignore", "one/.gitignore", ".git/info/exclude"];
const FOLDERS: [&str; 3] = ["one", "one/two", "three/four"];

#[derive(Debug, Clone)]
enum Step {
    Write(&'static str, &'static str),
    /// Same length, and the times it had.
    Swap(&'static str),
    Remove(&'static str),
    Ignore(&'static str, &'static str),
    Folder(&'static str),
    /// A new file, and its directory given the time it had.
    Slip(&'static str, u8),
    Move(&'static str),
    Repository(&'static str),
    /// No longer a repository; its files are this checkout's.
    Absorb(&'static str),
    Git(&'static [&'static str]),
    Commit,
}

fn step() -> impl Strategy<Value = Step> {
    let of = |all: &'static [&'static str]| prop::sample::select(all);
    let text = of(&["a\n", "b\n", "longer\n"]);
    let rules = of(&["", "*.log\n", "two/\n", "!b.log\n", "new*\n"]);
    let commands: &'static [&'static [&'static str]] = &[
        &["add", "-A"],
        &["add", "one"],
        &["reset", "-q"],
        &["reset", "-q", "--hard"],
        &["stash", "-uq"],
        &["stash", "pop", "-q"],
        &["status"],
        &["clean", "-qfd"],
        &["rm", "-q", "--cached", "a.txt"],
        &["update-index", "--assume-unchanged", "one/a.txt"],
        &["config", "core.untrackedCache", "false"],
    ];
    prop_oneof![
        4 => (of(&FILES), text).prop_map(|(path, text)| Step::Write(path, text)),
        2 => of(&FILES).prop_map(Step::Swap),
        2 => of(&FILES).prop_map(Step::Remove),
        2 => (of(&RULES), rules).prop_map(|(path, text)| Step::Ignore(path, text)),
        1 => of(&FOLDERS).prop_map(Step::Folder),
        3 => (of(&FOLDERS), any::<u8>()).prop_map(|(path, n)| Step::Slip(path, n)),
        1 => of(&FOLDERS).prop_map(Step::Move),
        2 => of(&FOLDERS).prop_map(Step::Repository),
        2 => of(&FOLDERS).prop_map(Step::Absorb),
        3 => prop::sample::select(commands).prop_map(Step::Git),
        1 => Just(Step::Commit),
    ]
}

fn times(path: &Path, modified: SystemTime) {
    let _ = fs::File::open(path).and_then(|file| file.set_modified(modified));
}

fn take(checkout: &Checkout, step: &Step) {
    let root = checkout.root();
    let modified = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    match step {
        Step::Write(path, text) | Step::Ignore(path, text) => {
            let _ = fs::write(root.join(path), text);
        }
        Step::Swap(path) => {
            let path = root.join(path);
            if let (Ok(text), Some(then)) = (fs::read_to_string(&path), modified(&path)) {
                fs::write(&path, text.replace('a', "z")).unwrap();
                times(&path, then);
            }
        }
        Step::Remove(path) => {
            let _ = fs::remove_file(root.join(path));
        }
        Step::Folder(path) => {
            let _ = fs::create_dir_all(root.join(path));
        }
        Step::Slip(path, n) => {
            let folder = root.join(path);
            if let Some(then) = modified(&folder) {
                fs::write(folder.join(format!("new{n}")), "n").unwrap();
                times(&folder, then);
            }
        }
        Step::Move(path) => {
            let _ = fs::rename(root.join(path), root.join("moved"));
        }
        Step::Repository(path) => {
            if root.join(path).is_dir() {
                checkout.git(&["init", "-q", path]);
            }
        }
        Step::Absorb(path) => {
            let _ = fs::remove_dir_all(root.join(path).join(".git"));
        }
        Step::Git(args) => checkout.git(args),
        Step::Commit => checkout.commit(),
    }
}

/// What is listed, less the repositories inside: no caller looks at those.
fn listed(printed: &[u8]) -> Vec<String> {
    let nested = |entry: &&[u8]| !(entry.starts_with(b"? ") && entry.ends_with(b"/"));
    let entries = printed.split(|byte| *byte == 0).filter(nested);
    entries
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        max_shrink_iters: 200,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/kept_index.txt"
        )))),
        ..ProptestConfig::default()
    })]

    /// Whatever happened to the checkout, one listing after another.
    #[test]
    fn a_kept_index_answers_as_the_users_own(steps in prop::collection::vec(step(), 1..20)) {
        let checkout = Checkout::new("steps");
        prop_assert_eq!(checkout.asked(), checkout.plain());
        for (at, step) in steps.iter().enumerate() {
            if at % 3 != 0 {
                checkout.settle();
                checkout.asked();
            }
            take(&checkout, step);
            let (asked, plain) = (checkout.asked(), checkout.plain());
            prop_assert_eq!(listed(&asked), listed(&plain),
                "after {:?}", step
            );
        }
    }
}

#[test]
fn a_copy_is_kept_until_the_index_changes_and_the_users_own_is_left_alone() {
    let checkout = Checkout::new("kept");
    let own = checkout.root().join(".git/index");
    let hook = checkout.root().join(".git/hooks/post-index-change");
    let ran = checkout.0.join("ran");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("/usr/bin/false", &hook).unwrap();
    let touch = format!("touch '{}'", ran.display());
    checkout.git(&["config", "hook.mine.event", "post-index-change"]);
    checkout.git(&["config", "hook.mine.command", &touch]);
    checkout.git(&["config", "core.splitIndex", "true"]);
    let _ = fs::remove_file(&ran);
    let before = (
        fs::read(&own).unwrap(),
        fs::metadata(&own).unwrap().modified().unwrap(),
    );
    let around = || fs::read_dir(checkout.root().join(".git")).unwrap().count();
    let entries = around();

    checkout.asked();
    let first = checkout.copies();
    assert_eq!(first.len(), 1, "{first:?}");
    let made = fs::metadata(&first[0]).unwrap().modified().unwrap();
    assert!(
        fs::read(&first[0])
            .unwrap()
            .windows(4)
            .any(|word| word == b"UNTR")
    );
    checkout.asked();
    assert_eq!(checkout.copies(), first);
    assert_eq!(fs::metadata(&first[0]).unwrap().modified().unwrap(), made);
    assert!(!ran.exists());
    assert_eq!(around(), entries);
    let after = (
        fs::read(&own).unwrap(),
        fs::metadata(&own).unwrap().modified().unwrap(),
    );
    assert!(before == after);

    fs::write(checkout.root().join("a.txt"), "other\n").unwrap();
    checkout.commit();
    assert_eq!(checkout.asked(), checkout.plain());
    let second = checkout.copies();
    assert_eq!(second.len(), 1, "{second:?}");
    assert_ne!(second, first);
}

#[test]
fn a_broken_copy_is_not_believed() {
    let checkout = Checkout::new("broken");
    checkout.asked();
    let copy = checkout.copies().remove(0);
    fs::write(&copy, "not an index").unwrap();
    assert_eq!(checkout.asked(), checkout.plain());
}

#[test]
fn a_directory_that_becomes_a_repository_or_stops_being_one_is_seen() {
    let checkout = Checkout::new("absorbed");
    let inner = checkout.root().join("three/four");
    fs::create_dir_all(inner.join("deep")).unwrap();
    for file in ["f", "deep/g"] {
        fs::write(inner.join(file), "f").unwrap();
    }
    checkout.git(&["init", "-q", "three/four"]);
    checkout.settle();
    checkout.asked();
    checkout.settle();
    let nested = checkout.asked();
    assert!(listed(&nested).iter().all(|entry| !entry.contains("three")));
    fs::remove_dir_all(inner.join(".git")).unwrap();
    assert_eq!(listed(&checkout.asked()), listed(&checkout.plain()));
    checkout.settle();
    checkout.asked();
    checkout.git(&["init", "-q", "three/four"]);
    assert_eq!(listed(&checkout.asked()), listed(&checkout.plain()));
}

#[test]
fn hooks_that_make_a_copy_at_once_all_answer_and_leave_one_only_the_user_can_read() {
    use std::os::unix::fs::PermissionsExt;
    let checkout = Checkout::new("at-once");
    fs::write(checkout.root().join("one/new"), "n").unwrap();
    let plain = checkout.plain();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert_eq!(checkout.asked(), plain));
        }
    });
    let copies = checkout.copies();
    assert_eq!(copies.len(), 1, "{copies:?}");
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&copies[0]), 0o600);
    assert_eq!(mode(copies[0].parent().unwrap()), 0o700);
}

#[test]
fn what_a_stopped_hook_or_a_removed_checkout_left_is_never_read_and_goes() {
    let checkout = Checkout::new("left");
    checkout.asked();
    let copy = checkout.copies().remove(0);
    let folder = copy.parent().unwrap().to_owned();
    let half = folder.join("lsh1-index-x.1-0.new");
    let gone = folder.join("lsh1-index-gone.lsh1-stamp-old");
    let recent = folder.join("lsh1-index-other.lsh1-stamp-new");
    fs::create_dir(&half).unwrap();
    fs::write(half.join("index.lock"), "DIRC").unwrap();
    for path in [&gone, &recent] {
        fs::write(path, "DIRC").unwrap();
    }
    let hours = |n: u64| SystemTime::now() - Duration::from_secs(n * 3600);
    times(&half, hours(1));
    times(&gone, hours(25));
    times(&copy, hours(1));
    assert_eq!(checkout.asked(), checkout.plain());
    let mut left = checkout.copies();
    left.sort();
    let mut expected = vec![copy, recent];
    expected.sort();
    assert_eq!(left, expected);
}
