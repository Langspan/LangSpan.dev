//! A scan with a memo against a scan without one, after every kind of change
//! that can move a checkout. Real Git and real files: what is tested is
//! whether their stamps show the change.

use super::*;
use crate::git::observer::{Snapshot, scan_with_limits, scan_with_memo};
use std::fs;

struct Repo {
    base: PathBuf,
    root: PathBuf,
    limits: Limits,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn far() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

impl Repo {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!("ls-memo-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("r/src/deep")).unwrap();
        let base = fs::canonicalize(base).unwrap();
        let repo = Self {
            root: base.join("r"),
            base,
            limits: Limits::default(),
        };
        repo.git(&["init", "-q", "--initial-branch=main", "."]);
        repo.write(".gitignore", "*.log\nout/\n");
        repo.write("src/a.rs", "pub fn a() {}\n");
        repo.write("src/b.rs", "pub fn b() {}\n");
        repo.write("src/deep/c.rs", "pub fn c() {}\n");
        std::os::unix::fs::symlink("src/a.rs", repo.root.join("link")).unwrap();
        repo.git(&["add", "."]);
        repo.commit("one");
        repo
    }

    fn git(&self, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn fails(&self, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(!out.status.success(), "git {args:?} succeeded");
    }

    fn commit(&self, message: &str) {
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    fn write(&self, path: &str, text: &str) {
        let file = self.root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn fresh(&self) -> Snapshot {
        scan_with_limits(&self.root, far(), self.limits).unwrap()
    }

    fn remembering(&self, memo: &mut Memo) -> Snapshot {
        self.try_remembering(memo).unwrap()
    }

    fn try_remembering(&self, memo: &mut Memo) -> Result<Snapshot, crate::git::GitError> {
        memo.begin(crate::store::wall_now_ms());
        scan_with_memo(&self.root, far(), self.limits, memo).map(Arc::unwrap_or_clone)
    }

    /// Scan until Git's listing and every file are remembered.
    fn warm(&self, memo: &mut Memo) {
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(15));
            self.remembering(memo);
            if remembered(memo) {
                return;
            }
        }
        panic!("the checkout was never remembered");
    }
}

fn quick() -> Memo {
    Memo {
        settle: Duration::from_millis(5),
        ..Memo::default()
    }
}

/// Whether the next scan would ask nothing, were nothing to move.
fn remembered(memo: &Memo) -> bool {
    let listing = |refs: &Refs| refs.watched.as_ref().is_some_and(unmoved);
    memo.rules
        .as_ref()
        .is_some_and(|rules| unmoved(&rules.watched))
        && memo.refs.as_ref().is_some_and(listing)
        && memo
            .tree
            .as_ref()
            .is_some_and(|tree| tree.holds() && tree.directories.values().all(|seen| seen.trusted))
        && memo.files.values().all(|file| file.seen.trusted)
}

type Step = (&'static str, bool, fn(&Repo));

/// Each change, and whether it changes what a scan reports.
const STEPS: &[Step] = &[
    ("edit a tracked file", true, |r| {
        r.write("src/a.rs", "pub fn a(x: u8) {}\n");
    }),
    (
        "edit it to the same length, its old times put back",
        true,
        |r| {
            let file = r.root.join("src/a.rs");
            let modified = fs::metadata(&file).unwrap().modified().unwrap();
            fs::write(&file, "pub fn z(x: u8) {}\n").unwrap();
            let handle = fs::File::options().write(true).open(&file).unwrap();
            handle.set_modified(modified).unwrap();
        },
    ),
    ("replace a file by rename", true, |r| {
        r.write("out/tmp", "pub fn renamed_over() {}\n");
        fs::rename(r.root.join("out/tmp"), r.root.join("src/b.rs")).unwrap();
    }),
    ("add an untracked file", true, |r| {
        r.write("src/new.rs", "fn n() {}\n")
    }),
    ("edit the untracked file", true, |r| {
        r.write("src/new.rs", "fn nn() {}\n")
    }),
    ("add a file in new directories", true, |r| {
        r.write("src/x/y/z.rs", "fn z() {}\n");
    }),
    ("add another beside it", true, |r| {
        r.write("src/x/y/w.rs", "fn w() {}\n")
    }),
    ("add an ignored file", false, |r| {
        r.write("src/noise.log", "noise\n")
    }),
    ("add a file in an ignored directory", false, |r| {
        r.write("out/more/file.rs", "fn no() {}\n");
    }),
    (
        "add an ignored file in a directory of its own",
        false,
        |r| {
            r.write("logs/deep/a.log", "noise\n");
        },
    ),
    ("add a file beside only ignored ones", true, |r| {
        r.write("logs/deep/new.rs", "fn l() {}\n");
    }),
    ("take it away again", true, |r| {
        fs::remove_file(r.root.join("logs/deep/new.rs")).unwrap();
    }),
    ("add a file below an empty .git directory", true, |r| {
        fs::create_dir_all(r.root.join("sub/.git")).unwrap();
        r.write("sub/inner/f.rs", "fn f() {}\n");
    }),
    ("add another below it", true, |r| {
        r.write("sub/inner/g.rs", "fn g() {}\n");
    }),
    (
        "include a configuration file that is not there",
        false,
        |r| {
            r.git(&["config", "include.path", "later.cfg"]);
        },
    ),
    ("write that configuration file", true, |r| {
        r.write(".git/later-ignore", "g.rs\n");
        let file = r.root.join(".git/later-ignore");
        r.write(
            ".git/later.cfg",
            &format!("[core]\n\texcludesFile = {}\n", file.display()),
        );
    }),
    ("empty it again", true, |r| r.write(".git/later.cfg", "")),
    ("link info/exclude to a file elsewhere", false, |r| {
        r.write("../exclude", "*.tmp\n");
        fs::remove_file(r.root.join(".git/info/exclude")).unwrap();
        std::os::unix::fs::symlink(r.base.join("exclude"), r.root.join(".git/info/exclude"))
            .unwrap();
    }),
    ("edit the file it links to", true, |r| {
        r.write("../exclude", "g.rs\n");
    }),
    ("stop ignoring logs", true, |r| {
        r.write(".gitignore", "out/\n")
    }),
    ("ignore through info/exclude", true, |r| {
        r.write(".git/info/exclude", "*.log\n");
    }),
    ("name an ignore file in the configuration", true, |r| {
        r.write(".git/my-ignore", "w.rs\n");
        let file = r.root.join(".git/my-ignore");
        r.git(&["config", "core.excludesFile", file.to_str().unwrap()]);
    }),
    ("edit that ignore file", true, |r| {
        r.write(".git/my-ignore", "z.rs\n")
    }),
    ("add a nested ignore file", true, |r| {
        r.write("src/x/.gitignore", "y/\n")
    }),
    ("stage a file", false, |r| r.git(&["add", "src/new.rs"])),
    ("commit", true, |r| r.commit("two")),
    ("commit nothing", true, |r| r.commit("three")),
    ("create a branch", true, |r| r.git(&["branch", "side/one"])),
    ("move a branch", true, |r| {
        r.git(&["branch", "-f", "side/one", "HEAD~1"])
    }),
    ("pack the refs", false, |r| r.git(&["pack-refs", "--all"])),
    ("move a packed branch", true, |r| {
        r.git(&["branch", "-f", "side/one", "HEAD"]);
    }),
    ("delete a branch", true, |r| {
        r.git(&["branch", "-D", "side/one"])
    }),
    ("switch branch", true, |r| {
        r.git(&["switch", "-q", "-c", "other"])
    }),
    ("detach", true, |r| r.git(&["switch", "-q", "--detach"])),
    ("make a file executable", true, |r| {
        use std::os::unix::fs::PermissionsExt;
        let file = r.root.join("src/deep/c.rs");
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    }),
    ("point a symbolic link elsewhere", true, |r| {
        fs::remove_file(r.root.join("link")).unwrap();
        std::os::unix::fs::symlink("src/b.rs", r.root.join("link")).unwrap();
    }),
    ("delete a tracked file", true, |r| {
        fs::remove_file(r.root.join("src/deep/c.rs")).unwrap();
    }),
    ("delete an emptied directory", false, |r| {
        fs::remove_dir_all(r.root.join("src/deep")).unwrap();
    }),
    ("restore everything", true, |r| {
        r.git(&["checkout", "-q", "--", "."])
    }),
    ("add untracked directories", true, |r| {
        r.write("fresh/one/a.rs", "fn a() {}\n");
        r.write("fresh/two/b[1].rs", "fn b() {}\n");
        r.write("fresh/two/skip.log", "noise\n");
    }),
    ("rename an untracked directory", true, |r| {
        fs::rename(r.root.join("fresh/two"), r.root.join("fresh/three")).unwrap();
    }),
    ("turn a directory into a file", true, |r| {
        fs::remove_dir_all(r.root.join("fresh/one")).unwrap();
        r.write("fresh/one", "text\n");
    }),
    ("turn it into a directory again", true, |r| {
        fs::remove_file(r.root.join("fresh/one")).unwrap();
        r.write("fresh/one/a.rs", "fn a() {}\n");
    }),
    ("take away a whole untracked tree", true, |r| {
        fs::remove_dir_all(r.root.join("fresh")).unwrap();
    }),
    ("stop tracking a file", true, |r| {
        r.git(&["rm", "-q", "--cached", "src/b.rs"]);
    }),
    ("ignore it", true, |r| {
        r.write(".git/info/exclude", "*.log\nb.rs\n")
    }),
    ("track it all the same", true, |r| {
        r.git(&["add", "-f", "src/b.rs"]);
    }),
    ("say that a file will be added", true, |r| {
        r.write("later.rs", "fn later() {}\n");
        r.git(&["add", "-N", "later.rs"]);
    }),
    ("move a tracked directory", true, |r| {
        r.git(&["mv", "src", "lib"]);
    }),
    ("commit all of it", true, |r| {
        r.git(&["add", "."]);
        r.commit("four");
    }),
    ("stop on a conflict", true, |r| {
        r.git(&["switch", "-q", "-c", "mine"]);
        r.write("lib/a.rs", "pub fn mine() {}\n");
        r.git(&["commit", "-qam", "mine"]);
        r.git(&["switch", "-q", "-c", "theirs", "HEAD~1"]);
        r.write("lib/a.rs", "pub fn theirs() {}\n");
        r.git(&["commit", "-qam", "theirs"]);
        r.fails(&["merge", "-q", "mine"]);
    }),
    ("give up the merge", true, |r| r.git(&["merge", "--abort"])),
    ("leave files out of the checkout", true, |r| {
        r.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/lib/a.rs"]);
    }),
    ("bring them back", true, |r| {
        r.git(&["sparse-checkout", "disable"]);
    }),
];

#[test]
fn a_remembering_scan_equals_a_fresh_one_after_every_kind_of_change() {
    let repo = Repo::new("steps");
    let mut memo = quick();
    let mut before = repo.fresh();
    for (what, visible, change) in STEPS {
        repo.warm(&mut memo);
        assert_eq!(repo.remembering(&mut memo), before, "idle before: {what}");
        change(&repo);
        let fresh = repo.fresh();
        assert_eq!(
            *visible,
            fresh != before,
            "the change is not what it says: {what}"
        );
        assert_eq!(repo.remembering(&mut memo), fresh, "{what}");
        before = fresh;
    }
}

/// Past `max_files` a scan reads what Git reports as changed first, so what
/// it covers follows that report, not what it read before.
#[test]
fn a_scan_over_its_bound_covers_what_a_fresh_one_does() {
    let mut repo = Repo::new("bound");
    let mut memo = quick();
    repo.remembering(&mut memo);
    repo.limits.max_files = 2;
    for (what, _, change) in STEPS {
        change(&repo);
        assert_eq!(repo.remembering(&mut memo), repo.fresh(), "{what}");
    }
}

#[test]
fn a_linked_worktree_sees_a_branch_moved_from_the_main_checkout() {
    let repo = Repo::new("linked");
    repo.git(&["worktree", "add", "-q", "-b", "linked", "../w"]);
    let linked = Repo {
        root: repo.base.join("w"),
        base: repo.base.join("w"),
        limits: repo.limits,
    };
    let mut memo = quick();
    linked.warm(&mut memo);
    repo.commit("from the main checkout");
    assert_eq!(linked.remembering(&mut memo), linked.fresh());
    linked.warm(&mut memo);
    linked.commit("from the linked one");
    assert_eq!(linked.remembering(&mut memo), linked.fresh());
}

#[test]
fn a_change_as_young_as_the_read_is_not_remembered() {
    let repo = Repo::new("young");
    let mut memo = Memo::default();
    for _ in 0..3 {
        repo.remembering(&mut memo);
    }
    assert!(
        memo.files.values().all(|file| !file.seen.trusted),
        "files written just now were trusted"
    );
    let refs = memo.refs.as_ref().unwrap();
    assert!(
        !unmoved(refs.watched.as_ref().unwrap()),
        "a listing read just now was trusted"
    );
}

#[test]
fn a_branch_that_names_another_ref_is_asked_of_git_every_time() {
    let repo = Repo::new("symref");
    repo.git(&["branch", "target"]);
    repo.git(&["symbolic-ref", "refs/heads/alias", "refs/heads/target"]);
    let mut memo = quick();
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(15));
        repo.remembering(&mut memo);
    }
    assert!(memo.refs.as_ref().unwrap().watched.is_none());
    assert_eq!(memo.files.len(), repo.fresh().files.len());
}

#[test]
fn a_hard_link_to_a_remembered_file_is_still_refused() {
    let repo = Repo::new("hard-link");
    let mut memo = quick();
    repo.warm(&mut memo);
    fs::hard_link(repo.root.join("src/a.rs"), repo.base.join("other-name")).unwrap();
    let error = repo.try_remembering(&mut memo).unwrap_err().to_string();
    assert!(error.contains("hard-linked"), "{error}");
}

#[test]
fn a_directory_that_becomes_a_repository_is_seen() {
    let repo = Repo::new("nested");
    fs::create_dir_all(repo.root.join("sub/.git")).unwrap();
    repo.write("sub/inner/f.rs", "fn f() {}\n");
    let mut memo = quick();
    repo.warm(&mut memo);
    repo.git(&["init", "-q", "sub"]);
    let fresh = scan_with_limits(&repo.root, far(), repo.limits);
    let remembered = repo.try_remembering(&mut memo).map_err(String::from);
    assert_eq!(remembered, fresh);
}

#[test]
fn a_checkout_whose_objects_are_gone_is_an_error_not_a_memory() {
    let repo = Repo::new("objects");
    let mut memo = quick();
    repo.warm(&mut memo);
    fs::rename(repo.root.join(".git/objects"), repo.base.join("away")).unwrap();
    assert!(repo.try_remembering(&mut memo).is_err());
}

#[test]
fn everything_is_read_again_once_the_memo_is_old() {
    let repo = Repo::new("old");
    let mut memo = quick();
    repo.warm(&mut memo);
    let forget = |memo: &mut Memo| {
        for file in memo.files.values_mut() {
            if let Content::Read(read) = &mut file.content {
                read.digest = [0; 32];
            }
        }
    };
    forget(&mut memo);
    memo.relisted = true;
    assert_ne!(repo.remembering(&mut memo), repo.fresh(), "read too early");
    memo.since = Instant::now().checked_sub(AUDIT_EVERY).unwrap();
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

/// A first scan that is out of time names what it left, and the next ones go
/// on from there.
#[test]
fn a_scan_out_of_time_goes_on_where_it_stopped() {
    let repo = Repo::new("slices");
    let mut memo = Memo {
        slice: Some(Duration::ZERO),
        ..quick()
    };
    let whole = repo.fresh();
    let mut omitted = whole.files.len() as u64;
    while omitted > 0 {
        let part = repo.remembering(&mut memo);
        assert!(part.coverage.omitted < omitted, "no file was read");
        omitted = part.coverage.omitted;
        assert_eq!(part.unobserved.len() as u64, omitted);
        assert!(
            part.files
                .iter()
                .all(|(path, file)| whole.files[path] == *file)
        );
    }
    assert_eq!(repo.remembering(&mut memo), whole);
}
