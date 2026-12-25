use super::status;
use proptest::{prelude::*, test_runner::FileFailurePersistence};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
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
        self.asked_at(&self.root(), &self.root().join(".git"))
    }

    fn asked_at(&self, root: &Path, git_dir: &Path) -> Vec<u8> {
        self.asked_as(super::Copy::Make, root, git_dir)
    }

    fn asked_as(&self, copy: super::Copy, root: &Path, git_dir: &Path) -> Vec<u8> {
        self.listing(copy, root, git_dir).bytes
    }

    fn listing(&self, copy: super::Copy, root: &Path, git_dir: &Path) -> super::Listing {
        let state = self.0.join("state");
        let deadline = Instant::now() + Duration::from_secs(30);
        status(copy, &state, (root, git_dir), &STATUS, deadline, 1 << 20).unwrap()
    }

    fn answer_of_the_copy(&self) -> Option<Vec<u8>> {
        let (state, root) = (self.0.join("state"), self.root());
        let places = (&*state, &*root, &*root.join(".git"));
        let deadline = Instant::now() + Duration::from_secs(30);
        super::unix::status(super::Copy::Find, places, &STATUS, deadline, 1 << 20)
            .unwrap()
            .map(|listing| listing.bytes)
    }

    fn plain(&self) -> Vec<u8> {
        plain_at(&self.root())
    }

    fn agrees(&self, told: &str) {
        for _ in 0..2 {
            assert_eq!(listed(&self.asked()), listed(&self.plain()), "{told}");
            self.settle();
        }
    }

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

    fn keeps(&self) -> Result<bool, crate::git::GitError> {
        let by = Instant::now() + Duration::from_secs(30);
        crate::shell::keep_a_copy(&self.0.join("state"), &self.root(), by)
    }

    fn copies(&self) -> Vec<PathBuf> {
        fs::read_dir(self.0.join("state/git-index"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}

fn plain_at(root: &Path) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(30);
    crate::git::output(root, &STATUS, deadline, 1 << 20).unwrap()
}

fn second() -> u64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs()
}

/// Linux dates files by a clock that is up to one tick (10 ms) behind.
fn next_second() {
    const BEHIND: Duration = Duration::from_millis(20);
    let now = second();
    while second() == now {
        let passed = SystemTime::UNIX_EPOCH.elapsed().unwrap().subsec_nanos();
        let left = Duration::from_nanos(u64::from(1_000_000_000 - passed));
        crate::process::bounded::wait_for_deadline(Instant::now() + left + BEHIND);
    }
}

