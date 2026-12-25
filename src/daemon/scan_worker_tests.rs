use super::*;
use crate::git::{
    observer::memo::tests::{plain, quick},
    test_support::git,
};
use std::fs;

fn repository(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("ls-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("r");
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    git(&root, &["init", "-q"]);
    (base, root)
}

#[test]
fn a_quiet_checkout_is_only_glanced_at_until_git_is_asked_all_the_same() {
    let (base, root) = repository("glance");
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    for arguments in [&["add", "."][..], &["commit", "-qm", "x"]] {
        git(&root, arguments);
    }
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut kept = Kept::new(quick(base.join("index"), None));
    let scan = |kept: &mut Kept, told| {
        std::thread::sleep(Duration::from_millis(15));
        kept.scan(&root, told, &[]).unwrap()
    };
    for _ in 0..10 {
        scan(&mut kept, None);
    }
    let last = scan(&mut kept, None);
    fs::write(root.join(".git/info/exclude"), "new.rs\n").unwrap();
    assert!(
        Arc::ptr_eq(&scan(&mut kept, None), &last),
        "Git was asked though nothing a glance shows had moved"
    );
    fs::write(root.join("a.rs"), "fn b() {}\n").unwrap();
    let edited = scan(&mut kept, None);
    assert!(
        edited.files.get("a.rs").unwrap().dirty,
        "an edit is seen at once"
    );
    assert!(edited.files.has("new.rs"), "Git was asked about an edit");
    let told = observer::untracked(&root, Instant::now() + PATIENCE).unwrap();
    assert!(told.is_empty());
    let known = BTreeSet::from(["new.rs".to_owned()]);
    assert!(
        scan(&mut kept, Some(known)).files.has("new.rs"),
        "Git was asked though it named the files that are known"
    );
    assert!(!scan(&mut kept, Some(told)).files.has("new.rs"));
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_new_checkout_borrows_and_asks_git_every_time_until_its_files_are_settled() {
    let (base, root) = repository("lenders");
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    let mut memos = Memos::new(&base);
    memos.scan(&root).unwrap();
    git(&root, &["worktree", "add", "-q", "--detach", "../w"]);
    let new = fs::canonicalize(base.join("w")).unwrap();
    let mut memo = quick(base.join("index"), None);
    memo.settle = Duration::from_secs(3600);
    memos.kept.insert(new.clone(), Kept::new(memo));
    std::thread::sleep(Duration::from_millis(15));
    for _ in 0..2 {
        let found = memos.scan(&new).unwrap();
        let whole = observer::scan(&new, Instant::now() + PATIENCE).unwrap();
        assert_eq!(plain(&found), whole);
        assert_eq!(memos.kept[&new].memo.reads, 0, "all of it was borrowed");
        assert_eq!(memos.kept[&new].glance, None, "Git is asked again");
    }
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_folder_lends_what_was_read_for_as_long_as_it_is_there() {
    let (base, root) = repository("lends-on");
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    let mut memos = Memos::new(&base);
    memos.scan(&root).unwrap();
    let mut new_folder = |name: &str| {
        let at = format!("../{name}");
        git(&root, &["worktree", "add", "-q", "--detach", &at]);
        let new = fs::canonicalize(base.join(name)).unwrap();
        std::thread::sleep(Duration::from_millis(15));
        memos.scan(&new).unwrap();
        (memos.kept[&new].memo.reads, memos.kept.len())
    };
    assert_eq!(
        new_folder("w"),
        (0, 2),
        "read though it was there to borrow"
    );
    fs::remove_dir_all(base.join("w")).unwrap();
    assert_eq!(
        new_folder("v"),
        (0, 2),
        "a folder that is gone is forgotten"
    );
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_first_map_reads_on_without_asking_git_again() {
    let (base, root) = repository("reads-on");
    for file in 0..30 {
        fs::write(
            root.join(format!("f{file}.rs")),
            format!("fn f{file}() {{}}\n"),
        )
        .unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut kept = Kept::new(quick(base.join("index"), Some(Duration::ZERO)));
    kept.scan(&root, None, &[]).unwrap();
    kept.scan(&root, None, &[]).unwrap();
    let exclude = root.join(".git/info/exclude");
    fs::write(&exclude, "new.rs\n").unwrap();
    let mut left = 30;
    while left > 0 {
        let part = kept.scan(&root, None, &[]).unwrap();
        assert!(part.coverage.omitted < left, "each scan gets further");
        left = part.coverage.omitted;
    }
    fs::write(&exclude, "").unwrap();
    let whole = observer::scan(&root, Instant::now() + PATIENCE).unwrap();
    let read = kept.scan(&root, None, &[]).unwrap();
    assert_eq!(plain(&read), whole, "Git is asked for the listing once");

    fs::write(root.join("f7.rs"), "fn edited() {}\n").unwrap();
    assert!(
        kept.scan(&root, None, &[])
            .unwrap()
            .files
            .get("f7.rs")
            .unwrap()
            .dirty
    );
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_checkout_at_rest_is_asked_about_once_and_one_that_moved_meanwhile_again() {
    let (base, root) = repository("once");
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    fs::write(root.join("src/new.rs"), "fn new() {}\n").unwrap();
    std::thread::sleep(Duration::from_millis(15));
    for just_now in [false, true] {
        fs::write(root.join(".git/info/exclude"), "").unwrap();
        let mut memo = quick(base.join("index"), None);
        if just_now {
            memo.settle = Duration::from_secs(3600);
        }
        let mut kept = Kept::new(memo);
        assert!(kept.scan(&root, None, &[]).unwrap().files.has("src/new.rs"));
        fs::write(root.join(".git/info/exclude"), "new.rs\n").unwrap();
        let again = kept.scan(&root, None, &[]).unwrap();
        assert_eq!(again.files.has("src/new.rs"), !just_now);
    }
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_checkout_that_took_longer_keeps_the_time_it_needed() {
    let (base, root) = repository("patience");
    let mut kept = Kept::new(quick(base.join("index"), None));
    kept.patience = Duration::ZERO;
    assert!(
        kept.scan(&root, None, &[]).is_ok(),
        "a first map was cut off"
    );
    assert!(kept.scan(&root, None, &[]).is_err());
    kept.patience = PATIENCE * 2;
    for _ in 0..3 {
        kept.scan(&root, None, &[]).unwrap();
        assert_eq!(kept.patience, PATIENCE * 2);
    }
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_checkout_where_git_is_slow_puts_off_only_itself() {
    let asked = Asked::default();
    let now = Instant::now();
    for root in ["fast", "slow"] {
        let answer = Answer {
            told: None,
            due: now,
        };
        asked.all().insert(root.into(), answer);
    }
    let left = |root: &str| asked.all()[Path::new(root)].due - now;
    asked.take(Path::new("fast"), None, Duration::from_millis(100));
    asked.take(Path::new("slow"), None, MOST_PATIENCE);
    assert!(
        left("fast") < ASK_EVERY + PATIENCE,
        "{:?} until Git is asked about the fast checkout",
        left("fast")
    );
    assert_eq!(asked.next().unwrap().1, Path::new("fast"));
    let slow = left("slow");
    assert!(
        slow < Duration::from_secs(31 * 60),
        "{slow:?} for the slow one"
    );
}

#[test]
fn many_checkouts_are_not_asked_about_all_at_once() {
    let asked = Asked::default();
    for root in 0..20 {
        let answer = Answer {
            told: None,
            due: Instant::now(),
        };
        asked.all().insert(root.to_string().into(), answer);
    }
    let took = Duration::from_millis(150);
    asked.take(Path::new("0"), None, took);
    let pause = asked.pause(took);
    assert!(pause >= took * 200, "{pause:?} after one of {took:?}");
    assert!(asked.pause(MOST_PATIENCE) <= ASK_EVERY);
}

/// Git waits here for somebody to open a pipe that a setting names.
#[test]
fn a_look_does_not_wait_for_an_asking_that_is_held() {
    let (base, root) = repository("held");
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut memos = Memos::new(&base);
    let kept = Kept::new(quick(base.join("index"), None));
    memos.kept.insert(root.clone(), kept);
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(15));
        memos.scan(&root).unwrap();
    }
    let pipe = base.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    git(
        &root,
        &["config", "core.excludesFile", pipe.to_str().unwrap()],
    );
    fs::write(root.join(".git/info/exclude"), "new.rs\n").unwrap();
    fs::write(root.join("a.rs"), "fn b() {}\n").unwrap();
    let (asked, at) = (memos.asked.clone(), root.clone());
    let asker = std::thread::spawn(move || asked.ask(&asked.next().unwrap().1));
    let (sender, looks) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        sender.send(memos.scan(&at).unwrap()).unwrap();
        memos
    });
    let look = looks.recv_timeout(Duration::from_secs(2));
    std::thread::sleep(Duration::from_millis(500));
    let held = !asker.is_finished();
    let mut both = fs::OpenOptions::new();
    let open = both.read(true).write(true).open(&pipe).unwrap();
    asker.join().unwrap();
    drop(open);
    let mut memos = worker.join().unwrap();
    assert!(held, "Git was not held");
    let look = look.expect("a look waited for Git");
    assert!(look.files.get("a.rs").unwrap().dirty && look.files.has("new.rs"));
    git(&root, &["config", "--unset", "core.excludesFile"]);
    let told = memos.scan(&root).unwrap();
    assert!(!told.files.has("new.rs"), "what Git said is acted on");
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn git_is_not_asked_again_about_a_checkout_nobody_looked_at_since() {
    let (asked, root) = (Asked::default(), Path::new("left"));
    let answer = Answer {
        told: None,
        due: Instant::now(),
    };
    asked.all().insert(root.into(), answer);
    assert!(asked.next().is_some());
    asked.take(root, Some(BTreeSet::new()), Duration::ZERO);
    assert_eq!(asked.next(), None, "its answer still waits for a look");
    asked.all().get_mut(root).unwrap().told.take();
    assert!(asked.next().is_some());
}

#[test]
fn a_folder_nobody_looked_at_is_left_and_knows_again_what_was_stored() {
    let (base, root) = repository("leaves");
    for n in 0..40 {
        fs::write(root.join(format!("f{n}.rs")), format!("fn f{n}() {{}}\n")).unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    git(&root, &["worktree", "add", "-q", "--detach", "../w"]);
    let other = fs::canonicalize(base.join("w")).unwrap();
    std::thread::sleep(Duration::from_millis(15));
    let mut memos = Memos::new(&base);
    for folder in [&root, &other] {
        let kept = Kept::new(quick(base.join("scanned-index"), None));
        memos.kept.insert(folder.clone(), kept);
    }
    memos.scan(&root).unwrap();
    let last = memos.scan(&other).unwrap();
    let later = Instant::now() + KEEP;
    memos.leave(Instant::now());
    assert_eq!(memos.kept.len(), 2, "both were just looked at");
    memos.leave(later);
    assert!(memos.kept.keys().eq([&other]), "one stays, to lend");

    let row = serde_json::to_string(&*last).unwrap();
    let mut memos = Memos::new(&base);
    memos.know(&other, &serde_json::from_str(&row).unwrap());
    fs::write(other.join("f3.rs"), "fn mine() {}\n").unwrap();
    git(&other, &["rm", "-q", "f4.rs"]);
    fs::write(other.join("f5.rs"), "fn f6() {}\n").unwrap();
    git(&other, &["add", "f5.rs"]);
    let scan = memos.scan(&other).unwrap();
    assert_eq!(
        memos.kept[&other].memo.reads, 2,
        "only what Git says is new"
    );
    let fresh = Memos::new(&base).scan(&other).unwrap();
    assert!(*scan == *fresh, "{:?}", scan.files.changes(&fresh.files));
    fs::remove_dir_all(&base).unwrap();
}

fn known(name: &str, files: usize) -> (PathBuf, PathBuf, Memos) {
    let (base, root) = repository(name);
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    for file in 0..files {
        let folder = root.join(format!("d{}", file / 100));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("f{file}.rs")), "fn f() {}\n").unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "x"]);
    fs::write(root.join("new.rs"), "fn new() {}\n").unwrap();
    let mut memos = Memos::new(&base);
    let memo = quick(base.join("index"), None);
    memos.kept.insert(root.clone(), Kept::new(memo));
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(15));
        memos.scan(&root).unwrap();
    }
    (base, root, memos)
}

fn names(paths: &[&str]) -> Looked {
    Looked {
        named: paths.iter().map(|path| (*path).to_owned()).collect(),
        again: Vec::new(),
    }
}

#[test]
fn an_edit_takes_as_many_stamps_in_a_large_checkout_as_in_a_small_one() {
    use crate::git::observer::memo::STAMPED;
    let stamps = [1_000, 10_000].map(|files| {
        let (base, root, mut memos) = known(&format!("stamps-{files}"), files);
        fs::write(root.join("d3/f333.rs"), "fn edited() {}\n").unwrap();
        STAMPED.set(0);
        let (look, _) = memos.look(&root, names(&["d3/f333.rs"])).unwrap();
        let stamps = STAMPED.get();
        let whole = observer::scan(&root, Instant::now() + MOST_PATIENCE).unwrap();
        assert!(look.files.get("d3/f333.rs").unwrap().dirty);
        assert_eq!(plain(&look), whole);
        fs::remove_dir_all(&base).unwrap();
        stamps
    });
    assert_eq!(stamps[0], stamps[1]);
    assert!(stamps[0] < 30, "{stamps:?}");
}

#[test]
fn a_look_at_named_files_neither_misses_nor_invents_what_changed() {
    let (base, root, mut memos) = known("named", 300);
    let whole = || observer::scan(&root, Instant::now() + PATIENCE).unwrap();
    let before = whole();
    fs::write(root.join("d0/f1.rs"), "fn one() {}\n").unwrap();
    fs::write(root.join("d0/f2.rs"), "fn past_the_host() {}\n").unwrap();
    fs::remove_file(root.join("d0/f3.rs")).unwrap();
    let mut look = |paths: &[&str]| {
        std::thread::sleep(Duration::from_millis(15));
        let (look, all) = memos.look(&root, names(paths)).unwrap();
        (plain(&look), all)
    };
    let (seen, all) = look(&["d0/f1.rs"]);
    assert!(!all, "it looked at everything");
    for path in ["d0/f2.rs", "d0/f3.rs"] {
        assert_eq!(
            seen.files[path], before.files[path],
            "it did not look there"
        );
    }
    assert_eq!(seen.files["d0/f1.rs"], whole().files["d0/f1.rs"]);
    assert_eq!(look(&[]), (whole(), true), "a whole look finds the rest");
    fs::write(root.join("new.rs"), "fn untracked() {}\n").unwrap();
    assert_eq!(look(&["new.rs", "d0/f1.rs"]), (whole(), false));
    fs::write(root.join("d0/added.rs"), "fn added() {}\n").unwrap();
    assert_eq!(look(&["d0/added.rs"]), (whole(), true), "a new file");
    look(&[]);
    fs::remove_file(root.join("d1/f101.rs")).unwrap();
    assert_eq!(look(&["d1/f101.rs"]), (whole(), true), "a removed file");
    look(&[]);
    fs::write(root.join(".gitignore"), "new.rs\n").unwrap();
    assert_eq!(look(&[".gitignore"]), (whole(), true), "what Git ignores");
    look(&[]);
    fs::write(root.join("d1/f102.rs"), "fn staged() {}\n").unwrap();
    git(&root, &["add", "d1/f102.rs"]);
    assert_eq!(look(&["d1/f102.rs"]), (whole(), true), "a moved index");
    fs::remove_dir_all(&base).unwrap();
}
