use super::*;
use crate::git::{
    observer::{
        FileKind, FileVersion,
        memo::{Memo, tests::quick},
        scan_with_memo,
    },
    test_support::git,
};
use crate::store::work;
use std::{fs, time::Duration};

const SAME: &str = "pub fn same() {}\n";

struct Checkout {
    dir: PathBuf,
    look: Look,
    revision: u32,
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Checkout {
    fn of(name: &str, files: usize) -> Self {
        let dir = std::env::temp_dir().join(format!("ls-follow-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut checkout = Self {
            dir,
            look: Look::default(),
            revision: 0,
        };
        checkout.write("f0.rs", SAME, false);
        for n in 1..files {
            checkout.show(&format!("f{n}.rs"), SAME, false);
        }
        checkout
    }

    fn show(&mut self, path: &str, text: &str, dirty: bool) {
        let digest = crate::ids::sha256::digest(text.as_bytes());
        let version = FileVersion {
            digest: Some(crate::ids::sha256::hex(&digest)),
            kind: FileKind::Regular,
            dirty,
            conflicted: false,
        };
        self.look.unobserved.remove(path);
        self.look.files.insert(path, version.into());
    }

    fn write(&mut self, path: &str, text: &str, dirty: bool) {
        let at = self.dir.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
        self.show(path, text, dirty);
    }

    fn hide(&mut self, folder: &str) {
        let files = self.look.files.iter();
        let below: Vec<String> = files.map(|(path, _)| path.to_owned()).collect();
        for path in below.iter().filter(|path| path.starts_with(folder)) {
            self.remove(path);
        }
        self.look.unobserved.insert(folder.to_owned());
    }

    fn remove(&mut self, path: &str) {
        let _ = fs::remove_file(self.dir.join(path));
        self.look.unobserved.remove(path);
        let left = self.look.files.iter().filter(|(at, _)| *at != path);
        let left: BTreeMap<_, _> = left.map(|(at, held)| (at.to_owned(), held)).collect();
        self.look.files = Files::from(left);
    }

    fn open(&self, name: &str) -> Index {
        Index::open(&self.dir.join(name)).unwrap()
    }

    fn try_follow(&self, index: &mut Index) -> Result<Vec<Notice>, Failure> {
        self.follow_until(index, Instant::now() + Duration::from_secs(60))
    }

    fn follow_until(&self, index: &mut Index, end: Instant) -> Result<Vec<Notice>, Failure> {
        let look = Arc::new(self.look.clone());
        index.follow("w", &self.dir, self.revision, &look, end)
    }

    fn follow(&self, index: &mut Index) -> Vec<Notice> {
        self.try_follow(index).unwrap()
    }

    fn settle(&self, index: &mut Index) {
        for _ in 0..50 {
            self.follow(index);
            if index.complete {
                return;
            }
        }
        panic!("the index does not settle");
    }

    fn settled(&mut self, name: &str) -> Index {
        let mut index = self.open(name);
        let first = BTreeMap::from([("f0.rs".to_owned(), self.look.files.get("f0.rs").unwrap())]);
        let all = std::mem::replace(&mut self.look.files, Files::from(first));
        self.follow(&mut index);
        self.look.files = all;
        self.settle(&mut index);
        index
    }
}

fn held(index: &Index) -> Vec<String> {
    let mut rows = Vec::new();
    for sql in [
        "SELECT 'file', path, scan_digest, digest, partial, dirty, oversize_digest FROM files",
        "SELECT 'symbol', path, name, signature FROM files JOIN symbols USING (content)",
        "SELECT 'inflight', path, name, signature, renamed_from, fresh FROM inflight",
        "SELECT 'compared', path, digest, head_object FROM inflight_files",
        "SELECT 'total', files, behind, partial, blind FROM totals",
        "SELECT 'summary', unread, changed FROM scan_summary",
        "SELECT 'retry', path, stage, version, failures, next_pass FROM retries",
    ] {
        let mut statement = index.connection.prepare(sql).unwrap();
        let columns = statement.column_count();
        let read = statement.query_map([], |row| {
            let of = |at| Ok(format!("{:?}", row.get_ref(at)?));
            (0..columns).map(of).collect::<Result<Vec<_>, _>>()
        });
        rows.extend(read.unwrap().map(|row| row.unwrap().join(" ")));
    }
    rows.sort();
    rows
}

#[test]
fn an_edit_reads_as_many_rows_in_a_large_checkout_as_in_a_small_one() {
    let work = [1_000, 10_000].map(|files| {
        let mut checkout = Checkout::of(&format!("edit-{files}"), files);
        let mut index = checkout.settled("graph.sqlite3");
        let path = checkout.dir.join("graph.sqlite3");
        index.connection.flush_prepared_statement_cache();
        work::count(&mut index.connection, &path);
        checkout.write("f7.rs", "pub fn other() {}\n", true);
        checkout.follow(&mut index);
        checkout.settle(&mut index);
        checkout.write("f7.rs", SAME, false);
        checkout.follow(&mut index);
        checkout.settle(&mut index);
        work::take(&path).steps
    });
    let [small, large] = work;
    assert!(!small.is_empty());
    assert_eq!(small, large);
}

#[test]
fn whatever_comes_between_two_looks_the_index_ends_as_a_fresh_one() {
    type Between = fn(&mut Checkout, &mut Index);
    let cases: [(&str, Between); 7] = [
        ("start", |checkout, index| {
            *index = checkout.open("graph.sqlite3");
        }),
        ("rest", |_, index| index.unlook("w").unwrap()),
        ("forgotten", |_, index| {
            index.forget(&["w".to_owned()]).unwrap();
        }),
        ("moved to another repository", |checkout, _| {
            checkout.look.common_dir = "/another/.git".into();
        }),
        ("registered again", |checkout, _| checkout.revision = 1),
        ("lost", |checkout, _| {
            checkout.write("f5.rs", "pub fn lost() {}\n", true);
            checkout.remove("f6.rs");
        }),
        ("failed", |checkout, index| {
            let fails = "CREATE TEMP TRIGGER fails BEFORE INSERT ON main.inflight_files
                 BEGIN SELECT RAISE(ABORT, 'on purpose'); END;";
            index.connection.execute_batch(fails).unwrap();
            checkout.write("f8.rs", "pub fn failed() {}\n", true);
            assert!(checkout.try_follow(index).is_err());
            let again = "DROP TRIGGER temp.fails";
            index.connection.execute_batch(again).unwrap();
        }),
    ];
    for (name, between) in cases {
        let mut checkout = Checkout::of(name, 1);
        for n in 1..40 {
            checkout.write(&format!("f{n}.rs"), SAME, false);
        }
        let mut index = checkout.settled("graph.sqlite3");
        checkout.write("f1.rs", "pub fn edited() {}\n", true);
        checkout.follow(&mut index);
        between(&mut checkout, &mut index);
        checkout.write("f2.rs", "pub fn later() {}\n", true);
        checkout.write("f1.rs", SAME, false);
        checkout.remove("f3.rs");
        checkout.settle(&mut index);
        let fresh = checkout.settled("fresh.sqlite3");
        assert_eq!(held(&index), held(&fresh), "{name}");
    }
}

#[test]
fn an_index_with_schema_16_is_rebuilt() {
    let mut checkout = Checkout::of("schema-16", 1);
    let index = checkout.settled("graph.sqlite3");
    index
        .connection
        .pragma_update(None, "user_version", 16)
        .unwrap();
    drop(index);
    let rebuilt = checkout.open("graph.sqlite3");
    assert!(rebuilt.symbol("w", "same", 10).unwrap().is_empty());
}

#[test]
fn a_pass_without_time_says_that_files_are_left() {
    let mut checkout = Checkout::of("no-time", 1);
    checkout.write("a.rs", SAME, false);
    let mut index = checkout.open("graph.sqlite3");
    checkout.follow_until(&mut index, Instant::now()).unwrap();
    assert_eq!(index.settled["w"].unfinished.len(), 2);
    assert!(index.unfinished());
    assert!(index.symbol("w", "same", 10).unwrap().is_empty());
    checkout.follow(&mut index);
    assert_eq!(index.settled["w"].unfinished.len(), 0);
    assert!(!index.unfinished());
    assert_eq!(index.symbol("w", "same", 10).unwrap().len(), 2);
}

#[test]
fn a_pass_without_time_to_compare_with_head_says_that_work_is_left() {
    let mut checkout = Checkout::of("no-time-to-compare", 1);
    let mut index = checkout.settled("graph.sqlite3");
    let inflight = |index: &Index| {
        let count = "SELECT count(*) FROM inflight";
        let row = |row: &rusqlite::Row<'_>| row.get::<_, i64>(0);
        index.connection.query_row(count, [], row).unwrap()
    };
    checkout.show("f0.rs", SAME, true);
    checkout.follow_until(&mut index, Instant::now()).unwrap();
    assert_eq!(index.settled["w"].unfinished.len(), 0);
    assert_eq!((inflight(&index), index.unfinished()), (0, true));
    checkout.follow(&mut index);
    assert_eq!((inflight(&index), index.unfinished()), (1, false));
}

struct Sliced {
    held: Checkout,
    root: PathBuf,
    memo: Memo,
    index: Index,
}

impl Sliced {
    fn of(name: &str, files: &[(&str, &str)]) -> Self {
        let held = Checkout::of(name, 1);
        let root = fs::canonicalize(&held.dir).unwrap().join("work");
        fs::create_dir(&root).unwrap();
        let (memo, index) = (Memo::default(), held.open("graph.sqlite3"));
        let mut sliced = Self {
            held,
            root,
            memo,
            index,
        };
        for (path, text) in files {
            sliced.write(path, text);
        }
        for arguments in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "x"]] {
            git(&sliced.root, arguments);
        }
        sliced.restart();
        sliced.read(|_, _| {});
        sliced
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn rename(&self, from: &str, to: &str) {
        fs::rename(self.root.join(from), self.root.join(to)).unwrap();
    }

    fn restart(&mut self) {
        self.memo = quick(self.root.with_extension("index"), Some(Duration::ZERO));
        self.index = self.held.open("graph.sqlite3");
    }

    fn read(&mut self, mut each: impl FnMut(&Index, &Look)) -> Vec<Notice> {
        let far = Instant::now() + Duration::from_secs(60);
        let mut told = Vec::new();
        for _ in 0..50 {
            self.memo.begin(crate::store::wall_now_ms());
            let scan = scan_with_memo(&self.root, far, &mut self.memo, true, &[]).unwrap();
            told.extend(self.index.follow("w", &self.root, 0, &scan, far).unwrap());
            each(&self.index, &scan);
            if scan.coverage.omitted == 0 {
                return told;
            }
        }
        panic!("the reading does not end");
    }

    fn aside(&self) -> i64 {
        let count = "SELECT (SELECT count(*) FROM files WHERE workspace_id = ?1)
            + (SELECT count(*) FROM inflight_files WHERE workspace_id = ?1)
            + (SELECT count(*) FROM inflight WHERE workspace_id = ?1)";
        let row = |row: &rusqlite::Row<'_>| row.get(0);
        (self.index.connection)
            .query_row(count, [write::aside("w")], row)
            .unwrap()
    }
}

fn moves(told: Vec<Notice>) -> Vec<(String, String)> {
    let moved = |notice: Notice| Some((notice.changes[0].before_path.clone()?, notice.path));
    told.into_iter().filter_map(moved).collect()
}

fn removals(told: &[Notice]) -> Vec<String> {
    let of = |notice: &Notice| {
        let removed = notice.changes.iter().filter(|it| it.change == "removed");
        let named = removed.map(|it| format!("{} {}", notice.path, it.name));
        named.collect::<Vec<_>>()
    };
    told.iter().flat_map(of).collect()
}

const FOLDER: [(&str, &str); 4] = [
    ("old/a.rs", "pub fn a() { b(); }\n"),
    ("old/b.rs", "pub fn b() { c(); }\n"),
    ("old/c.rs", "pub fn c() { a(); }\n"),
    ("user.rs", "fn user() { a(); b(); c(); }\n"),
];

fn all_moved() -> [(String, String); 3] {
    ["a", "b", "c"].map(|name| (format!("old/{name}.rs"), format!("new/{name}.rs")))
}

#[test]
fn a_folder_that_moved_unseen_and_is_read_in_several_scans_keeps_every_move() {
    for restarts in [false, true] {
        let mut sliced = Sliced::of("moved-folder", &FOLDER);
        sliced.rename("old", "new");
        sliced.write("a_new.rs", "pub fn new() {}\n");
        if restarts {
            sliced.restart();
        }
        assert_eq!(
            moves(sliced.read(|_, _| {})),
            all_moved(),
            "restarts: {restarts}"
        );
        assert_eq!(sliced.aside(), 0);
    }
}

fn one_slice_and_a_restart(sliced: &mut Sliced) {
    let far = Instant::now() + Duration::from_secs(60);
    sliced.memo.begin(crate::store::wall_now_ms());
    let scan = scan_with_memo(&sliced.root, far, &mut sliced.memo, true, &[]).unwrap();
    assert!(scan.coverage.omitted > 0, "it was read at once");
    let told = sliced.index.follow("w", &sliced.root, 0, &scan, far);
    assert!(told.unwrap().is_empty());
    sliced.index.retain(&["w".to_owned()]).unwrap();
    sliced.restart();
}

#[test]
fn a_restart_while_a_moved_folder_is_read_loses_no_move() {
    let mut sliced = Sliced::of("moved-restart", &FOLDER);
    sliced.rename("old", "new");
    one_slice_and_a_restart(&mut sliced);
    assert_eq!(sliced.aside(), 3);
    assert_eq!(moves(sliced.read(|_, _| {})), all_moved());
}

#[test]
fn a_restart_makes_no_move_of_a_deleted_file_whose_twin_was_there_before() {
    let mut sliced = Sliced::of("deleted-twin", &[("x.rs", SAME), ("y.rs", SAME)]);
    fs::remove_file(sliced.root.join("x.rs")).unwrap();
    sliced.write("a_new.rs", "pub fn new() {}\n");
    sliced.write("b_new.rs", "pub fn newer() {}\n");
    one_slice_and_a_restart(&mut sliced);
    assert_eq!(sliced.aside(), 1);
    assert_eq!(moves(sliced.read(|_, _| {})), []);
    assert_eq!(sliced.aside(), 0);
}

struct Answer {
    name: &'static str,
    defined: Vec<String>,
    used: Vec<String>,
    said_to_be_whole: bool,
}

fn while_a_moved_folder_is_read(test: &str, mut each: impl FnMut(&Path, &Look, Answer)) {
    let mut sliced = Sliced::of(test, &FOLDER);
    sliced.rename("old", "new");
    let root = sliced.root.clone();
    let of = crate::ids::registration::Registration {
        workspace_id: "w".into(),
        root: root.clone(),
        revision: 0,
    };
    let mut unfinished = 0;
    sliced.read(|index, scan| {
        unfinished += usize::from(scan.coverage.omitted > 0);
        for name in ["a", "b", "c"] {
            let ask = |index: &Index| {
                let defined = index.symbol("w", name, 10)?.into_iter().map(|at| at.path);
                let used = index.references("w", name, 10)?;
                let used = used.into_iter().map(|at| at.path);
                Ok((defined.collect(), used.collect()))
            };
            let ((defined, used), coverage) = index.with_coverage(&of, ask).unwrap();
            let answer = Answer {
                name,
                defined,
                used,
                said_to_be_whole: coverage.blind_in_scope == 0,
            };
            each(&root, scan, answer);
        }
    });
    assert!(unfinished > 1, "it was read at once");
}

#[test]
fn no_answer_names_a_file_that_is_gone_while_a_moved_folder_is_read() {
    while_a_moved_folder_is_read("moved-gone", |root, _, answer| {
        for path in answer.defined.iter().chain(&answer.used) {
            assert!(root.join(path).exists(), "{path} is gone");
        }
    });
}

#[test]
fn a_moved_file_is_found_once_it_is_read_and_until_then_the_answer_says_it_is_not_whole() {
    while_a_moved_folder_is_read("moved-found", |_, scan, answer| {
        let there = format!("new/{}.rs", answer.name);
        assert!(answer.used.contains(&"user.rs".to_owned()));
        assert_eq!(
            answer.defined.contains(&there),
            scan.files.has(&there),
            "{there}"
        );
        let whole = scan.coverage.omitted == 0;
        assert_eq!(answer.said_to_be_whole, whole, "{there}");
    });
}

fn a_rename_waits_for(sliced: &mut Sliced, path: &str) {
    let of = crate::ids::registration::Registration {
        workspace_id: "w".into(),
        root: sliced.root.clone(),
        revision: 0,
    };
    let names = ["c".to_owned()];
    let callers = |index: &Index| index.inflight_callers(&of, &names).unwrap();
    let caller = vec![("c".to_owned(), path.to_owned())];
    let mut waits = 0;
    sliced.read(|index, _| {
        let (found, all_read) = callers(index);
        assert!(!all_read || found == caller, "{found:?}");
        waits += usize::from(!all_read);
    });
    assert!(waits > 0, "it was read at once");
    assert_eq!(callers(&sliced.index), (caller, true));
}

#[test]
fn a_rename_waits_for_a_caller_with_open_edits_whose_folder_moved() {
    let mut sliced = Sliced::of("moved-caller", &FOLDER);
    sliced.write("old/b.rs", "pub fn b() { c(); c(); }\n");
    sliced.read(|_, _| {});
    sliced.rename("old", "new");
    a_rename_waits_for(&mut sliced, "new/b.rs");
}

#[test]
fn a_rename_waits_for_a_caller_in_a_changed_file_that_is_still_unread() {
    let mut sliced = Sliced::of("unread-caller", &FOLDER);
    for name in ["d", "e", "f"] {
        sliced.write(&format!("{name}.rs"), "pub fn other() {}\n");
    }
    sliced.write("z.rs", "fn z() { c(); }\n");
    a_rename_waits_for(&mut sliced, "z.rs");
}

#[test]
fn a_new_file_that_nobody_can_read_holds_back_no_move() {
    use std::os::unix::fs::PermissionsExt;
    let mut sliced = Sliced::of("moved-unread", &FOLDER);
    sliced.rename("old", "new");
    let root = sliced.root.clone();
    sliced.write("new/locked.rs", "pub fn locked() {}\n");
    fs::set_permissions(
        root.join("new/locked.rs"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    fs::write(root.join("new/no_text.rs"), [0xff, 0, 0xfe]).unwrap();
    let most = crate::git::observer::Limits::default().max_file_bytes as u64;
    let large = fs::File::create(root.join("new/large.rs")).unwrap();
    large.set_len(most + 1).unwrap();
    sliced.write("new/z_brief.rs", "pub fn brief() {}\n");
    let told = sliced.read(|_, _| {
        let _ = fs::remove_file(root.join("new/z_brief.rs"));
    });
    assert_eq!(moves(told), all_moved());
    assert_eq!(sliced.aside(), 0);
}

#[test]
fn of_two_files_alike_the_one_that_moved_keeps_its_notes_and_two_that_moved_are_not_guessed() {
    let alike = [("x.rs", SAME), ("y.rs", SAME)];
    let mut sliced = Sliced::of("moved-alike", &alike);
    sliced.rename("x.rs", "z.rs");
    sliced.write("a_new.rs", "pub fn new() {}\n");
    let moved = |from: &str, to: &str| (from.to_owned(), to.to_owned());
    assert_eq!(moves(sliced.read(|_, _| {})), [moved("x.rs", "z.rs")]);
    sliced.rename("y.rs", "v.rs");
    sliced.rename("z.rs", "w.rs");
    assert_eq!(moves(sliced.read(|_, _| {})), []);
}

fn removals_told_of_deleting(path: &str, text: &str) -> [Vec<String>; 2] {
    [false, true].map(|while_a_moved_folder_is_read| {
        let committed = [&FOLDER[..], &[("kept.rs", "pub fn kept() {}\n")]].concat();
        let mut sliced = Sliced::of(&format!("deleted-{path}"), &committed);
        sliced.write(path, text);
        sliced.read(|_, _| {});
        fs::remove_file(sliced.root.join(path)).unwrap();
        if while_a_moved_folder_is_read {
            sliced.rename("old", "new");
        }
        let mut slices = 0;
        let told = sliced.read(|_, _| slices += 1);
        assert_eq!(slices > 1, while_a_moved_folder_is_read, "{slices}");
        assert_eq!(sliced.aside(), 0);
        removals(&told)
    })
}

#[test]
fn deleting_a_file_that_was_never_committed_tells_of_no_name() {
    let told = removals_told_of_deleting("draft.rs", "pub fn draft() {}\n");
    assert_eq!(told, [[""; 0]; 2]);
}

#[test]
fn deleting_a_committed_file_tells_only_of_its_committed_names() {
    let told = removals_told_of_deleting("kept.rs", "pub fn kept() {}\npub fn draft() {}\n");
    assert_eq!(told, [["kept.rs kept"]; 2]);
}

#[test]
fn a_draft_that_is_there_again_before_its_deletion_was_told_is_still_a_draft() {
    const DRAFT: (&str, &str) = ("draft.rs", "pub fn draft() {}\n");
    let mut sliced = Sliced::of("draft-again", &FOLDER);
    sliced.write(DRAFT.0, DRAFT.1);
    sliced.read(|_, _| {});
    fs::remove_file(sliced.root.join(DRAFT.0)).unwrap();
    sliced.rename("old", "new");
    let root = sliced.root.clone();
    let mut slices = 0;
    let told = sliced.read(|_, _| {
        slices += 1;
        if slices == 1 {
            fs::write(root.join(DRAFT.0), DRAFT.1).unwrap();
        }
    });
    assert_eq!((removals(&told), sliced.aside()), (Vec::new(), 0));
    assert_eq!(moves(told), all_moved());
    fs::remove_file(root.join(DRAFT.0)).unwrap();
    assert_eq!(removals(&sliced.read(|_, _| {})), [""; 0]);
}

#[test]
fn a_look_that_reads_a_few_rows_does_what_one_that_reads_all_does() {
    let texts = [
        SAME,
        "pub fn a(n: u8) {}\n",
        "pub fn a() {}\npub fn b() {}\n",
        "fn c() {}\n",
    ];
    let mut checkout = Checkout::of("both", 1);
    let mut few = checkout.open("few.sqlite3");
    let mut all = checkout.open("all.sqlite3");
    (few.files_per_pass, all.files_per_pass) = (2, 2);
    let mut state = 7_u64;
    let (mut told, mut of_a_few) = (0, 0);
    let mut draw = |of: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        usize::try_from((state >> 33) % of).unwrap()
    };
    for step in 0..1200 {
        for _ in 0..draw(2) * draw(6) {
            let folder = ["", "d/", "d/e/"][draw(3)];
            let path = format!("{folder}f{}.rs", draw(6));
            let (text, dirty) = (*texts.get(draw(4)).unwrap(), draw(2) == 0);
            match draw(46) {
                40..43 => checkout.hide(&"d/e/"[..2 + 2 * draw(2)]),
                43..46 => {
                    checkout.look.unobserved.remove("d/");
                    checkout.look.unobserved.remove("d/e/");
                }
                0 => checkout.show(&path, text, dirty),
                1 => {
                    checkout.remove(&path);
                    checkout.look.unobserved.insert(path);
                }
                2..6 => checkout.remove(&path),
                _ => checkout.write(&path, text, dirty),
            }
        }
        checkout.look.coverage.omitted = checkout.look.unobserved.len() as u64;
        all.settled.clear();
        of_a_few += usize::from(few.settled.contains_key("w"));
        let (of_few, of_all) = (checkout.follow(&mut few), checkout.follow(&mut all));
        assert_eq!(of_few, of_all, "step {step}");
        assert_eq!(held(&few), held(&all), "step {step}");
        told += of_all.len();
    }
    assert!(told > 100 && of_a_few > 300, "{told} {of_a_few}");
}

#[test]
fn a_first_map_reads_no_more_rows_for_a_file_of_a_large_checkout_than_of_a_small_one() {
    let work = [150, 1_200].map(|files| {
        let mut checkout = Checkout::of(&format!("first-{files}"), 1);
        let names = (1..files).map(|n| format!("f{n}.rs"));
        checkout.look.unobserved.extend(names);
        let mut index = checkout.open("graph.sqlite3");
        index.connection.set_prepared_statement_cache_capacity(0);
        let path = checkout.dir.join("graph.sqlite3");
        work::count(&mut index.connection, &path);
        for n in 1..files {
            checkout.write(&format!("f{n}.rs"), &format!("fn f{n}() {{}}\n"), false);
            if n % 30 == 0 {
                checkout.look.coverage.omitted = checkout.look.unobserved.len() as u64;
                checkout.follow(&mut index);
            }
        }
        checkout.look.coverage.omitted = 0;
        checkout.settle(&mut index);
        let steps: u64 = work::take(&path).steps.values().sum();
        steps / files as u64
    });
    let [small, large] = work;
    assert!(small > 0 && large < small * 5 / 4, "{small} {large}");
}

#[test]
fn a_pass_with_time_enough_parses_every_file() {
    let mut checkout = Checkout::of("whole", 1);
    for n in 1..1_200 {
        checkout.write(&format!("f{n}.rs"), &format!("fn f{n}() {{}}\n"), false);
    }
    let mut index = checkout.open("graph.sqlite3");
    checkout.follow(&mut index);
    assert!(!index.unfinished() && index.left.is_empty());
}