fn has_the_cache(copy: &Path) -> bool {
    let bytes = fs::read(copy).unwrap();
    bytes.windows(4).any(|word| word == b"UNTR")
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
    Swap(&'static str),
    Remove(&'static str),
    Ignore(&'static str, &'static str),
    Folder(&'static str),
    Slip(&'static str, u8),
    Move(&'static str),
    Repository(&'static str),
    Absorb(&'static str),
    Git(&'static [&'static str]),
    Commit,
    Wait,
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
        1 => Just(Step::Wait),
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
        Step::Wait => next_second(),
    }
}

fn listed(printed: &[u8]) -> Vec<String> {
    let nested = |entry: &&[u8]| !(entry.starts_with(b"? ") && entry.ends_with(b"/"));
    let entries = printed.split(|byte| *byte == 0).filter(nested);
    entries
        .map(|entry| String::from_utf8_lossy(entry).into_owned())
        .collect()
}

fn found() -> Vec<Vec<Step>> {
    vec![
        vec![
            Step::Move("three/four"),
            Step::Remove("one/two/d.log"),
            Step::Remove("b.log"),
            Step::Ignore(".git/info/exclude", "two/\n"),
            Step::Folder("three/four"),
            Step::Git(&["add", "one"]),
            Step::Repository("three/four"),
            Step::Slip("one", 187),
            Step::Slip("three/four", 20),
            Step::Remove("one/a.txt"),
            Step::Write("a.txt", "b\n"),
            Step::Write("a.txt", "a\n"),
            Step::Write("one/two/a.txt", "longer\n"),
            Step::Repository("one"),
            Step::Write("one/c.txt", "longer\n"),
            Step::Write("one/two/d.log", "longer\n"),
        ],
        vec![
            Step::Slip("one/two", 3),
            Step::Absorb("three/four"),
            Step::Absorb("one/two"),
            Step::Git(&["clean", "-qfd"]),
            Step::Ignore(".git/info/exclude", "!b.log\n"),
            Step::Slip("one/two", 172),
            Step::Commit,
            Step::Repository("one"),
            Step::Remove("one/two/a.txt"),
            Step::Git(&["add", "-A"]),
            Step::Commit,
            Step::Remove("a.txt"),
            Step::Slip("one/two", 91),
            Step::Move("one/two"),
            Step::Move("one/two"),
            Step::Write("one/a.txt", "b\n"),
            Step::Write("a.txt", "longer\n"),
            Step::Swap("one/two/a.txt"),
            Step::Slip("one/two", 32),
        ],
        vec![
            Step::Swap("one/two/a.txt"),
            Step::Git(&["add", "-A"]),
            Step::Remove("one/c.txt"),
            Step::Swap("one/two/d.log"),
            Step::Slip("one", 61),
            Step::Absorb("one/two"),
            Step::Ignore(".git/info/exclude", "*.log\n"),
            Step::Git(&["reset", "-q"]),
            Step::Swap("one/two/d.log"),
            Step::Swap("b.log"),
            Step::Absorb("one/two"),
            Step::Absorb("three/four"),
            Step::Swap("a.txt"),
            Step::Folder("one"),
            Step::Repository("one/two"),
        ],
    ]
}

/// How many answers came from a copy, if every answer was right.
fn follow(checkout: &Checkout, steps: &[Step]) -> Result<usize, String> {
    let mut from_copies = 0;
    let same = |asked: &[u8], step: Option<&Step>| {
        let (asked, plain) = (listed(asked), listed(&checkout.plain()));
        let told = || format!("after {step:?} of {steps:?}: {asked:?}, not {plain:?}");
        (asked == plain).then_some(()).ok_or_else(told)
    };
    same(&checkout.asked(), None)?;
    for (at, step) in steps.iter().enumerate() {
        if at % 3 != 0 {
            checkout.settle();
            checkout.asked();
        }
        take(checkout, step);
        let copied = checkout.answer_of_the_copy();
        from_copies += usize::from(copied.is_some());
        same(&copied.unwrap_or_else(|| checkout.asked()), Some(step))?;
    }
    Ok(from_copies)
}

fn each<T: Sync, R: Send>(all: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mine = std::iter::from_fn(|| all.get(next.fetch_add(1, Ordering::Relaxed)));
        mine.map(&work).collect::<Vec<_>>()
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8).map(|_| scope.spawn(run)).collect();
        let done = workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap());
        done.collect()
    })
}

/// All histories wait for the same second.
fn follow_all(histories: &[Vec<Step>]) -> Result<usize, String> {
    let numbered: Vec<_> = histories.iter().enumerate().collect();
    let ready = each(&numbered, |(n, steps)| {
        let checkout = Checkout::new(&format!("steps-{n}"));
        checkout.settle();
        (checkout, *steps)
    });
    next_second();
    let done = each(&ready, |(checkout, steps)| follow(checkout, steps));
    done.into_iter().sum()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 1,
        max_shrink_iters: 200,
        max_shrink_time: 20_000,
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/kept_index.txt"
        )))),
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_kept_index_answers_as_the_users_own(
        histories in prop::collection::vec(prop::collection::vec(step(), 1..20), 24)
    ) {
        let all: Vec<_> = found().into_iter().chain(histories).collect();
        let from_copies = follow_all(&all).map_err(TestCaseError::fail)?;
        prop_assert!(from_copies >= 24, "{from_copies} answers from a copy");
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
    assert!(has_the_cache(&first[0]));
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
    next_second();
    checkout.asked();
    assert_eq!(checkout.copies().len(), 1);
    checkout.settle();
    let nested = checkout.asked();
    assert!(listed(&nested).iter().all(|entry| !entry.contains("three")));
    fs::remove_dir_all(inner.join(".git")).unwrap();
    assert_eq!(listed(&checkout.asked()), listed(&checkout.plain()));
    checkout.settle();
    next_second();
    checkout.asked();
    assert_eq!(checkout.copies().len(), 1);
    checkout.git(&["init", "-q", "three/four"]);
    assert_eq!(listed(&checkout.asked()), listed(&checkout.plain()));
}

