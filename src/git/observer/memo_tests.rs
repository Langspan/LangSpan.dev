//! A scan with a memo against a scan without one, after every kind of change
//! that can move a checkout. Real Git and real files: what is tested is
//! whether their stamps show the change.

use super::*;
use crate::git::observer::{FileKind, Look, Snapshot, diff, scan, scan_with_memo};
use std::{collections::BTreeSet, fs, os::unix::fs::PermissionsExt, path::PathBuf};

struct Repo {
    base: PathBuf,
    root: PathBuf,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn far() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

/// What a scan says whose time ended once it had `files` files. Its clock is
/// an hour ahead, so that it trusts a file however young.
pub(crate) fn stopped_at(root: &Path, files: usize, limits: Limits) -> Snapshot {
    let mut memo = Memo {
        slice: Some(Duration::ZERO),
        ..Memo::within(limits)
    };
    loop {
        memo.begin(crate::store::wall_now_ms() + 3_600_000);
        let part = scan_with_memo(root, far(), &mut memo, true, &[]).unwrap();
        if part.files.len() == files {
            return plain(&part);
        }
        assert!(
            part.coverage.omitted > 0,
            "it has {} files",
            part.files.len()
        );
    }
}

/// A memo that trusts a file after 5 ms.
pub(crate) fn quick(aside: PathBuf, slice: Option<Duration>) -> Memo {
    Memo {
        aside: Some(aside),
        slice,
        settle: Duration::from_millis(5),
        spare: 0,
        ..Memo::default()
    }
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

    fn beside(&self, name: &str) -> Self {
        Self {
            base: self.base.join(name),
            root: self.base.join(name),
        }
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

    fn quick(&self) -> Memo {
        quick(self.root.with_extension("index"), None)
    }

    fn fresh(&self) -> Snapshot {
        scan(&self.root, far()).unwrap()
    }

    fn remembering(&self, memo: &mut Memo) -> Snapshot {
        self.try_remembering(memo).unwrap()
    }

    /// A scan that asks Git only when a glance shows something new.
    fn glancing(&self, memo: &mut Memo, before: Option<u64>) -> Snapshot {
        memo.begin(crate::store::wall_now_ms());
        let ask = memo.glance() != before;
        let scanned = scan_with_memo(&self.root, far(), memo, ask, &[]).unwrap();
        plain(&scanned)
    }

    fn try_remembering(&self, memo: &mut Memo) -> Result<Snapshot, crate::git::GitError> {
        memo.begin(crate::store::wall_now_ms());
        scan_with_memo(&self.root, far(), memo, true, &[]).map(|found| plain(&found))
    }

    fn borrowing(&self, memo: &mut Memo, known: &Memo) -> Snapshot {
        memo.begin(crate::store::wall_now_ms());
        let found = scan_with_memo(&self.root, far(), memo, true, &[known]).unwrap();
        plain(&found)
    }

    /// Scan until Git's listing and every file are remembered.
    fn warm(&self, memo: &mut Memo) {
        self.remembering(memo);
        self.settle(memo);
    }

    fn settle(&self, memo: &mut Memo) {
        for _ in 0..100 {
            if remembered(memo) {
                return;
            }
            std::thread::sleep(memo.settle);
            self.remembering(memo);
        }
        panic!("the checkout was never remembered");
    }
}

pub(crate) fn plain(look: &Look) -> Snapshot {
    let files = look.files.plain();
    let unread = |held: &Version| held.blob.clone().filter(|_| held.digest.is_none());
    let blobs: Vec<String> = files
        .values()
        .filter_map(unread)
        .map(String::from)
        .collect();
    let digest = |bytes: Vec<u8>| crate::ids::sha256::hex(&crate::ids::sha256::digest(&bytes));
    let told = crate::git::each_blob(Path::new(&look.root), &[], blobs, far(), digest);
    let mut told = told.unwrap().into_iter();
    look.clone().with(|_| {
        let told = files.into_iter().map(|(path, mut held)| {
            if unread(&held).is_some() {
                held.digest = told.next().unwrap();
            }
            (path, held.into())
        });
        told.collect()
    })
}

fn dated_ago(path: &Path, secs: u64) {
    let then = std::time::SystemTime::now() - Duration::from_secs(secs);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(then).unwrap();
}

fn index_is_newer_than_its_files(repo: &Repo, with: &[&str]) {
    for file in [".gitignore", "src/a.rs", "src/b.rs", "src/deep/c.rs"] {
        dated_ago(&repo.root.join(file), 3600);
    }
    repo.git(&[with, &["update-index", "-q", "--refresh"]].concat());
}

fn remembered(memo: &Memo) -> bool {
    memo.found
        .as_ref()
        .is_some_and(|found| found.index.still(stamp_of(&found.place.index)))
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
    ("make folders and no file", false, |r| {
        fs::create_dir_all(r.root.join("fresh/none/inner")).unwrap();
    }),
    ("write a file into the inner one", true, |r| {
        r.write("fresh/none/inner/f.rs", "fn f() {}\n");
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
fn every_kind_of_change_is_seen() {
    let repo = Repo::new("steps");
    let memo = |name: &str| quick(repo.base.join(name), None);
    let (mut asking, mut glancing, mut stopped) = (memo("asks"), memo("glances"), memo("stops"));
    for memo in [&mut asking, &mut glancing, &mut stopped] {
        repo.remembering(memo);
    }
    let mut hidden = Vec::new();
    let mut before = repo.fresh();
    for (what, visible, change) in STEPS {
        repo.settle(&mut asking);
        assert_eq!(repo.remembering(&mut asking), before, "idle before: {what}");
        repo.settle(&mut glancing);
        let glance = glancing.glance();
        change(&repo);
        let glanced = repo.glancing(&mut glancing, glance);
        let fresh = repo.fresh();
        assert_eq!(
            *visible,
            fresh != before,
            "the change is not what it says: {what}"
        );
        assert_eq!(repo.remembering(&mut asking), fresh, "{what}");
        if glanced != fresh {
            hidden.push(*what);
            repo.remembering(&mut glancing);
        }
        stopped.slice = Some(Duration::ZERO);
        let part = repo.remembering(&mut stopped);
        for path in part.files.keys().chain(fresh.files.keys()) {
            assert!(
                part.unobserved.contains(path) || part.files.get(path) == fresh.files.get(path),
                "{what}: {path}"
            );
        }
        stopped.slice = None;
        assert_eq!(repo.remembering(&mut stopped), fresh, "went on: {what}");
        before = fresh;
    }
    let unseen = [
        "add a file beside only ignored ones",
        "write that configuration file",
        "empty it again",
        "edit the file it links to",
        "ignore through info/exclude",
        "name an ignore file in the configuration",
        "edit that ignore file",
        "ignore it",
    ];
    assert_eq!(hidden, unseen);
}

#[test]
fn a_scan_out_of_time_reads_changed_files_first_and_reports_coverage() {
    let repo = Repo::new("stopped");
    for at in 0..12 {
        repo.write(&format!("f{at:02}.txt"), &format!("file {at}"));
    }
    repo.write("big.bin", &"7".repeat(64));
    repo.git(&["add", "."]);
    repo.commit("more");
    let limits = Limits {
        max_file_bytes: 32,
        ..Limits::default()
    };
    let changes = |before: Option<&Snapshot>, after: &Snapshot| {
        let changes = diff(&before.cloned(), after).into_iter();
        changes
            .map(|change| (change.path, change.before_unknown))
            .collect::<Vec<_>>()
    };
    repo.write("f09.txt", "changed");
    repo.write("zz-new.txt", "untracked");
    let first = stopped_at(&repo.root, 5, limits);
    assert!(first.files["f09.txt"].dirty && first.files["zz-new.txt"].dirty);
    assert!(!first.files.contains_key("big.bin"));
    assert_eq!(first.coverage.too_large, 1);
    assert_eq!(first.coverage.too_large_paths, ["big.bin"]);
    assert_eq!(first.coverage.omitted, 13);
    assert!(first.coverage.is_partial());
    assert!(first.unobserved.contains("big.bin"));
    let paths: Vec<_> = changes(None, &first).into_iter().map(|c| c.0).collect();
    assert_eq!(paths, ["f09.txt", "zz-new.txt"], "only what is dirty");

    repo.write("f10.txt", "changed too");
    let second = stopped_at(&repo.root, 5, limits);
    let lost = first
        .files
        .keys()
        .any(|path| !second.files.contains_key(path));
    assert!(lost, "the second scan left nothing out that the first had");
    assert!(second.files["f10.txt"].dirty);
    assert_eq!(
        changes(Some(&first), &second),
        [("f10.txt".to_owned(), true)],
        "no scan before versioned it, and what is left out is not deleted"
    );

    repo.write("big.bin", &"8".repeat(16));
    let third = stopped_at(&repo.root, 5, limits);
    assert!(third.files.contains_key("big.bin"));
    assert_eq!(third.coverage.too_large, 0);
    let changes = changes(Some(&second), &third);
    assert!(
        changes
            .iter()
            .all(|(path, unknown)| path != "big.bin" || *unknown),
        "{changes:?}"
    );
}

#[test]
fn a_scan_out_of_time_leaves_clean_files_out_before_changed_ones() {
    let repo = Repo::new("clean-last");
    repo.write("src/deep/c.rs", "pub fn d() {}\n");
    for files in 1..=5 {
        let part = stopped_at(&repo.root, files, Limits::default());
        assert!(part.files["src/deep/c.rs"].dirty, "{:?}", part.files);
        assert_eq!(part.coverage.omitted as usize, 5 - files);
    }
}

#[test]
fn a_partial_scan_asks_git_for_changes_without_running_repository_filters() {
    let repo = Repo::new("filters");
    let marker = repo.base.join("should-not-exist");
    let program = repo.base.join("program");
    let script = format!(
        "#!/bin/sh\nprintf called > '{}'\nexit 1\n",
        marker.display()
    );
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    for key in ["filter.probe.clean", "filter.probe.process"] {
        repo.git(&["config", key, program.to_str().unwrap()]);
    }
    repo.git(&["config", "filter.probe.required", "true"]);
    repo.write("src/deep/c.rs", "pub fn d() {}\n");
    for named_in in [".gitattributes", ".git/info/attributes"] {
        repo.write(named_in, "*.rs filter=probe\n");
        let part = stopped_at(&repo.root, 2, Limits::default());
        assert!(part.files["src/deep/c.rs"].dirty, "{named_in}");
        assert!(!marker.exists(), "a filter named in {named_in} was run");
        fs::remove_file(repo.root.join(named_in)).unwrap();
    }
}

#[test]
fn a_stash_that_git_status_counts_ends_no_scan() {
    let repo = Repo::new("stash");
    repo.git(&["config", "status.showStash", "true"]);
    repo.git(&["worktree", "add", "-q", "-b", "linked", "../w"]);
    repo.write("src/a.rs", "pub fn stashed() {}\n");
    repo.git(&["stash", "-q"]);
    for checkout in [&repo, &repo.beside("w")] {
        checkout.write("src/b.rs", "pub fn edited() {}\n");
        let seen = checkout.try_remembering(&mut checkout.quick());
        assert!(seen.unwrap().files["src/b.rs"].dirty);
    }
}

#[test]
fn a_header_of_git_status_nobody_asked_for_is_skipped() {
    let mut status = status::Status::default();
    status.note(b"# stash 1").unwrap();
    status.note(b"# later 2").unwrap();
    assert!(status == status::Status::default());
    assert!(status.note(b"#stash").is_err());
}

#[test]
fn a_linked_worktree_sees_a_branch_moved_from_the_main_checkout() {
    let repo = Repo::new("linked");
    repo.git(&["worktree", "add", "-q", "-b", "linked", "../w"]);
    let linked = repo.beside("w");
    let mut memo = linked.quick();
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
    let mut memo = Memo {
        settle: SETTLE,
        ..repo.quick()
    };
    for _ in 0..3 {
        repo.remembering(&mut memo);
    }
    assert!(
        memo.files.values().all(|file| !file.seen.trusted),
        "files written just now were trusted"
    );
    let index = memo.found.as_ref().unwrap().index;
    assert!(!index.trusted, "a listing read just now was trusted");
}

#[test]
fn a_branch_that_names_another_ref_moves_with_it() {
    let repo = Repo::new("symref");
    repo.git(&["branch", "target"]);
    repo.git(&["symbolic-ref", "refs/heads/alias", "refs/heads/target"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.commit("two");
    repo.git(&["branch", "-f", "target", "main"]);
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn only_a_commit_not_seen_before_is_opened_for_its_tree() {
    let repo = Repo::new("known-trees");
    repo.git(&["branch", "side"]);
    repo.commit("two");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let known = repo.remembering(&mut memo);
    let side = known.branches.iter().find(|branch| branch.name == "side");
    let (folder, file) = side.unwrap().commit.split_at(2);
    let commit = repo.root.join(".git/objects").join(folder).join(file);
    fs::rename(&commit, repo.base.join("commit")).unwrap();
    assert_eq!(
        repo.try_remembering(&mut memo).map_err(String::from),
        Ok(known)
    );
    assert!(
        scan(&repo.root, far()).is_err(),
        "a new scan did not miss it"
    );
    repo.git(&["worktree", "add", "-q", "--detach", "../w"]);
    let other = repo.beside("w");
    let mut new = other.quick();
    new.begin(crate::store::wall_now_ms());
    let found = scan_with_memo(&other.root, far(), &mut new, true, &[&memo]);
    let error = found.map(drop).map_err(String::from);
    assert_eq!(error, Ok(()), "it opened what another folder had seen");
}

#[test]
fn a_branch_made_moved_or_deleted_is_seen_in_every_store_of_refs() {
    let repo = Repo::new("stores");
    repo.commit("two");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let mut last = repo.remembering(&mut memo);
    let nothing: &[&str] = &["for-each-ref"];
    let pack: &[&str] = &["pack-refs", "--all"];
    let tables: &[&str] = &["refs", "migrate", "--ref-format=reftable"];
    for (store, after) in [(nothing, nothing), (pack, pack), (tables, nothing)] {
        repo.git(store);
        let changes: [&[&str]; 4] = [
            &["branch", "team/one/a", "main"],
            &["branch", "team/one/b", "main"],
            &["branch", "-f", "team/one/a", "main~1"],
            &["branch", "-D", "team/one/b"],
        ];
        for change in changes {
            repo.git(change);
            repo.git(after);
            let now = repo.remembering(&mut memo);
            assert_eq!(now, repo.fresh(), "{store:?} {change:?}");
            assert_ne!(now.branches, last.branches, "{store:?} {change:?}");
            last = now;
        }
        repo.git(&["branch", "-D", "team/one/a"]);
        last = repo.remembering(&mut memo);
    }
}

/// Git compares times in whole seconds and says nothing of a link made in the
/// second of the copy. `SETTLE` is longer, so such a file is still doubted.
#[test]
fn a_hard_link_to_a_file_as_young_as_the_copy_is_seen_at_once() {
    let repo = Repo::new("young-link");
    let mut memo = Memo {
        settle: SETTLE,
        ..repo.quick()
    };
    for _ in 0..3 {
        repo.remembering(&mut memo);
    }
    fs::hard_link(repo.root.join("src/a.rs"), repo.base.join("other-name")).unwrap();
    let linked = repo.remembering(&mut memo);
    assert_eq!(linked.coverage.unreadable_paths, ["src/a.rs"]);
    assert!(!linked.files.contains_key("src/a.rs"));
}

#[test]
fn a_hard_link_to_a_remembered_file_leaves_it_out() {
    let repo = Repo::new("hard-link");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    fs::hard_link(repo.root.join("src/a.rs"), repo.base.join("other-name")).unwrap();
    let linked = repo.remembering(&mut memo);
    assert_eq!(linked.coverage.unreadable_paths, ["src/a.rs"]);
    assert!(!linked.files.contains_key("src/a.rs"));
}

#[test]
fn a_directory_that_becomes_a_repository_is_seen() {
    let repo = Repo::new("nested");
    fs::create_dir_all(repo.root.join("sub/.git")).unwrap();
    repo.write("sub/inner/f.rs", "fn f() {}\n");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.git(&["init", "-q", "sub"]);
    let fresh = scan(&repo.root, far());
    let remembered = repo.try_remembering(&mut memo).map_err(String::from);
    assert_eq!(remembered, fresh);
}

#[test]
fn a_repository_inside_that_loses_its_last_tracked_file_is_seen() {
    let repo = Repo::new("nested-tracked");
    repo.git(&["init", "-q", "src/deep"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.git(&["rm", "-q", "--cached", "src/deep/c.rs"]);
    let fresh = scan(&repo.root, far());
    let remembered = repo.try_remembering(&mut memo).map_err(String::from);
    assert_eq!(remembered, fresh);
}

#[test]
fn a_file_added_beside_untracked_ones_in_a_repository_inside_is_seen() {
    let repo = Repo::new("nested-added");
    repo.write("src/more/old.rs", "fn o() {}\n");
    repo.git(&["init", "-q", "src"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.write("src/more/new.rs", "fn n() {}\n");
    let fresh = repo.fresh();
    assert!(fresh.files.contains_key("src/more/new.rs"));
    assert_eq!(repo.remembering(&mut memo), fresh);
}

#[test]
fn a_checkout_whose_objects_are_gone_is_an_error_not_a_memory() {
    let repo = Repo::new("objects");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    fs::rename(repo.root.join(".git/objects"), repo.base.join("away")).unwrap();
    assert!(repo.try_remembering(&mut memo).is_err());
}

#[test]
fn a_file_in_doubt_is_read_again_and_no_other() {
    let repo = Repo::new("doubt");
    let mut memo = Memo {
        spare: usize::MAX,
        ..repo.quick()
    };
    repo.warm(&mut memo);
    for file in memo.files.values_mut() {
        if let Content::Read(read) = &mut file.content {
            (read.digest, read.blob) = (Some([0; 32]), None);
        }
    }
    memo.relisted = true;
    let digest = |scan: &Snapshot, path: &str| scan.files[path].digest.clone();
    let wrong = Some(crate::ids::sha256::hex(&[0; 32]));
    let seen = repo.remembering(&mut memo);
    assert_eq!(digest(&seen, "src/a.rs"), wrong, "no stamp shows it");
    let reads = memo.reads;
    memo.doubt(["src/a.rs".to_owned(), "gone.rs".to_owned()]);
    let seen = repo.remembering(&mut memo);
    assert_eq!(seen.files["src/a.rs"], repo.fresh().files["src/a.rs"]);
    assert_eq!(digest(&seen, "src/b.rs"), wrong);
    assert_eq!(memo.reads, reads + 1);
    assert!(memo.doubted.is_empty());
}

#[test]
fn a_scan_out_of_time_goes_on_where_it_stopped() {
    let repo = Repo::new("slices");
    let mut memo = Memo {
        slice: Some(Duration::ZERO),
        ..repo.quick()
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

#[test]
fn a_first_map_stamps_a_file_again_only_once_all_are_read() {
    let repo = Repo::new("stamps");
    for n in 0..60 {
        repo.write(&format!("many/f{n:02}.rs"), "fn f() {}\n");
    }
    repo.git(&["add", "."]);
    repo.commit("many");
    let mut memo = Memo {
        slice: Some(Duration::ZERO),
        ..repo.quick()
    };
    let files = repo.fresh().files.len();
    let mut scans = 1;
    while repo.remembering(&mut memo).coverage.omitted > 0 {
        scans += 1;
        if scans == 20 {
            repo.write(".gitignore", "*.log\n");
            repo.write("many/f59.rs", "fn new() {}\n");
        }
        if scans == 40 {
            repo.git(&["add", ".gitignore"]);
        }
    }
    assert!(scans > 40, "{scans} scans");
    let stamped = memo.stamped.get();
    assert!(stamped < 4 * files, "{stamped} stamps for {files} files");
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn an_odd_file_is_left_out_and_named_while_the_rest_is_scanned() {
    let repo = Repo::new("odd");
    for path in ["linked.rs", "piped.rs", "closed.rs"] {
        repo.write(path, "fn odd() {}\n");
    }
    repo.git(&["add", "."]);
    repo.commit("two");
    let mut memo = repo.quick();
    let whole = repo.remembering(&mut memo);
    let long = format!("{0}/{0}/{0}", "d".repeat(200));
    let raw = b"100644 78981922613b2afb6025042ff6bd878ac1994e85\tlatin-\xe9.txt\n";
    let mut child = std::process::Command::new("git")
        .args(["update-index", "--index-info"])
        .current_dir(&repo.root)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), raw).unwrap();
    assert!(child.wait().unwrap().success());
    fs::hard_link(repo.root.join("linked.rs"), repo.base.join("other-name")).unwrap();
    fs::remove_file(repo.root.join("piped.rs")).unwrap();
    let fifo = std::process::Command::new("mkfifo")
        .arg(repo.root.join("piped.rs"))
        .status();
    assert!(fifo.unwrap().success());
    let mode = |mode| fs::set_permissions(repo.root.join("closed.rs"), mode).unwrap();
    mode(fs::Permissions::from_mode(0o0));
    repo.write(r"back\slash.rs", "fn odd() {}\n");
    repo.write(&long, "fn odd() {}\n");
    repo.write("src/a.rs", "pub fn seen() {}\n");
    for scanned in [
        repo.try_remembering(&mut memo),
        scan(&repo.root, far()).map_err(Into::into),
    ] {
        let scanned = scanned.map_err(String::from).unwrap();
        let coverage = &scanned.coverage;
        assert_eq!(coverage.unreadable, 6);
        let named = ["closed.rs", "linked.rs", "piped.rs"];
        assert_eq!(coverage.unreadable_paths, named);
        assert!(scanned.coverage.is_partial());
        let changes = diff(&Some(whole.clone()), &scanned);
        let changed: Vec<_> = changes.iter().map(|change| &change.path).collect();
        assert_eq!(changed, ["src/a.rs"]);
        assert!(changes[0].after.is_some());
    }
    mode(fs::Permissions::from_mode(0o644));
    fs::remove_file(repo.base.join("other-name")).unwrap();
    let healed = repo.remembering(&mut memo);
    assert_eq!(healed.coverage.unreadable_paths, ["piped.rs"]);
    assert_eq!(healed, repo.fresh());
}

#[test]
fn a_tracked_folder_replaced_by_a_file_leaves_its_files_missing() {
    let repo = Repo::new("folder-file");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    fs::remove_dir_all(repo.root.join("src/deep")).unwrap();
    repo.write("src/deep", "fn deep() {}\n");
    let replaced = repo.try_remembering(&mut memo).map_err(String::from);
    let replaced = replaced.unwrap();
    assert_eq!(replaced.files["src/deep/c.rs"].kind, FileKind::Missing);
    assert_eq!(replaced.files["src/deep"].kind, FileKind::Regular);
    assert_eq!(replaced, repo.fresh());
}

#[test]
fn a_scan_is_published_while_the_index_and_head_move_all_the_time() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let repo = Repo::new("restless");
    let mut heads = Vec::new();
    for message in ["two", "three"] {
        repo.commit(message);
        heads.push(fs::read(repo.root.join(".git/refs/heads/main")).unwrap());
    }
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let git = repo.root.join(".git");
    let index = fs::read(git.join("index")).unwrap();
    let put = |name: &str, bytes: &[u8]| {
        fs::write(git.join("moving"), bytes).unwrap();
        fs::rename(git.join("moving"), git.join(name)).unwrap();
    };
    for moves_index in [false, true] {
        let done = AtomicBool::new(false);
        let scans = std::thread::scope(|scope| {
            scope.spawn(|| {
                for head in heads.iter().cycle() {
                    if done.load(Ordering::Relaxed) {
                        return;
                    }
                    if moves_index {
                        put("index", &index);
                    } else {
                        put("refs/heads/main", head);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            });
            let scans: Vec<_> = (0..12)
                .map(|number| {
                    repo.write("src/a.rs", &format!("pub fn seen_{number}() {{}}\n"));
                    repo.try_remembering(&mut memo).map_err(String::from)
                })
                .collect();
            done.store(true, Ordering::Relaxed);
            scans
        });
        let mut digests = BTreeSet::new();
        for scanned in scans {
            let scanned = scanned.unwrap_or_else(|error| panic!("{moves_index}: {error}"));
            assert_eq!(scanned.files.len(), 5);
            assert!(scanned.files["src/a.rs"].dirty);
            digests.insert(scanned.files["src/a.rs"].digest.clone());
        }
        assert_eq!(digests.len(), 12);
        assert_eq!(repo.remembering(&mut memo), repo.fresh());
    }
}

#[test]
fn a_file_moved_between_the_listing_and_the_reading_is_in_one_scan_at_its_new_path() {
    let repo = Repo::new("moved-meanwhile");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    memo.meanwhile = Some(|root| {
        let _ = fs::rename(root.join("src/a.rs"), root.join("src/moved.rs"));
    });
    let moved = repo.remembering(&mut memo);
    assert_eq!(moved.files["src/a.rs"].kind, FileKind::Missing);
    assert!(
        moved.files.contains_key("src/moved.rs"),
        "a move seen by half"
    );
    assert_eq!(moved, repo.fresh());
}

#[test]
fn a_move_that_outruns_every_look_of_a_scan_is_whole_in_the_next_one() {
    let repo = Repo::new("moves-on");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.write("src/b.rs", "pub fn edited() {}\n");
    memo.meanwhile = Some(|root| {
        let places = ["src/a.rs", "src/a1.rs", "src/a2.rs", "src/a3.rs"].map(|at| root.join(at));
        let at = places.iter().position(|place| place.exists()).unwrap();
        fs::rename(&places[at], &places[at + 1]).unwrap();
    });
    memo.looks = 0;
    let during = repo.remembering(&mut memo);
    assert_eq!(memo.looks, 3);
    assert!(during.files["src/b.rs"].dirty, "an edit does not wait");
    let moving = |path: &&String| path.starts_with("src/a");
    assert_eq!(during.files.keys().find(moving), None);
    assert!(during.unobserved.contains("src/a.rs"), "a deletion alone");
    assert!(during.coverage.omitted > 0);
    memo.meanwhile = None;
    memo.begin(crate::store::wall_now_ms());
    let next = plain(&scan_with_memo(&repo.root, far(), &mut memo, false, &[]).unwrap());
    assert_eq!(next.files["src/a.rs"].kind, FileKind::Missing);
    assert_eq!(next, repo.fresh());
    assert!(next.files.contains_key("src/a3.rs"));
}

#[test]
fn files_that_go_on_moving_hold_back_one_scan_and_no_more() {
    let repo = Repo::new("moves-forever");
    repo.write("src/z.rs", "pub fn a() {}\n");
    repo.git(&["add", "."]);
    repo.commit("both names are listed");
    fs::remove_file(repo.root.join("src/z.rs")).unwrap();
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.write("src/new.rs", "pub fn new() {}\n");
    memo.meanwhile = Some(|root| {
        let (one, other) = (root.join("src/a.rs"), root.join("src/z.rs"));
        let (from, to) = if one.exists() {
            (one, other)
        } else {
            (other, one)
        };
        fs::rename(from, to).unwrap();
    });
    for (scan, held) in [true, false, true, false].into_iter().enumerate() {
        let scanned = repo.remembering(&mut memo);
        assert_eq!(memo.held_moves, held);
        assert_eq!(scanned.files.contains_key("src/new.rs"), scan > 0);
    }
}

#[test]
fn a_file_that_stays_deleted_costs_no_further_look() {
    let repo = Repo::new("stays-deleted");
    for number in 0..1000 {
        repo.write(&format!("many/{number}.rs"), "pub fn one() {}\n");
    }
    repo.write("told-not-to-look.rs", "pub fn quiet() {}\n");
    repo.git(&["add", "."]);
    repo.commit("many");
    repo.git(&["update-index", "--assume-unchanged", "told-not-to-look.rs"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let looks = |memo: &mut Memo| {
        memo.looks = 0;
        assert_eq!(repo.remembering(memo), repo.fresh());
        memo.looks
    };
    assert_eq!(looks(&mut memo), 1);
    fs::remove_file(repo.root.join("src/a.rs")).unwrap();
    assert_eq!([looks(&mut memo), looks(&mut memo)], [1, 1]);
    fs::remove_dir_all(repo.root.join("many")).unwrap();
    assert_eq!([looks(&mut memo), looks(&mut memo)], [1, 1]);
    fs::remove_file(repo.root.join("told-not-to-look.rs")).unwrap();
    assert_eq!([looks(&mut memo), looks(&mut memo)], [2, 1]);
    let mut new = repo.quick();
    assert_eq!([looks(&mut new), looks(&mut new)], [2, 1]);
}

#[test]
fn a_file_moved_into_an_ignored_folder_meanwhile_is_a_deletion() {
    let repo = Repo::new("moved-to-ignored");
    fs::create_dir(repo.root.join("out")).unwrap();
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    memo.meanwhile = Some(|root| {
        let _ = fs::rename(root.join("src/a.rs"), root.join("out/a.rs"));
    });
    let moved = repo.remembering(&mut memo);
    assert_eq!(moved.files["src/a.rs"].kind, FileKind::Missing);
    assert_eq!(moved.files.len(), 5);
    assert_eq!(moved, repo.fresh());
}

#[test]
fn an_edit_read_by_a_scan_that_was_dropped_is_in_the_next_one() {
    let repo = Repo::new("dropped");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.write("src/a.rs", "pub fn edited() {}\n");
    std::thread::sleep(Duration::from_millis(15));
    memo.begin(crate::store::wall_now_ms());
    memo.look(&repo.root, far(), &[]).unwrap();
    assert!(memo.read(None, far(), &[]).unwrap().is_some());
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn a_file_written_where_a_sparse_checkout_has_none_is_seen_and_missed_again() {
    let repo = Repo::new("sparse");
    repo.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/src/a.rs"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.write("src/a.rs", "pub fn written() {}\n");
    let fresh = repo.fresh();
    assert!(fresh.files.contains_key("src/a.rs"));
    assert_eq!(repo.remembering(&mut memo), fresh);
    repo.warm(&mut memo);
    fs::remove_file(repo.root.join("src/a.rs")).unwrap();
    let fresh = repo.fresh();
    assert!(!fresh.files.contains_key("src/a.rs"));
    assert_eq!(repo.remembering(&mut memo), fresh);
}

#[test]
fn a_file_that_was_there_before_the_first_scan_of_a_sparse_checkout_is_missed_again() {
    let repo = Repo::new("sparse-before");
    repo.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/src/a.rs"]);
    repo.write("src/a.rs", "pub fn written() {}\n");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    fs::remove_file(repo.root.join("src/a.rs")).unwrap();
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn a_checkout_made_sparse_after_another_worktree_was_is_known_to_be_sparse() {
    let repo = Repo::new("two-sparse");
    repo.git(&["worktree", "add", "-q", "-b", "first", "../v"]);
    repo.git(&["worktree", "add", "-q", "-b", "second", "../w"]);
    let (first, second) = (repo.beside("v"), repo.beside("w"));
    first.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/src/b.rs"]);
    for made in [&repo, &second] {
        let mut memo = made.quick();
        made.warm(&mut memo);
        made.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/src/a.rs"]);
        made.warm(&mut memo);
        made.write("src/a.rs", "pub fn written() {}\n");
        let fresh = made.fresh();
        assert!(fresh.files.contains_key("src/a.rs"));
        assert_eq!(made.remembering(&mut memo), fresh);
    }
}

#[test]
fn reading_has_its_slice_after_every_file_was_looked_at() {
    let repo = Repo::new("wide");
    for at in 0..400 {
        repo.write(&format!("wide/d{}/f{at}.rs", at % 40), "fn f() {}\n");
    }
    repo.git(&["add", "."]);
    repo.commit("wide");
    let mut memo = Memo {
        slice: Some(Duration::from_millis(3)),
        ..repo.quick()
    };
    let scans = 5;
    let mut left = 0;
    for _ in 0..scans {
        left = repo.remembering(&mut memo).coverage.omitted;
    }
    let read = 405 - left;
    assert!(read > 2 * scans, "{read} files in {scans} scans");
}

#[test]
fn a_scan_in_slices_reads_one_even_when_looking_took_all_its_time() {
    let repo = Repo::new("late");
    let mut memo = Memo {
        slice: Some(Duration::from_secs(1)),
        ..repo.quick()
    };
    memo.begin(crate::store::wall_now_ms());
    memo.look(&repo.root, far(), &[]).unwrap();
    let read = memo.read(None, Instant::now(), &[]);
    let read = read.map(|read| plain(&read.unwrap()));
    assert_eq!(read.map_err(String::from), Ok(repo.fresh()));
}

#[test]
fn a_scan_that_had_no_time_to_read_is_not_a_success() {
    let repo = Repo::new("no-time");
    let mut memo = repo.quick();
    memo.begin(crate::store::wall_now_ms());
    memo.look(&repo.root, far(), &[]).unwrap();
    let nothing = memo.read(None, Instant::now() + Duration::from_micros(1), &[]);
    assert!(nothing.is_err(), "a scan that read nothing succeeded");
}

#[test]
fn a_folder_renamed_in_case_alone_is_listed_once() {
    let repo = Repo::new("case");
    repo.write("Fresh/deep/f.rs", "fn f() {}\n");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    fs::rename(repo.root.join("Fresh"), repo.root.join("fresh")).unwrap();
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn a_folder_taken_from_the_disk_and_then_from_the_index_is_forgotten() {
    let repo = Repo::new("gone");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    fs::remove_dir_all(repo.root.join("src/deep")).unwrap();
    repo.remembering(&mut memo);
    repo.git(&["commit", "-qam", "gone"]);
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn a_folder_the_index_spells_otherwise_is_not_listed_twice() {
    let repo = Repo::new("spelling");
    repo.write("New/a.rs", "fn a() {}\n");
    repo.git(&["add", "."]);
    fs::rename(repo.root.join("New"), repo.root.join("new")).unwrap();
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.write("new/b.rs", "fn b() {}\n");
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
    repo.warm(&mut memo);
    repo.git(&["rm", "-q", "--cached", "-r", "New"]);
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn a_merge_that_ends_during_a_scan_is_seen_whole() {
    let repo = Repo::new("merge-ends");
    repo.git(&["branch", "before"]);
    repo.write("src/a.rs", "pub fn merged() {}\n");
    repo.git(&["commit", "-qam", "merged"]);
    repo.git(&["branch", "merged"]);
    repo.git(&["reset", "-q", "--hard", "before"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.git(&["read-tree", "-m", "-u", "before", "merged"]);
    memo.meanwhile = Some(|root| {
        crate::git::test_support::git(root, &["update-ref", "refs/heads/main", "merged"]);
    });
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn a_file_git_was_told_not_to_look_at_is_seen() {
    let repo = Repo::new("assumed");
    repo.git(&["update-index", "--assume-unchanged", "src/a.rs"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.git(&["update-index", "--assume-unchanged", "src/b.rs"]);
    for file in ["src/a.rs", "src/b.rs"] {
        repo.warm(&mut memo);
        repo.write(file, "pub fn edited() {}\n");
        let fresh = repo.fresh();
        assert!(fresh.files[file].dirty);
        assert_eq!(repo.remembering(&mut memo), fresh, "{file}");
    }
}

#[test]
fn a_change_of_line_endings_is_seen() {
    for attributes in [".gitattributes", ".git/info/attributes"] {
        let repo = Repo::new("endings");
        repo.write(attributes, "*.txt text eol=crlf\n*.md text=auto\n");
        repo.write("a.txt", "one\r\ntwo\r\n");
        repo.write("a.md", "one\ntwo\n");
        repo.git(&["add", "."]);
        repo.commit("endings");
        let mut memo = repo.quick();
        for (file, text) in [
            ("a.txt", "one\ntwo\n"),
            ("a.txt", "one\r\ntwo\r\n"),
            ("a.md", "one\r\ntwo\r\n"),
            ("a.md", "one\ntwo\n"),
        ] {
            for add in [false, true] {
                repo.warm(&mut memo);
                let before = repo.remembering(&mut memo).files[file].clone();
                repo.write(file, if add { "three\n" } else { text });
                if add {
                    repo.remembering(&mut memo);
                    repo.write(file, text);
                    repo.git(&["add", file]);
                }
                let fresh = repo.fresh();
                assert!(add || before.digest != fresh.files[file].digest);
                assert_eq!(repo.remembering(&mut memo), fresh, "{attributes} {file}");
            }
        }
    }
}

#[test]
fn edits_in_one_second_with_their_times_put_back_are_seen() {
    let repo = Repo::new("second");
    let mut memo = Memo {
        settle: SETTLE,
        ..repo.quick()
    };
    let file = repo.root.join("src/a.rs");
    let then = fs::metadata(&file).unwrap().modified().unwrap();
    for edit in 10..40 {
        fs::write(&file, format!("pub fn a{edit}() {{}}\n")).unwrap();
        let held = fs::File::options().write(true).open(&file).unwrap();
        held.set_modified(then).unwrap();
        if edit % 3 == 0 {
            repo.git(&["add", "."]);
        }
        assert_eq!(repo.remembering(&mut memo), repo.fresh(), "{edit}");
    }
}

#[test]
fn many_entries_at_once_are_seen() {
    let repo = Repo::new("many");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let beyond_one_thread_of_git = [1100, 2200];
    for files in beyond_one_thread_of_git {
        for text in ["fn one() {}\n", "fn two() {}\n"] {
            for at in 0..files {
                repo.write(&format!("wide/d{}/f{at}.rs", at % 40), text);
            }
            repo.git(&["add", "."]);
            assert_eq!(repo.remembering(&mut memo), repo.fresh());
            repo.commit("many");
            assert_eq!(repo.remembering(&mut memo), repo.fresh());
        }
    }
    repo.git(&["checkout", "-q", "HEAD~2"]);
    assert_eq!(repo.remembering(&mut memo), repo.fresh());
}

#[test]
fn an_untracked_repository_inside_is_left_out_and_named() {
    let repo = Repo::new("inside");
    repo.write("sub/f.rs", "fn f() {}\n");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let before = repo.remembering(&mut memo);
    repo.git(&["init", "-q", "sub"]);
    repo.write("src/a.rs", "pub fn edited() {}\n");
    let fresh = repo.fresh();
    assert_eq!(repo.remembering(&mut memo), fresh);
    assert_eq!(fresh.coverage.submodule_paths, ["sub"]);
    let changes = crate::git::observer::diff(&Some(before), &fresh);
    let changed: Vec<_> = changes.iter().map(|change| &*change.path).collect();
    assert_eq!(changed, ["src/a.rs"], "its files are not gone");
}

#[test]
fn a_repository_that_comes_where_git_lists_no_file_is_named() {
    let repo = Repo::new("inside-bare");
    repo.write(".gitignore", "*.log\n");
    repo.write("ignored/f.log", "f\n");
    fs::create_dir(repo.root.join("bare")).unwrap();
    repo.commit("rules");
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    for folder in ["bare", "ignored"] {
        repo.git(&["init", "-q", folder]);
        assert_eq!(repo.remembering(&mut memo), repo.fresh(), "{folder}");
    }
}

#[test]
fn tracked_files_that_return_to_a_repository_inside_are_seen() {
    let repo = Repo::new("inside-tracked");
    repo.write("sub/f.rs", "fn f() {}\n");
    repo.git(&["add", "sub"]);
    repo.commit("sub");
    repo.git(&["init", "-q", "sub"]);
    repo.git(&["rm", "-q", "--cached", "sub/f.rs"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    repo.git(&["reset", "-q"]);
    repo.write("sub/new.rs", "fn new() {}\n");
    let fresh = repo.fresh();
    assert!(fresh.files.contains_key("sub/new.rs"));
    assert_eq!(repo.remembering(&mut memo), fresh);
}

/// A file as young as the copy keeps the new copy from being used again, so
/// the one before it stays, with the index it was made for.
#[test]
fn an_index_that_goes_back_to_what_the_copy_holds_is_seen() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new("back");
    let mut memo = repo.quick();
    dated_ago(&repo.root.join("src/a.rs"), 3600);
    repo.warm(&mut memo);
    for mode in [0o755, 0o644] {
        let path = repo.root.join("src/a.rs");
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        repo.write("src/b.rs", "pub fn young() {}\n");
        repo.git(&["add", "src"]);
        for _ in 0..2 {
            std::thread::sleep(Duration::from_millis(15));
            assert_eq!(repo.remembering(&mut memo), repo.fresh(), "{mode:o}");
        }
    }
}

struct Dice(u64);

impl Dice {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % end
    }

    fn of<'a>(&mut self, among: &[&'a str]) -> &'a str {
        among[self.below(among.len())]
    }
}

const FOLDERS: &[&str] = &["src", "src/deep", "lib", "lib/x/y", "new", "New", "out"];
const NAMES: &[&str] = &["a.rs", "A.rs", "b.rs", "c.rs", "n.log", "z.rs"];
const RULES: &[&str] = &["", "*.log\n", "*.log\nout/\n", "z.rs\n", "deep/\n!a.rs\n"];

fn random_step(repo: &Repo, dice: &mut Dice) -> String {
    let git = |args: &[&str]| {
        let _ = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(&repo.root)
            .output()
            .unwrap();
        format!("git {args:?}")
    };
    let folder = dice.of(FOLDERS);
    let file = format!("{folder}/{}", dice.of(NAMES));
    let (at, below) = (repo.root.join(&file), repo.root.join(folder));
    let other = format!("{}/{}", dice.of(FOLDERS), dice.of(NAMES));
    match dice.below(27) {
        0..=4 => {
            let _ = fs::create_dir_all(&below);
            let _ = fs::write(&at, format!("fn f{}() {{}}\n", dice.below(90) + 10));
            format!("write {file}")
        }
        5 | 6 => {
            let _ = fs::rename(&at, repo.root.join(&other));
            format!("rename {file} to {other}")
        }
        7 => {
            let to = dice.of(FOLDERS);
            let _ = fs::rename(&below, repo.root.join(to));
            format!("rename {folder} to {to}")
        }
        8 | 9 => {
            let _ = fs::remove_file(&at);
            format!("remove {file}")
        }
        10 => {
            let _ = fs::remove_dir_all(&below);
            format!("remove {folder}")
        }
        11 => {
            use std::os::unix::fs::PermissionsExt;
            let mode = [0o755, 0o644][dice.below(2)];
            let _ = fs::set_permissions(&at, fs::Permissions::from_mode(mode));
            format!("mode {mode:o} on {file}")
        }
        12 => {
            let ignore = dice.of(&[".gitignore", "src/.gitignore", ".git/info/exclude"]);
            let _ = fs::write(repo.root.join(ignore), dice.of(RULES));
            format!("rules in {ignore}")
        }
        13 => git(&["add", "-A", "."]),
        14 => git(&["commit", "-qam", "step"]),
        15 => git(&["update-index", "-q", "--refresh"]),
        16 => git(&["rm", "-q", "-r", "--cached", "--ignore-unmatch", folder]),
        17 => git(&["checkout", "-q", "-f", "--", "."]),
        18 => git(&[
            "sparse-checkout",
            "set",
            "--no-cone",
            "/*",
            &format!("!/{file}"),
        ]),
        19 => git(&["sparse-checkout", "disable"]),
        20 | 21 => {
            let then = fs::metadata(&at).and_then(|held| held.modified());
            let length = fs::read(&at).map_or(0, |text| text.len());
            let text = format!("fn g{}() {{}}\n", dice.below(90) + 10);
            if let Ok(then) = then
                && length == text.len()
            {
                fs::write(&at, text).unwrap();
                let held = fs::File::options().write(true).open(&at).unwrap();
                held.set_modified(then).unwrap();
            }
            format!("write {file}, its old times put back")
        }
        22 | 23 => git(&["switch", "-q", "-f", dice.of(&["one", "two"])]),
        24 => elsewhere(repo, dice),
        _ => {
            let _ = fs::create_dir_all(&below);
            git(&["init", "-q", folder])
        }
    }
}

fn elsewhere(repo: &Repo, dice: &mut Dice) -> String {
    let steps: &[&[&str]] = &[
        &["commit", "-q", "--allow-empty", "-m", "elsewhere"],
        &["branch", "-f", "moved", "HEAD"],
        &["sparse-checkout", "set", "--no-cone", "/*", "!/src/b.rs"],
        &["sparse-checkout", "disable"],
    ];
    let step = steps[dice.below(steps.len())];
    let mut other = std::process::Command::new("git");
    other.args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"]);
    other.arg("-C").arg(repo.base.join("w"));
    let _ = other.args(step).output().unwrap();
    format!("elsewhere {step:?}")
}

fn no_repository_inside(repo: &Repo) {
    for folder in FOLDERS {
        let _ = fs::remove_dir_all(repo.root.join(folder).join(".git"));
    }
}

fn unfinished_scan(repo: &Repo, memo: &mut Memo, dice: &mut Dice) -> String {
    memo.begin(crate::store::wall_now_ms());
    let given = Duration::from_micros(dice.below(120_000) as u64);
    let way = dice.below(5);
    if way == 0 {
        let _ = scan_with_memo(&repo.root, Instant::now() + given, memo, true, &[]);
        return format!("scan for {given:?}");
    }
    if way == 1 {
        memo.slice = Some(Duration::ZERO);
        let _ = scan_with_memo(&repo.root, far(), memo, true, &[]);
        memo.slice = None;
        return "scan and read one file".into();
    }
    let mut met = String::new();
    if way == 2 {
        met = random_step(repo, dice);
    }
    if memo.look(&repo.root, far(), &[]).is_ok() {
        if way == 3 {
            met = random_step(repo, dice);
        }
        let read = memo.read(None, far(), &[]);
        if way == 4 {
            met = random_step(repo, dice);
        }
        if let Ok(read) = read
            && dice.below(2) == 0
        {
            memo.publish(read);
            return format!("scan {way}, meeting: {met}");
        }
    }
    format!("drop a scan {way}, meeting: {met}")
}

/// What a glance misses is a new file in a folder that held nothing Git lists.
fn only_beside_ignored_files(last: &Snapshot, now: &Snapshot, step: &str) {
    assert_eq!(
        (&last.head, &last.branch),
        (&now.head, &now.branch),
        "{step}"
    );
    assert_eq!(last.branches, now.branches, "{step}");
    for (path, version) in &last.files {
        assert_eq!(now.files.get(path), Some(version), "{step}: {path}");
    }
    for path in now
        .files
        .keys()
        .filter(|path| !last.files.contains_key(*path))
    {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let listed = |known: &String| known.starts_with(&format!("{folder}/"));
        assert!(
            !folder.is_empty() && !last.files.keys().any(listed),
            "{step}: {path}"
        );
    }
}

/// After each step of a random history, and whatever scans were cut short on
/// the way, a remembering scan answers what a fresh one does. Errors count for
/// nothing: what causes one is taken away and the scans are compared again.
/// `LANGSPAN_SCAN_SEED` runs another history.
fn random_history(seed: u64) {
    let given = std::env::var("LANGSPAN_SCAN_SEED").ok();
    let seed = given.map_or(seed, |seed| seed.parse().unwrap());
    let main = Repo::new(&format!("history-{seed}"));
    main.git(&["branch", "one"]);
    main.git(&["branch", "two"]);
    main.git(&["worktree", "add", "-q", "-b", "other", "../w"]);
    let mut dice = Dice(seed);
    let mut memo = main.quick();
    let mut history = Vec::new();
    let mut agreed = 0;
    let mut settled = false;
    while agreed < 25 {
        if std::mem::take(&mut settled) {
            let before = memo.glance();
            let step = random_step(&main, &mut dice);
            if !step.starts_with("rules in")
                && memo.glance() == before
                && let Ok(now) = scan(&main.root, far())
            {
                let seen = main.glancing(&mut memo, before);
                only_beside_ignored_files(&seen, &now, &step);
            }
            history.push(step);
        }
        for _ in 0..=dice.below(3) {
            history.push(random_step(&main, &mut dice));
            if dice.below(3) == 0 {
                std::thread::sleep(Duration::from_millis(12));
            }
            if dice.below(3) == 0 {
                history.push(unfinished_scan(&main, &mut memo, &mut dice));
            }
        }
        let fresh = scan(&main.root, far());
        let remembered = main.try_remembering(&mut memo).map_err(String::from);
        if remembered != fresh {
            let files = |scan: &Result<Snapshot, String>| {
                scan.as_ref()
                    .map(|scan| (scan.files.clone(), scan.unobserved.clone()))
                    .map_err(Clone::clone)
            };
            panic!(
                "seed {seed}, after {history:#?}\nremembered {:#?}\nfresh {:#?}",
                files(&remembered),
                files(&fresh)
            );
        }
        if let Err(error) = &fresh {
            assert!(
                history.len() < 400,
                "seed {seed}: {error}, after {history:#?}"
            );
            history.push(format!("-- the same error: {error}"));
            no_repository_inside(&main);
            continue;
        }
        agreed += 1;
        settled = true;
        history.push("-- the same".into());
    }
    let failed = history.iter().filter(|step| step.contains("same error"));
    println!(
        "seed {seed}: {} steps, {} errors",
        history.len(),
        failed.count()
    );
}

#[test]
fn a_remembering_scan_equals_a_fresh_one_through_a_random_history() {
    random_history(2);
}

#[test]
fn a_remembering_scan_equals_a_fresh_one_through_another_random_history() {
    random_history(0x5ca9_0001);
}

fn first_scan_and_reads_of_new_worktree(
    repo: &Repo,
    known: &Memo,
    name: &str,
    with: &[&str],
) -> (Repo, Snapshot, usize) {
    let other = repo.beside(name);
    let path = other.root.to_str().unwrap();
    repo.git(&[with, &["worktree", "add", "-q", "--detach", path]].concat());
    index_is_newer_than_its_files(&other, with);
    std::thread::sleep(Duration::from_millis(15));
    let mut memo = other.quick();
    memo.meanwhile = Some(|root| {
        if root.ends_with("edited") {
            fs::write(root.join("src/a.rs"), "pub fn z() {}\n").unwrap();
        }
    });
    let found = other.borrowing(&mut memo, known);
    (other, found, memo.reads)
}

#[test]
fn a_new_folder_reads_only_what_no_other_folder_has_read() {
    let repo = Repo::new("lent");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    let (other, found, reads) = first_scan_and_reads_of_new_worktree(&repo, &known, "same", &[]);
    assert_eq!(found, other.fresh());
    assert_eq!(reads, 1, "only the symbolic link is read");

    for (name, as_long) in [("two", "pub fn b() {}\n"), ("three", "pub fn c() {}\n")] {
        repo.write("src/a.rs", as_long);
        repo.git(&["add", "."]);
        repo.commit(name);
        let (other, found, reads) = first_scan_and_reads_of_new_worktree(&repo, &known, name, &[]);
        assert_eq!(found, other.fresh(), "{name}");
        assert_eq!(reads, 2, "the link and the file that differs");
        repo.remembering(&mut known);
    }
}

#[test]
fn a_clone_that_shares_objects_borrows_like_a_worktree() {
    let repo = Repo::new("lent-clone");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    repo.git(&["clone", "-q", "--shared", ".", "../clone"]);
    let clone = repo.beside("clone");
    std::thread::sleep(Duration::from_millis(15));
    let mut memo = clone.quick();
    let found = clone.borrowing(&mut memo, &known);
    assert_eq!(found, clone.fresh());
    assert_eq!(memo.reads, 1, "only the symbolic link is read");
}

#[test]
fn a_checkout_with_other_bytes_than_the_blob_is_read() {
    let repo = Repo::new("lent-other-bytes");
    repo.write(".gitattributes", "*.rs filter=shift\n");
    repo.git(&["add", "."]);
    repo.commit("a filter nobody configured");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    let digest = |bytes: &[u8]| Some(crate::ids::sha256::hex(&crate::ids::sha256::digest(bytes)));

    let (other, found, _) =
        first_scan_and_reads_of_new_worktree(&repo, &known, "crlf", &["-c", "core.autocrlf=true"]);
    assert_eq!(found, other.fresh());
    assert_eq!(found.files["src/a.rs"].digest, digest(b"pub fn a() {}\r\n"));

    repo.git(&["config", "filter.shift.smudge", "tr a-y b-z"]);
    repo.git(&["config", "filter.shift.clean", "tr b-z a-y"]);
    let (other, found, _) = first_scan_and_reads_of_new_worktree(&repo, &known, "filter", &[]);
    assert_eq!(found, other.fresh());
    assert_eq!(found.files["src/a.rs"].digest, digest(b"qvc go b() {}\n"));
}

#[test]
fn a_checkout_in_another_encoding_of_the_same_size_is_read() {
    let repo = Repo::new("lent-encoding");
    repo.write("src/a.rs", "// \u{434}\u{430}\n");
    repo.git(&["add", "."]);
    repo.commit("two letters of two bytes in UTF-8 and in GBK");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    repo.write(
        ".git/info/attributes",
        "src/a.rs working-tree-encoding=GBK\n",
    );
    let (other, found, _) = first_scan_and_reads_of_new_worktree(&repo, &known, "gbk", &[]);
    assert_eq!(
        fs::read(other.root.join("src/a.rs")).unwrap(),
        b"// \xa7\xd5\xa7\xd1\n"
    );
    assert_eq!(found, other.fresh());
}

#[test]
fn a_file_written_after_git_was_asked_is_read() {
    let repo = Repo::new("lent-late");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    let (other, found, reads) = first_scan_and_reads_of_new_worktree(&repo, &known, "edited", &[]);
    assert_eq!(
        found.files["src/a.rs"].digest,
        other.fresh().files["src/a.rs"].digest
    );
    assert_eq!(reads, 2, "the link and the file written meanwhile");
}

#[test]
fn a_file_git_was_told_not_to_look_at_is_not_borrowed() {
    let repo = Repo::new("lent-assumed");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    repo.git(&["worktree", "add", "-q", "--detach", "../w"]);
    let other = repo.beside("w");
    other.git(&["update-index", "--assume-unchanged", "src/a.rs"]);
    other.write("src/a.rs", "pub fn z() {}\n");
    std::thread::sleep(Duration::from_millis(15));
    let found = other.borrowing(&mut other.quick(), &known);
    assert_eq!(found, other.fresh());
}

#[test]
fn a_borrowed_file_is_read_once_git_says_otherwise_of_it() {
    let repo = Repo::new("lent-wrongly");
    let mut known = repo.quick();
    repo.remembering(&mut known);
    for step in ["git reports it", "the index holds another blob"] {
        repo.git(&["worktree", "add", "-q", "-f", "--detach", "../w"]);
        let other = repo.beside("w");
        index_is_newer_than_its_files(&other, &[]);
        std::thread::sleep(Duration::from_millis(15));
        let mut memo = Memo {
            spare: 1024,
            ..other.quick()
        };
        other.borrowing(&mut memo, &known);
        let Content::Read(borrowed) = &mut memo.files.get_mut("src/a.rs").unwrap().content else {
            panic!("it was not read");
        };
        borrowed.digest = Some([7; 32]);
        other.write("new.rs", "fn new() {}\n");
        let wrong = other.borrowing(&mut memo, &known);
        assert_ne!(wrong, other.fresh(), "nothing shows it yet");
        if step == "git reports it" {
            other.git(&["update-index", "--chmod=+x", "src/a.rs"]);
        } else if let Content::Read(borrowed) = &mut memo.files.get_mut("src/a.rs").unwrap().content
        {
            borrowed.blob = Some("0".repeat(40).into());
            memo.published = None;
        }
        let found = other.borrowing(&mut memo, &known);
        assert_eq!(found, other.fresh(), "{step}");
    }
}

#[test]
fn the_copy_of_the_index_is_as_old_as_the_index() {
    let repo = Repo::new("copy-age");
    let mut memo = repo.quick();
    let modified = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    for secs in [3600, 60] {
        dated_ago(&repo.root.join(".git/index"), secs);
        repo.remembering(&mut memo);
        assert_eq!(
            modified(&repo.root.with_extension("index")),
            modified(&repo.root.join(".git/index")),
            "Git reads a file as young as its index again"
        );
    }
}

#[test]
fn checkouts_hold_only_what_differs_from_the_lines_they_share() {
    let repo = Repo::new("common");
    for n in 0..40 {
        repo.write(&format!("many/f{n}.rs"), &format!("fn f{n}() {{}}\n"));
    }
    repo.git(&["add", "."]);
    repo.commit("many");
    let mut first = repo.quick();
    repo.warm(&mut first);
    assert!(first.files.is_empty(), "all of it is on lines");
    let (other, _, _) = first_scan_and_reads_of_new_worktree(&repo, &first, "other", &[]);
    let mut second = other.quick();
    let settle = |memo: &mut Memo| {
        std::thread::sleep(Duration::from_millis(15));
        let found = other.borrowing(memo, &first);
        assert_eq!(found, other.fresh());
        let look = memo.published.as_ref().unwrap();
        assert!(Arc::ptr_eq(&memo.common, &look.files.common));
        (memo.files.len(), look.files.own.len())
    };
    settle(&mut second);
    assert_eq!(settle(&mut second), (0, 0));
    assert!(Arc::ptr_eq(&second.common, &first.common));

    other.write("many/f3.rs", "fn mine() {}\n");
    fs::remove_file(other.root.join("many/f4.rs")).unwrap();
    other.write("many/new.rs", "fn new() {}\n");
    settle(&mut second);
    assert_eq!(settle(&mut second), (3, 3));
    other.git(&["rm", "-rq", "--cached", "many"]);
    settle(&mut second);
    other.git(&["reset", "-q", "--hard"]);
    settle(&mut second);
    settle(&mut second);
    assert_eq!(settle(&mut second), (1, 1), "the untracked file alone");
    assert!(Arc::ptr_eq(&second.common, &first.common), "and none anew");
}

#[test]
fn a_file_written_again_right_after_the_look_is_seen_at_its_old_size() {
    let repo = Repo::new("same-tick");
    std::thread::sleep(SETTLE + Duration::from_millis(500));
    let mut memo = Memo {
        spare: 0,
        ..Memo::default()
    };
    repo.remembering(&mut memo);
    assert!(memo.files.is_empty(), "every stamp is old enough");
    for text in ["pub fn b() {}\n", "pub fn c() {}\n", "pub fn d() {}\n"] {
        repo.write("src/a.rs", text);
        assert_eq!(repo.remembering(&mut memo), repo.fresh());
        assert!(memo.files.contains_key("src/a.rs"), "too young for a line");
    }
}

#[test]
fn a_damaged_old_blob_costs_only_its_own_digest() {
    use crate::git::observer::{diff_from, with_digests};
    let repo = Repo::new("damaged");
    let large: String = (0..30000).map(|n| format!("{n}\n")).collect();
    for n in 0..80 {
        let name = format!("f{n}");
        repo.write(&name, if n == 0 { &large } else { "old" });
        repo.age(&name, 60);
    }
    repo.commit_aged(&[]);
    let mut memo = Memo::sliced(repo.base.join("index"), Duration::from_secs(5));
    let mut scan = || {
        memo.begin(crate::store::wall_now_ms() + 5000);
        scan_with_memo(&repo.root, far(), &mut memo, true, &[]).unwrap()
    };
    let first = scan();
    let held = first.files.get("f0").unwrap();
    assert!(held.digest.is_none() && first.files.get("f1").unwrap().digest.is_none());
    let id = held.blob.unwrap();
    let object = repo.root.join(".git/objects").join(&id[..2]).join(&id[2..]);
    let bytes = fs::read(&object).unwrap();
    fs::remove_file(&object).unwrap();
    fs::write(object, &bytes[..4096]).unwrap();
    repo.write("f0", "new zero");
    repo.write("f1", "new one");
    let changes = diff_from(Some(&first), &scan());
    assert!(with_digests(&repo.root, changes.clone(), Instant::now()).is_err());
    let changes = with_digests(&repo.root, changes, far()).unwrap();
    let digest = |text: &str| {
        Some(crate::ids::sha256::hex(&crate::ids::sha256::digest(
            text.as_bytes(),
        )))
    };
    let [bad, good] = &changes[..] else {
        panic!("{changes:?}")
    };
    assert_eq!(bad.path, "f0");
    assert!(bad.before_unknown);
    assert_eq!(bad.after.as_ref().unwrap().digest, digest("new zero"));
    assert_eq!(good.path, "f1");
    assert!(!good.before_unknown);
    assert_eq!(good.before.as_ref().unwrap().digest, digest("old"));
    assert_eq!(good.after.as_ref().unwrap().digest, digest("new one"));
}

#[test]
fn the_first_scan_lists_a_blob_over_the_limit_as_too_large() {
    let repo = Repo::new("large-blob");
    for n in 0..64 {
        repo.write(&format!("f{n}"), "small");
    }
    repo.write("big", &"x".repeat(Limits::default().max_file_bytes + 1));
    repo.commit_aged(&["big", "f0"]);
    let mut memo = Memo::sliced(repo.base.join("index"), Duration::from_secs(5));
    memo.begin(crate::store::wall_now_ms() + 5000);
    let look = scan_with_memo(&repo.root, far(), &mut memo, true, &[]).unwrap();
    assert!(look.files.get("f0").unwrap().digest.is_none());
    assert_eq!(look.coverage.too_large_paths, ["big"]);
    assert_eq!(look.unread["big"], Unread::TooLarge);
    assert!(!look.files.has("big"));
}

#[test]
fn a_glance_sees_a_new_branch_in_a_reftable() {
    let repo = Repo::new("glance-tables");
    let migrate = ["refs", "migrate", "--ref-format=reftable"];
    if !crate::git::test_support::try_git(&repo.root, &migrate).0 {
        return;
    }
    let mut memo = repo.quick();
    repo.remembering(&mut memo);
    let before = memo.glance();
    repo.git(&["branch", "new"]);
    let seen = repo.glancing(&mut memo, before);
    assert!(seen.branches.iter().any(|branch| branch.name == "new"));
}

struct Taken {
    look: Arc<Look>,
    files: BTreeSet<String>,
}

impl Repo {
    fn age(&self, path: &str, seconds_ago: u64) {
        let file = fs::File::options().write(true).open(self.root.join(path));
        let then = std::time::SystemTime::now() - Duration::from_secs(seconds_ago);
        file.unwrap().set_modified(then).unwrap();
    }

    /// A first scan, and the files whose bytes it has from Git alone.
    fn first_scan(&self) -> Taken {
        std::thread::sleep(Duration::from_millis(15));
        let mut memo = Memo {
            fewest: 0,
            spare: usize::MAX,
            ..self.quick()
        };
        memo.begin(crate::store::wall_now_ms());
        let look = scan_with_memo(&self.root, far(), &mut memo, true, &[]).unwrap();
        let files = look.files.plain();
        let taken = files.into_iter().filter(|(_, held)| held.digest.is_none());
        let files = taken.map(|(path, _)| path).collect();
        assert_eq!(plain(&look), self.fresh());
        Taken { look, files }
    }

    fn commit_aged(&self, paths: &[&str]) {
        paths.iter().for_each(|path| self.age(path, 60));
        self.git(&["add", "-A"]);
        self.commit("aged");
    }
}

#[test]
fn a_file_git_vouches_for_is_taken_as_its_blob_and_every_other_is_read() {
    let repo = Repo::new("taken");
    let all = [".gitignore", "src/a.rs", "src/b.rs", "src/deep/c.rs"];
    repo.commit_aged(&all);
    assert_eq!(repo.first_scan().files, all.map(str::to_owned).into());

    repo.write("src/b.rs", "pub fn z() {}\n");
    repo.write("new.rs", "pub fn new() {}\n");
    repo.git(&["update-index", "--assume-unchanged", "src/a.rs"]);
    repo.write("src/a.rs", "pub fn y() {}\n");
    repo.age("src/a.rs", 60);
    let left = [".gitignore", "src/deep/c.rs"];
    assert_eq!(repo.first_scan().files, left.map(str::to_owned).into());

    fs::hard_link(repo.root.join("src/deep/c.rs"), repo.base.join("link")).unwrap();
    assert_eq!(repo.first_scan().files, [".gitignore".to_owned()].into());
}

#[test]
fn a_file_as_young_as_the_index_is_read() {
    let repo = Repo::new("taken-young");
    repo.commit_aged(&["src/a.rs", "src/b.rs"]);
    let index = repo.root.join(".git/index");
    let written = fs::metadata(&index).unwrap().modified().unwrap();
    let file = fs::File::options()
        .write(true)
        .open(repo.root.join("src/a.rs"))
        .unwrap();
    file.set_modified(written).unwrap();
    repo.git(&["update-index", "--refresh"]);
    fs::File::options()
        .write(true)
        .open(&index)
        .unwrap()
        .set_modified(written)
        .unwrap();
    let taken = repo.first_scan().files;
    assert!(
        !taken.contains("src/a.rs") && taken.contains("src/b.rs"),
        "{taken:?}"
    );
}

#[test]
fn what_git_rewrites_is_read_wherever_the_rule_is_written() {
    let repo = Repo::new("taken-rewritten");
    let all = ["a.f", "b.i", "c.e", "d.txt", "e.f"];
    for file in all {
        repo.write(file, "$Id$ one\n");
    }
    repo.commit_aged(&all);
    let rules = [
        "*.f filter=x\n*.i ident\n*.e working-tree-encoding=UTF-8\n*.txt text\n",
        "*.f text filter=x\n*.i text ident\n*.e text working-tree-encoding=UTF-8\n*.txt text eol=lf\n",
    ];
    for rules in rules {
        for place in [".git/info/attributes", "../global", ".gitattributes"] {
            repo.write(place, rules);
            let global = repo.base.join("global");
            repo.git(&["config", "core.attributesFile", global.to_str().unwrap()]);
            let taken = repo.first_scan().files;
            fs::remove_file(repo.root.join(place)).unwrap();
            let of_these = taken.iter().filter(|path| all.contains(&&***path));
            assert_eq!(of_these.collect::<Vec<_>>(), ["d.txt"], "{place}: {rules}");
        }
    }
}

const ENDINGS: [&str; 6] = ["", "text", "text=auto", "-text", "text eol=crlf", "eol=lf"];
const TEXTS: [&str; 7] = [
    "",
    "a\n",
    "a\r\n",
    "a\nb\r\nc",
    "a\rb\n",
    "\u{0}a\n",
    "\r\n\n\r\r\n",
];

#[test]
fn no_change_of_line_endings_leaves_the_size_as_it_was() {
    let repo = Repo::new("taken-endings");
    let mut dice = Dice(7);
    let mut rules = String::new();
    for (at, rule) in ENDINGS.iter().enumerate() {
        rules += &format!("e{at}/* {rule}\n");
        for file in 0..8 {
            let parts = (0..=dice.below(3)).map(|_| dice.of(&TEXTS));
            repo.write(&format!("e{at}/{file}"), &parts.collect::<String>());
        }
    }
    repo.write(".gitattributes", &rules);
    repo.git(&["-c", "core.autocrlf=false", "add", "."]);
    repo.commit("all endings");
    let mut converted = 0;
    for (at_checkout, later) in [("true", "false"), ("false", "true")] {
        repo.git(&["config", "core.autocrlf", at_checkout]);
        repo.git(&["rm", "-rq", "--cached", "."]);
        repo.git(&["reset", "-q", "--hard"]);
        for at in 0..ENDINGS.len() * 8 {
            repo.age(&format!("e{}/{}", at / 8, at % 8), 60);
        }
        repo.git(&["add", "--renormalize", "."]);
        repo.git(&["reset", "-q", "--mixed"]);
        for setting in [at_checkout, later] {
            repo.git(&["config", "core.autocrlf", setting]);
            let taken = repo.first_scan();
            assert!(taken.files.len() > 20, "{} taken", taken.files.len());
            converted += taken.look.files.plain().len() - taken.files.len();
        }
    }
    assert!(converted > 20, "{converted} were not their blob");
}

#[test]
fn a_repository_of_sha_256_is_taken_by_ids_of_that_kind() {
    let repo = Repo::new("taken-sha256");
    let other = repo.beside("other");
    fs::create_dir_all(&other.root).unwrap();
    other.git(&["init", "-q", "--object-format=sha256", "."]);
    other.write("a.rs", "pub fn a() {}\n");
    other.commit_aged(&["a.rs"]);
    let taken = other.first_scan();
    assert_eq!(taken.files, ["a.rs".to_owned()].into());
    let held = taken.look.files.get("a.rs").unwrap();
    assert_eq!(held.blob.unwrap().len(), 64);
}

#[test]
fn a_file_with_other_bytes_than_git_says_is_read_once_the_index_finds_out() {
    let repo = Repo::new("taken-wrongly");
    repo.git(&["config", "filter.shift.smudge", "tr a-y b-z"]);
    repo.git(&["config", "filter.shift.clean", "tr b-z a-y"]);
    repo.write(".git/info/attributes", "src/a.rs filter=shift\n");
    fs::remove_file(repo.root.join("src/a.rs")).unwrap();
    repo.git(&["checkout", "-q", "src/a.rs"]);
    repo.write("src/a.rs", "pub fn shifted() {}\n");
    repo.commit_aged(&["src/a.rs", "src/b.rs"]);
    fs::remove_file(repo.root.join(".git/info/attributes")).unwrap();
    std::thread::sleep(Duration::from_millis(15));

    repo.git(&["worktree", "add", "-q", "--detach", "../w"]);
    let other = repo.beside("w");
    let mut unshifted = other.quick();
    other.remembering(&mut unshifted);
    let mut memo = Memo {
        fewest: 0,
        ..repo.quick()
    };
    let mut index = crate::graph::Index::open(&repo.base.join("graph.sqlite3")).unwrap();
    let mut held = |memo: &mut Memo| {
        memo.begin(crate::store::wall_now_ms());
        let look = scan_with_memo(&repo.root, far(), memo, true, &[&unshifted]).unwrap();
        index.follow("w", &repo.root, 0, &look, far()).unwrap();
        let found = index.symbols_in("w", "src/a.rs").unwrap();
        (plain(&look), found.len())
    };
    let (wrong, symbols) = held(&mut memo);
    assert_ne!(wrong, repo.fresh(), "Git vouches for it, and its size fits");
    assert_eq!(
        symbols, 0,
        "the index takes no bytes but those it was told of"
    );
    let (read, symbols) = held(&mut memo);
    assert_eq!(read, repo.fresh());
    assert_eq!(symbols, 1);
}

#[test]
fn what_can_never_be_a_line_does_not_have_the_lines_written_again() {
    let repo = Repo::new("lines-kept");
    for n in 0..40 {
        repo.write(&format!("on/f{n}.rs"), &format!("fn f{n}() {{}}\n"));
        repo.write(&format!("off/f{n}.rs"), &format!("fn g{n}() {{}}\n"));
    }
    repo.git(&["add", "."]);
    repo.commit("many");
    repo.git(&["worktree", "add", "-q", "--detach", "../w"]);
    let mut memo = repo.quick();
    repo.warm(&mut memo);
    let on_lines = |memo: &Memo| memo.common.lines.len();
    assert_eq!(on_lines(&memo), 85);

    let mut edits = 0;
    let mut kept_through_an_edit = |repo: &Repo, memo: &mut Memo, file: &str| {
        repo.warm(memo);
        let lines = memo.common.clone();
        edits += 1;
        repo.write(file, &format!("fn edit{edits}() {{}}\n"));
        repo.remembering(memo);
        assert_eq!(repo.remembering(memo), repo.fresh());
        assert!(Arc::ptr_eq(&lines, &memo.common), "{file}");
    };
    repo.git(&["sparse-checkout", "set", "--no-cone", "/on/"]);
    repo.warm(&mut memo);
    assert_eq!(on_lines(&memo), 40, "none for a file that is not there");
    kept_through_an_edit(&repo, &mut memo, "on/f1.rs");

    let other = repo.beside("w");
    other.git(&["sparse-checkout", "set", "--no-cone", "/on/"]);
    let mut second = other.quick();
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(15));
        other.borrowing(&mut second, &memo);
    }
    assert!(Arc::ptr_eq(&second.common, &memo.common), "shared as well");

    for n in 0..60 {
        repo.write(&format!("on/new{n}.rs"), &format!("fn n{n}() {{}}\n"));
    }
    kept_through_an_edit(&repo, &mut memo, "on/f1.rs");
}