fn files_after_a_command(checkout: &Checkout) -> Vec<String> {
    let (state, deadline) = (
        checkout.0.join("state"),
        Instant::now() + Duration::from_secs(30),
    );
    let seen = crate::shell::snapshot::snapshot(&state, &checkout.root(), deadline).unwrap();
    seen.files.into_keys().collect()
}

#[test]
fn a_repository_that_comes_or_goes_between_two_looks_hides_and_invents_no_file() {
    let checkout = Checkout::new("between-looks");
    let root = checkout.root();
    let looked_at = || {
        checkout.settle();
        next_second();
        files_after_a_command(&checkout);
        assert_eq!(checkout.copies().len(), 1);
    };
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    checkout.commit();
    for folder in ["comes", "goes", "bare", "ignored"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    for file in ["comes/f", "goes/f", "ignored/f.log"] {
        fs::write(root.join(file), "f").unwrap();
    }
    checkout.git(&["init", "-q", "goes"]);
    looked_at();
    assert_eq!(files_after_a_command(&checkout), ["comes/f"]);

    for folder in ["comes", "bare", "ignored"] {
        checkout.git(&["init", "-q", folder]);
    }
    fs::remove_dir_all(root.join("goes/.git")).unwrap();
    assert_eq!(files_after_a_command(&checkout), ["goes/f"]);

    checkout.git(&["init", "-q", "one"]);
    checkout.git(&["rm", "-q", "-r", "--cached", "one"]);
    looked_at();
    checkout.git(&["reset", "-q"]);
    fs::write(root.join("one/a.txt"), "changed\n").unwrap();
    fs::write(root.join("one/new"), "new\n").unwrap();
    let found = files_after_a_command(&checkout);
    assert_eq!(found, ["goes/f", "one/a.txt", "one/new"]);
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
    checkout.keeps().unwrap();
    assert_eq!(checkout.asked(), checkout.plain());
    let mut left = checkout.copies();
    left.sort();
    let mut expected = vec![copy, recent];
    expected.sort();
    assert_eq!(left, expected);
}

#[test]
fn a_copy_git_did_not_write_is_not_kept() {
    let checkout = Checkout::new("unwritten");
    let folder = checkout.0.join("state/git-index");
    let index = checkout.root().join(".git/index");
    let found = fs::symlink_metadata(&index).unwrap();
    let source = super::unix::Source { index, found };
    let making = super::unix::Making::new(&folder, "c", &source, SystemTime::now()).unwrap();
    making.publish(&folder.join("kept"), Some(20));
    assert!(!folder.join("kept").exists());
}

#[test]
fn a_copy_is_judged_by_the_earlier_of_two_clocks() {
    for (behind, expected) in [(true, false), (false, true)] {
        let checkout = Checkout::new("clocks");
        checkout.settle();
        next_second();
        let half = Duration::from_secs(1800);
        let clock = if behind {
            SystemTime::now() - half
        } else {
            SystemTime::now() + half
        };
        let folder = checkout.0.join("state/git-index");
        let index = checkout.root().join(".git/index");
        let found = fs::symlink_metadata(&index).unwrap();
        let source = super::unix::Source { index, found };
        let making = super::unix::Making::new(&folder, "c", &source, clock).unwrap();
        let cached = ["-c", "core.untrackedCache=true"];
        let show = ["-c", "status.showUntrackedFiles=all", "status"];
        let asked = Command::new("git")
            .args(cached.iter().chain(&show))
            .current_dir(checkout.root())
            .env("GIT_INDEX_FILE", making.index())
            .output()
            .unwrap();
        assert!(asked.status.success(), "{asked:?}");
        assert!(has_the_cache(&making.index()));
        let result = making.publish(&folder.join("kept"), Some(20));
        assert_eq!(matches!(result, super::unix::Publication::TooSoon), behind);
        assert_eq!(folder.join("kept").exists(), expected, "behind: {behind}");
    }
}

#[test]
fn an_index_of_an_unknown_version_or_in_two_parts_is_not_judged() {
    use super::super::index_times::settled;
    let checkout = Checkout::new("unknown");
    let own = checkout.root().join(".git/index");
    checkout.git(&["config", "core.untrackedCache", "true"]);
    checkout.git(&["config", "status.showUntrackedFiles", "all"]);
    checkout.git(&["status"]);
    let index = fs::read(&own).unwrap();
    assert_eq!(settled(&index, 20, u32::MAX), Some(true));
    for version in [0, 1, 5, u32::MAX] {
        let mut other = index.clone();
        other[4..8].copy_from_slice(&version.to_be_bytes());
        assert_eq!(settled(&other, 20, u32::MAX), None, "version {version}");
    }
    checkout.git(&["update-index", "--split-index"]);
    checkout.git(&["status"]);
    let split = fs::read(&own).unwrap();
    for part in [b"link", b"UNTR"] {
        assert!(split.windows(4).any(|word| word == part));
    }
    assert_eq!(settled(&split, 20, u32::MAX), None, "split");
}

const CHILD: &str = "LS_KEPT_INDEX_TEST_CHILD";

/// Run by `an_inherited_refusal_of_optional_locks_hides_no_change`.
#[test]
fn copies_hold_the_cache_in_this_environment() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let checkout = Checkout::new("no-locks");
    checkout.asked();
    let copies = checkout.copies();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(has_the_cache(&copies[0]));
    fs::write(checkout.root().join("a.txt"), "z\n").unwrap();
    assert_eq!(checkout.asked(), checkout.plain());
}

#[test]
fn an_inherited_refusal_of_optional_locks_hides_no_change() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "shell::kept_index::tests::copies_hold_the_cache_in_this_environment",
        ])
        .env(CHILD, "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_time_put_back_hides_nothing_when_the_user_ignores_change_times() {
    let checkout = Checkout::new("trustctime");
    checkout.git(&["config", "core.trustctime", "false"]);
    checkout.git(&["config", "core.checkStat", "minimal"]);
    fs::write(checkout.root().join("one/old1"), "n").unwrap();
    checkout.settle();
    next_second();
    checkout.asked();
    assert_eq!(checkout.copies().len(), 1);
    let folder = checkout.root().join("one");
    let then = fs::metadata(&folder).unwrap().modified().unwrap();
    next_second();
    fs::rename(folder.join("old1"), folder.join("new1")).unwrap();
    times(&folder, then);
    let seen = String::from_utf8(checkout.asked()).unwrap();
    assert!(seen.contains("? one/new1"), "{seen}");
}

#[test]
fn excludes_outside_the_checkout_are_followed() {
    let checkout = Checkout::new("excludes");
    let (first, second) = (checkout.0.join("first"), checkout.0.join("second"));
    fs::write(&first, "new*\n").unwrap();
    fs::write(&second, "").unwrap();
    fs::write(checkout.root().join("one/new"), "n").unwrap();
    let choose = |file: &Path| {
        checkout.git(&["config", "core.excludesFile", file.to_str().unwrap()]);
    };
    choose(&first);
    checkout.agrees("ignored");
    assert!(
        !String::from_utf8(checkout.asked())
            .unwrap()
            .contains("one/new")
    );
    fs::write(&first, "other*\n").unwrap();
    checkout.agrees("the file changed");
    assert!(
        String::from_utf8(checkout.asked())
            .unwrap()
            .contains("one/new")
    );
    fs::write(&first, "new*\n").unwrap();
    checkout.agrees("ignored again");
    choose(&second);
    checkout.agrees("another file");
    assert!(
        String::from_utf8(checkout.asked())
            .unwrap()
            .contains("one/new")
    );
}

#[test]
fn a_sparse_checkout_is_listed_as_git_lists_it() {
    let checkout = Checkout::new("sparse");
    checkout.agrees("full");
    checkout.git(&["sparse-checkout", "set", "one/two"]);
    assert!(!checkout.root().join("three").exists());
    checkout.agrees("sparse");
    for path in ["one/two/a.txt", "one/two/new", "three/new"] {
        let path = checkout.root().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "n").unwrap();
        checkout.agrees("written");
    }
    checkout.git(&["sparse-checkout", "disable"]);
    checkout.agrees("full again");
}

#[test]
fn a_submodule_is_listed_as_git_lists_it() {
    let (inner, outer) = (Checkout::new("inner"), Checkout::new("outer"));
    let from = inner.root();
    let from = from.to_str().unwrap();
    let allow = "protocol.file.allow=always";
    outer.git(&["-c", allow, "submodule", "--quiet", "add", from, "sub"]);
    let sub = outer.root().join("sub");
    assert!(sub.join("a.txt").exists());
    outer.agrees("added");
    outer.commit();
    outer.agrees("committed");
    fs::write(sub.join("new"), "n").unwrap();
    outer.agrees("a new file inside");
    fs::write(sub.join("a.txt"), "z\n").unwrap();
    outer.agrees("an edit inside");
    outer.git(&["submodule", "--quiet", "deinit", "-f", "sub"]);
    outer.agrees("emptied");
}

#[test]
fn a_moved_worktree_is_listed_where_it_is() {
    let checkout = Checkout::new("moved");
    let (first, second) = (checkout.0.join("first"), checkout.0.join("second"));
    let git_dir = checkout.root().join(".git/worktrees/first");
    checkout.git(&["worktree", "add", "-q", "--detach", first.to_str().unwrap()]);
    let agrees = |root: &Path, git_dir: &Path| {
        for _ in 0..2 {
            let asked = checkout.asked_at(root, git_dir);
            assert_eq!(listed(&asked), listed(&plain_at(root)));
        }
    };
    fs::write(first.join("one/new"), "n").unwrap();
    agrees(&first, &git_dir);
    checkout.git(&[
        "worktree",
        "move",
        first.to_str().unwrap(),
        second.to_str().unwrap(),
    ]);
    assert!(second.join("one/new").exists());
    fs::write(second.join("one/two/new"), "n").unwrap();
    agrees(&second, &git_dir);
    checkout.git(&["worktree", "add", "-q", "--detach", first.to_str().unwrap()]);
    let pointer = fs::read_to_string(first.join(".git")).unwrap();
    let again = PathBuf::from(pointer.trim_end().strip_prefix("gitdir: ").unwrap());
    agrees(&first, &again);
}

/// `change` in the second in which a first hook asked, once `before` was done
/// in it too; what the next hook is told, and what Git says.
fn in_one_second(name: &str, before: fn(&Path), change: fn(&Path)) -> (Vec<u8>, Vec<u8>) {
    loop {
        let checkout = Checkout::new(name);
        let root = checkout.root();
        fs::write(root.join("one/old1"), "n").unwrap();
        next_second();
        let started = second();
        before(&root);
        checkout.asked();
        change(&root);
        if second() == started {
            next_second();
            return (checkout.asked(), checkout.plain());
        }
    }
}

const LONG_AGO: Duration = Duration::from_secs(1_700_000_000);

#[test]
fn an_entry_renamed_in_the_second_of_the_copy_is_seen_with_the_time_put_back() {
    let (asked, plain) = in_one_second(
        "one-second-rename",
        |root| times(&root.join("one"), SystemTime::UNIX_EPOCH + LONG_AGO),
        |root| {
            fs::rename(root.join("one/old1"), root.join("one/new1")).unwrap();
            times(&root.join("one"), SystemTime::UNIX_EPOCH + LONG_AGO);
        },
    );
    assert_eq!(
        String::from_utf8_lossy(&asked),
        String::from_utf8_lossy(&plain)
    );
}

#[test]
fn an_edit_in_the_second_of_the_copy_is_seen_with_the_time_put_back() {
    let (asked, plain) = in_one_second(
        "one-second-edit",
        |root| times(&root.join("one/a.txt"), SystemTime::UNIX_EPOCH + LONG_AGO),
        |root| {
            fs::write(root.join("one/a.txt"), "z\n").unwrap();
            times(&root.join("one/a.txt"), SystemTime::UNIX_EPOCH + LONG_AGO);
        },
    );
    assert_eq!(
        String::from_utf8_lossy(&asked),
        String::from_utf8_lossy(&plain)
    );
}

#[test]
fn every_index_format_tells_whether_what_it_noted_is_settled() {
    use super::super::index_times::settled;
    for (format, version, hash) in [("sha1", "2", 20), ("sha1", "4", 20), ("sha256", "2", 32)] {
        let checkout = Checkout::new("formats");
        let root = checkout.root();
        fs::remove_dir_all(root.join(".git")).unwrap();
        checkout.git(&["init", "-q", "--object-format", format]);
        checkout.git(&["config", "core.untrackedCache", "true"]);
        checkout.git(&["config", "status.showUntrackedFiles", "all"]);
        fs::write(root.join("one/later"), "n").unwrap();
        checkout.git(&["add", "one/two", "a.txt", "one/a.txt", "one/c.txt"]);
        checkout.git(&["add", "-N", "one/later"]);
        checkout.git(&["update-index", "--index-version", version]);
        let started = u32::try_from(LONG_AGO.as_secs()).unwrap() + 1;
        let noted = || {
            checkout.git(&["status"]);
            let index = fs::read(root.join(".git/index")).unwrap();
            assert!(index.windows(4).any(|word| word == b"UNTR"));
            for end in 0..index.len() - hash {
                assert_eq!(settled(&index[..end], hash, started), None, "{end}");
            }
            assert_eq!(settled(&index, hash, u32::MAX), Some(true));
            settled(&index, hash, started)
        };
        assert_eq!(noted(), Some(true), "{format} {version}");
        for path in ["one/two", ".git/info/exclude", "one/c.txt"] {
            for (time, expected) in [
                (SystemTime::UNIX_EPOCH + LONG_AGO, false),
                (SystemTime::now(), true),
            ] {
                if path.ends_with("exclude") {
                    fs::write(root.join(path), format!("{expected}\n")).unwrap();
                }
                times(&root.join(path), time);
                assert_eq!(noted(), Some(expected), "{format} {version} {path}");
            }
        }
    }
}

#[test]
fn a_copy_cut_off_is_not_kept_and_one_being_made_is_waited_for() {
    let checkout = Checkout::new("turns");
    let (state, root) = (checkout.0.join("state"), checkout.root());
    let places = (&*state, &*root, &*root.join(".git"));
    let ask = |time| {
        let deadline = Instant::now() + time;
        let asked = super::unix::status(super::Copy::Make, places, &STATUS, deadline, 1 << 20);
        asked.ok().flatten().map(|listing| listing.bytes)
    };
    checkout.settle();
    assert_eq!(ask(Duration::ZERO), None);
    assert_eq!(checkout.copies(), Vec::<PathBuf>::new());
    let turns: Vec<_> = fs::read_dir(state.join("git-index-turns"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let maker = fs::File::open(&turns[0]).unwrap();
    maker.lock().unwrap();
    assert_eq!(ask(Duration::from_millis(50)), None);
    assert_eq!(checkout.copies(), Vec::<PathBuf>::new(), "it made its own");
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| ask(Duration::from_secs(30)));
        std::thread::sleep(Duration::from_millis(50));
        maker.unlock().unwrap();
        assert_eq!(waits.join().unwrap(), Some(checkout.plain()));
    });
}

#[test]
fn a_copy_the_coordinator_makes_runs_no_program_of_the_repository() {
    let checkout = Checkout::new("programs");
    let root = checkout.root();
    let ran = checkout.0.join("ran");
    fs::write(root.join(".gitattributes"), "* filter=own\n").unwrap();
    checkout.commit();
    let program = format!("touch '{}'; cat #", ran.display());
    for name in ["core.fsmonitor", "filter.own.clean", "filter.own.process"] {
        checkout.git(&["config", name, &program]);
    }
    checkout.keeps().unwrap();
    assert!(!ran.exists());
    assert_eq!(checkout.copies().len(), 1);
}

#[test]
fn a_copy_the_coordinator_makes_starts_no_monitor_of_gits_own() {
    let checkout = Checkout::new("monitor");
    let root = checkout.root();
    checkout.git(&["config", "core.fsmonitor", "true"]);
    checkout.keeps().unwrap();
    let monitor = |ask: &str| {
        let mut git = std::process::Command::new("git");
        let git = git.args(["fsmonitor--daemon", ask]).current_dir(&root);
        git.output().unwrap().status.success()
    };
    let started = monitor("status");
    if started {
        monitor("stop");
    }
    assert!(!started);
    assert_eq!(checkout.copies().len(), 1);
}

fn may(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_setting_git_may_not_read_costs_the_copy_and_not_the_listing() {
    let checkout = Checkout::new("warns");
    let (root, settings) = (checkout.root(), checkout.0.join("excludes"));
    fs::write(&settings, "").unwrap();
    may(&settings, 0o000);
    checkout.git(&["config", "core.excludesFile", settings.to_str().unwrap()]);
    fs::write(root.join("new.txt"), "a\n").unwrap();
    checkout.settle();
    next_second();
    for _ in 0..2 {
        assert!(listed(&checkout.asked()).contains(&"? new.txt".to_owned()));
        assert!(checkout.keeps().is_err());
        assert_eq!(checkout.answer_of_the_copy(), None);
    }
}

#[test]
fn a_folder_git_may_not_look_into_is_warned_of_each_time_and_seen_once_it_opens() {
    for kept_before in [false, true] {
        let checkout = Checkout::new(&format!("closed-{kept_before}"));
        let (root, folder) = (checkout.root(), checkout.root().join("one"));
        fs::write(root.join("new.txt"), "a\n").unwrap();
        fs::write(folder.join("inside.txt"), "a\n").unwrap();
        checkout.settle();
        next_second();
        if kept_before {
            checkout.keeps().unwrap();
            assert!(checkout.answer_of_the_copy().is_some());
        }
        may(&folder, 0o000);
        let make = || checkout.listing(super::Copy::Make, &root, &root.join(".git"));
        let closed = [make(), make(), make()];
        may(&folder, 0o755);
        for closed in closed {
            assert!(closed.warned, "kept before: {kept_before}");
            let closed = listed(&closed.bytes);
            assert!(closed.contains(&"? new.txt".to_owned()), "{closed:?}");
            assert!(!closed.contains(&"? one/inside.txt".to_owned()));
        }
        let open = listed(&checkout.asked());
        assert!(open.contains(&"? one/inside.txt".to_owned()), "{open:?}");
        assert_eq!(open, listed(&checkout.plain()));
    }
}

#[test]
fn a_change_too_recent_for_a_copy_is_no_failure() {
    let checkout = Checkout::new("recent");
    checkout.settle();
    checkout.keeps().unwrap();
}
