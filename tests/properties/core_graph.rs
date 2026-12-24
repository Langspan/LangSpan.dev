//! What the source index claims after a restart (issue #829) and what it
//! keeps of removed workspaces (issue #706). Compiled into the library's
//! tests from `src/graph.rs`, as the index is private to the crate.

use super::*;
use crate::fs::core_scratch;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

fn config(cases: u32) -> ProptestConfig {
    core_scratch::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/core_graph.txt"
        ),
        cases,
    )
}

/// Write `files` under `root` and hand their scan to the index, which parses
/// them only when `parse`.
fn scan(
    index: &mut Index,
    root: &std::path::Path,
    workspace: &str,
    files: &BTreeMap<String, String>,
    parse: bool,
) {
    let mut digests = BTreeMap::new();
    for (path, text) in files {
        std::fs::write(root.join(path), text).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
        digests.insert(path.clone(), digest);
    }
    let view = ScanView {
        files: digests,
        ..ScanView::default()
    };
    let budget = Duration::from_secs(if parse { 20 } else { 0 });
    index
        .update(
            workspace,
            root,
            0,
            &view,
            std::time::Instant::now() + budget,
        )
        .unwrap();
}

#[derive(Debug, Clone)]
enum Step {
    Restart,
    /// Each file's version, if it exists, and whether the pass has time to
    /// parse.
    Scan([Option<u8>; 3], bool),
}

fn step() -> impl Strategy<Value = Step> {
    let version = || prop::option::weighted(0.8, 0..3_u8);
    prop_oneof![
        1 => Just(Step::Restart),
        2 => ([version(), version(), version()], any::<bool>())
            .prop_map(|(versions, parse)| Step::Scan(versions, parse)),
    ]
}

const PATHS: [&str; 4] = ["a.rs", "b.rs", "c.ts", "c.tsx"];

/// The files of a checkout that has these versions of `PATHS`. Equal
/// versions are equal bytes, except that Rust and TypeScript differ.
fn checkout(versions: &[Option<u8>; 4]) -> BTreeMap<String, String> {
    let text = |path: &str, v: u8| {
        let (next, export) = (
            (v + 1) % 3,
            if path.ends_with(".rs") {
                "pub fn"
            } else {
                "export function"
            },
        );
        let body = format!("  f{next}();\n  shared(f{next}(), f{next}());\n");
        format!("{export} f{v}() {{\n{body}}}\n{export} shared() {{}}\n")
    };
    PATHS
        .iter()
        .zip(versions)
        .filter_map(|(path, v)| Some(((*path).to_owned(), text(path, (*v)?))))
        .collect()
}

/// Bring `workspace`, a folder of its own under `root`, to `versions`.
fn index_checkout(
    index: &mut Index,
    root: &std::path::Path,
    workspace: &str,
    versions: &[Option<u8>; 4],
) {
    let folder = root.join(workspace);
    std::fs::create_dir_all(&folder).unwrap();
    scan(index, &folder, workspace, &checkout(versions), true);
}

/// Every answer that reads mentions, for every name and path.
fn answers(index: &Index, workspace: &str) -> Vec<String> {
    let mut all = Vec::new();
    let sql = "SELECT root FROM roots WHERE workspace_id = ?1";
    let root: String = index
        .connection
        .query_row(sql, [workspace], |row| row.get(0))
        .unwrap_or_default();
    let of = crate::ids::registration::Registration {
        workspace_id: workspace.into(),
        root: root.into(),
        revision: 0,
    };
    for name in ["f0", "f1", "f2", "shared"] {
        all.push(format!(
            "{:?}",
            index.references(workspace, name, 50).unwrap()
        ));
        all.push(format!(
            "{:?}",
            index.references(workspace, name, 1).unwrap()
        ));
        all.push(format!(
            "{:?}",
            index.mentioned_in(workspace, name, 50).unwrap()
        ));
        all.push(format!(
            "{:?}",
            index
                .mention_counts(workspace, name, &["b.rs".into()])
                .unwrap()
        ));
        all.push(format!(
            "{:?}",
            index
                .mentioned_among(
                    &of,
                    &[name.to_owned(), "f0".to_owned()].into(),
                    &PATHS.map(str::to_owned),
                )
                .unwrap()
        ));
        all.push(format!(
            "{:?}",
            index.name_in_more_than(workspace, name, 1).unwrap()
        ));
        all.push(format!("{:?}", index.symbol(workspace, name, 50).unwrap()));
    }
    all
}

fn number(index: &Index, sql: &str) -> i64 {
    index
        .connection
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

/// Contents no file has, files whose content is missing, mentions of a
/// missing content and totals that a recount does not give.
fn astray(index: &Index) -> i64 {
    number(
        index,
        "SELECT (SELECT count(*) FROM contents WHERE id NOT IN
                (SELECT content FROM files WHERE content NOTNULL UNION SELECT baseline FROM files WHERE baseline NOTNULL))
              + (SELECT count(*) FROM files WHERE content NOT IN (SELECT id FROM contents))
              + (SELECT count(*) FROM files WHERE baseline NOT IN (SELECT id FROM contents))
              + (SELECT count(*) FROM symbols WHERE content NOT IN (SELECT id FROM contents))
              + (SELECT count(*) FROM mentions WHERE content NOT IN (SELECT id FROM contents))
              + (SELECT count(*) FROM totals t WHERE (files, behind, partial, blind) IS NOT (
                    SELECT count(*), total(f.digest IS NOT f.scan_digest), total(f.partial),
                        total(f.partial OR f.digest IS NOT f.scan_digest)
                    FROM files f WHERE f.workspace_id = t.workspace_id))",
    )
}

fn sizes(index: &Index) -> (i64, i64, i64) {
    (
        number(index, "SELECT count(*) FROM contents"),
        number(index, "SELECT count(*) FROM mentions"),
        number(index, "SELECT count(*) FROM symbols"),
    )
}

fn opened() -> (core_scratch::Scratch, Index) {
    let scratch = core_scratch::Scratch::new();
    let index = Index::open(&scratch.path().join("graph.sqlite3")).unwrap();
    (scratch, index)
}

#[test]
fn ten_checkouts_of_the_same_files_keep_their_definitions_and_mentions_once() {
    let (scratch, mut index) = opened();
    let files = [Some(0), Some(1), Some(2), None];
    index_checkout(&mut index, scratch.path(), "one", &files);
    let alone = sizes(&index);
    assert!(alone.0 == 3 && alone.1 > 0, "{alone:?}");
    for n in 2..=10 {
        let id = format!("w{n}");
        index_checkout(&mut index, scratch.path(), &id, &files);
        assert_eq!(answers(&index, "one"), answers(&index, &id));
    }
    assert_eq!(sizes(&index), alone);
}

#[test]
fn an_edit_in_one_checkout_leaves_the_answers_of_the_other() {
    let (scratch, mut index) = opened();
    let files = [Some(0), Some(1), None, None];
    index_checkout(&mut index, scratch.path(), "one", &files);
    index_checkout(&mut index, scratch.path(), "two", &files);
    let before = answers(&index, "two");
    let edited = [Some(2), Some(1), None, None];
    index_checkout(&mut index, scratch.path(), "one", &edited);
    assert_eq!(answers(&index, "two"), before);
    assert_eq!(sizes(&index).0, 3, "both versions of the edited file");
    index_checkout(&mut index, scratch.path(), "two", &edited);
    assert_eq!(
        (sizes(&index).0, astray(&index)),
        (2, 0),
        "nobody has the old one"
    );
}

#[test]
fn a_removed_checkout_takes_the_contents_that_only_it_had() {
    let (scratch, mut index) = opened();
    index_checkout(
        &mut index,
        scratch.path(),
        "one",
        &[Some(0), Some(1), None, None],
    );
    index_checkout(
        &mut index,
        scratch.path(),
        "two",
        &[Some(0), Some(2), None, None],
    );
    let before = answers(&index, "two");
    index.forget(&["one".to_owned()]).unwrap();
    assert_eq!(answers(&index, "two"), before);
    assert_eq!((sizes(&index).0, astray(&index)), (2, 0));
    index.forget(&["two".to_owned()]).unwrap();
    assert_eq!(sizes(&index), (0, 0, 0));
}

#[test]
fn the_same_bytes_in_two_languages_are_two_contents() {
    let (scratch, mut index) = opened();
    index_checkout(
        &mut index,
        scratch.path(),
        "one",
        &[None, None, Some(1), Some(1)],
    );
    assert_eq!(sizes(&index).0, 2);
}

/// A briefing asks this for each changed name. The work, counted in SQLite's
/// own steps, does not grow with the other projects that mention a common
/// name, nor with this project's files for a name nobody mentions.
#[test]
fn finding_a_names_files_costs_the_same_in_a_larger_index() {
    let (scratch, mut index) = opened();
    let work = |index: &Index, name: &str, found: usize| {
        let sql = index.mentioning_query(name).unwrap();
        let mut plan = index
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let steps: Vec<String> = plan
            .query_map(rusqlite::params!["last", name, 4], |row| row.get(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(!steps.iter().any(|step| step.contains("TEMP")), "{steps:?}");
        let mut count = index
            .connection
            .prepare(super::query::CONTENTS_WITH_NAME)
            .unwrap();
        count.query_row([name], |_| Ok(())).unwrap();
        let mut asked = index.connection.prepare(sql).unwrap();
        let files = asked
            .query_map(rusqlite::params!["last", name, 4], |_| Ok(()))
            .unwrap()
            .count();
        assert_eq!(files, found);
        let steps = rusqlite::StatementStatus::VmStep;
        count.get_status(steps) + asked.get_status(steps)
    };
    let project = |index: &mut Index, name: &str, files: usize| {
        let folder = scratch.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let text = |n| format!("pub fn {name}{n}() {{ shared(); }}\n");
        let files = (0..files).map(|n| (format!("{n}.rs"), text(n))).collect();
        scan(index, &folder, name, &files, true);
    };
    project(&mut index, "other", 300);
    project(&mut index, "last", 2);
    let small = [work(&index, "shared", 2), work(&index, "nowhere", 0)];
    index.forget(&["last".to_owned()]).unwrap();
    project(&mut index, "another", 900);
    project(&mut index, "last", 2);
    assert_eq!(
        work(&index, "shared", 2),
        small[0],
        "900 more files elsewhere"
    );
    project(&mut index, "last", 40);
    assert_eq!(work(&index, "nowhere", 0), small[1], "38 more files here");
}

/// The new content is written and the old one dropped in one transaction:
/// a stop between the two leaves the index as it was.
#[test]
fn an_edit_cut_short_changes_nothing() {
    let (scratch, mut index) = opened();
    index_checkout(
        &mut index,
        scratch.path(),
        "one",
        &[Some(0), Some(1), None, None],
    );
    let (before, held) = (answers(&index, "one"), sizes(&index));
    index
        .connection
        .execute_batch(
            "CREATE TEMP TRIGGER cut BEFORE DELETE ON main.contents
             BEGIN SELECT RAISE(ABORT, 'cut short'); END;",
        )
        .unwrap();
    let folder = scratch.path().join("one");
    let text = "pub fn f2() { shared(); }\n";
    std::fs::write(folder.join("a.rs"), text).unwrap();
    let digest = |text: &str| crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
    let mut files: BTreeMap<_, _> = checkout(&[Some(0), Some(1), None, None])
        .iter()
        .map(|(path, text)| (path.clone(), digest(text)))
        .collect();
    files.insert("a.rs".into(), digest(text));
    let view = ScanView {
        files,
        ..ScanView::default()
    };
    let far = std::time::Instant::now() + Duration::from_secs(20);
    let cut = index.update("one", &folder, 0, &view, far).unwrap_err();
    assert!(cut.to_string().contains("cut short"), "{cut}");
    drop(index);
    let mut index = Index::open(&scratch.path().join("graph.sqlite3")).unwrap();
    assert_eq!(
        (answers(&index, "one"), sizes(&index), astray(&index)),
        (before, held, 0)
    );
    let far = std::time::Instant::now() + Duration::from_secs(20);
    index.update("one", &folder, 0, &view, far).unwrap();
    assert_eq!((sizes(&index).0, astray(&index)), (2, 0));
}

/// An index of 0.70.0 and of any build since: other tables, other version.
#[test]
fn an_index_of_another_version_is_replaced_and_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = core_scratch::Scratch::new();
    let path = scratch.path().join("graph.sqlite3");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE files(workspace_id TEXT, path TEXT, scan_digest TEXT, digest TEXT);
         CREATE TABLE roots(workspace_id TEXT PRIMARY KEY, root TEXT, revision INTEGER);
         CREATE TABLE refs(workspace_id TEXT, path TEXT, name TEXT, line INTEGER);
         INSERT INTO files VALUES ('one', 'a.rs', 'd', 'd');
         INSERT INTO refs WITH RECURSIVE n(v) AS (SELECT 1 UNION ALL SELECT v + 1 FROM n WHERE v < 60000)
            SELECT 'one', 'a.rs', 'f0', v FROM n;
         PRAGMA user_version = 5;",
    )
    .unwrap();
    let mut files = vec![path.clone()];
    for end in ["-wal", "-shm"] {
        let mut name = path.clone().into_os_string();
        name.push(end);
        files.push(name.into());
    }
    let kept: Vec<_> = files
        .iter()
        .map(|file| std::fs::read(file).unwrap())
        .collect();
    drop(old);
    for (file, bytes) in files.iter().zip(kept) {
        std::fs::write(file, bytes).unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut index = Index::open(&path).unwrap();
    assert_eq!(
        number(
            &index,
            "SELECT count(*) FROM sqlite_schema WHERE name = 'refs'"
        ),
        0
    );
    assert_eq!(number(&index, "SELECT count(*) FROM files"), 0);
    let on_disk: u64 = files
        .iter()
        .filter_map(|file| std::fs::metadata(file).ok())
        .map(|meta| meta.len())
        .sum();
    assert!(on_disk < 1_000_000, "{on_disk} bytes");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    index_checkout(
        &mut index,
        scratch.path(),
        "one",
        &[Some(0), None, None, None],
    );
    let read = sizes(&index);
    drop(index);
    let index = Index::open(&path).unwrap();
    assert_eq!(sizes(&index), read, "its own file is kept");
}

#[derive(Debug, Clone)]
enum Change {
    File(usize, usize, Option<u8>),
    Switch(usize, [Option<u8>; 4]),
    Remove(usize),
    Restart,
}

fn change() -> impl Strategy<Value = Change> {
    let version = || prop::option::weighted(0.8, 0..3_u8);
    prop_oneof![
        4 => (0..3_usize, 0..4_usize, version()).prop_map(|(w, file, v)| Change::File(w, file, v)),
        2 => (0..3_usize, [version(), version(), version(), version()])
            .prop_map(|(w, versions)| Change::Switch(w, versions)),
        1 => (0..3_usize).prop_map(Change::Remove),
        1 => Just(Change::Restart),
    ]
}

proptest! {
    #![proptest_config(config(24))]

    /// Files edited, copied and deleted, branches switched, checkouts added
    /// and removed: each checkout is answered as by an index that never held
    /// another one, and no row is left of a content nobody has.
    #[test]
    fn any_history_answers_as_an_index_of_that_checkout_alone(
        changes in prop::collection::vec(change(), 1..14),
    ) {
        let (scratch, mut index) = opened();
        let mut checkouts: BTreeMap<usize, [Option<u8>; 4]> = BTreeMap::new();
        for change in &changes {
            let changed = match change {
                Change::File(w, file, version) => {
                    checkouts.entry(*w).or_default()[*file] = *version;
                    *w
                }
                Change::Switch(w, versions) => {
                    checkouts.insert(*w, *versions);
                    *w
                }
                Change::Remove(w) => {
                    checkouts.remove(w);
                    index.forget(&[format!("w{w}")]).unwrap();
                    *w
                }
                Change::Restart => {
                    drop(index);
                    index = Index::open(&scratch.path().join("graph.sqlite3")).unwrap();
                    continue;
                }
            };
            if let Some(versions) = checkouts.get(&changed) {
                index_checkout(&mut index, scratch.path(), &format!("w{changed}"), versions);
            }
            prop_assert_eq!(astray(&index), 0, "{:?}", change);
        }
        for w in 0..3 {
            let name = format!("w{w}");
            let (alone_in, mut alone) = opened();
            if let Some(versions) = checkouts.get(&w) {
                index_checkout(&mut alone, alone_in.path(), &name, versions);
            }
            prop_assert_eq!(answers(&index, &name), answers(&alone, &name), "{}", name);
        }
    }
}

proptest! {
    #![proptest_config(config(24))]

    /// A file counts as current only after a scan of this run read it at the
    /// version the index holds; before that the scan is named as running.
    #[test]
    fn coverage_counts_only_files_a_scan_of_this_run_found_indexed(
        steps in prop::collection::vec(step(), 1..8),
    ) {
        let scratch = core_scratch::Scratch::new();
        let root = scratch.path();
        let file = root.join("graph.sqlite3");
        let of = crate::ids::registration::Registration {
            workspace_id: "w".into(),
            root: root.to_path_buf(),
            revision: 0,
        };
        let mut index = Index::open(&file).unwrap();
        let texts = |versions: &[Option<u8>; 3]| -> BTreeMap<String, String> {
            (0..3)
                .zip(versions)
                .filter_map(|(n, version)| {
                    let version = (*version)?;
                    Some((format!("f{n}.rs"), format!("pub fn f{n}_v{version}() {{}}\n")))
                })
                .collect()
        };
        let mut scanned = texts(&[Some(0), Some(0), Some(0)]);
        scan(&mut index, root, "w", &scanned, true);
        let mut indexed = scanned.clone();
        let mut scanned_in_run;
        for step in steps {
            match &step {
                Step::Restart => {
                    drop(index);
                    index = Index::open(&file).unwrap();
                    scanned_in_run = false;
                }
                Step::Scan(versions, parse) => {
                    scanned = texts(versions);
                    scan(&mut index, root, "w", &scanned, *parse);
                    if *parse {
                        indexed = scanned.clone();
                    } else {
                        indexed.retain(|path, _| scanned.contains_key(path));
                    }
                    scanned_in_run = true;
                }
            }
            let (_, coverage) = index.with_coverage(&of, |_| Ok(())).unwrap();
            let current = scanned
                .iter()
                .filter(|(path, text)| indexed.get(*path) == Some(*text))
                .count();
            prop_assert_eq!(coverage.scan_running, !scanned_in_run, "{:?}", step);
            prop_assert_eq!(coverage.indexable_files as usize, scanned.len(), "{:?}", step);
            prop_assert_eq!(
                coverage.current_files as usize,
                if scanned_in_run { current } else { 0 },
                "{:?}", step
            );
        }
    }

    /// Whichever workspaces are removed, no table keeps a row of them, the
    /// live ones' rows are untouched and the file gives back its free pages.
    #[test]
    fn removed_workspaces_leave_no_row_and_no_free_space(
        kept in prop::collection::vec(any::<bool>(), 1..6),
        functions in 1..200_usize,
    ) {
        let scratch = core_scratch::Scratch::new();
        let root = scratch.path();
        let mut index = Index::open(&root.join("graph.sqlite3")).unwrap();
        let text: String = (0..functions)
            .map(|n| format!("pub fn function_{n}(value: u32) -> u32 {{ function_0(value) + {n} }}\n"))
            .collect();
        let files = BTreeMap::from([("lib.rs".to_owned(), text)]);
        for n in 0..kept.len() {
            scan(&mut index, root, &format!("w{n}"), &files, true);
        }
        let rows = |index: &Index| -> BTreeMap<(String, String), i64> {
            let connection = &index.connection;
            let tables: Vec<String> = connection
                .prepare(
                    "SELECT m.name FROM sqlite_schema m JOIN pragma_table_info(m.name) c
                     WHERE m.type = 'table' AND c.name = 'workspace_id'",
                )
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            tables
                .iter()
                .flat_map(|table| {
                    connection
                        .prepare(&format!(
                            "SELECT workspace_id, count(*) FROM {table} GROUP BY workspace_id"
                        ))
                        .unwrap()
                        .query_map([], |row| Ok(((table.clone(), row.get(0)?), row.get(1)?)))
                        .unwrap()
                        .map(Result::unwrap)
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let before = rows(&index);
        prop_assert!(before.keys().any(|(table, _)| table == "files"));
        let live: BTreeSet<String> = (0..kept.len())
            .filter(|n| kept[*n])
            .map(|n| format!("w{n}"))
            .collect();
        index.retain(&live.iter().cloned().collect::<Vec<_>>()).unwrap();
        let could_not_list = live.is_empty();
        let expected: BTreeMap<_, _> = before
            .into_iter()
            .filter(|((_, id), _)| could_not_list || live.contains(id))
            .collect();
        prop_assert_eq!(rows(&index), expected);
        let pragma = |name: &str| -> i64 {
            index.connection.pragma_query_value(None, name, |row| row.get(0)).unwrap()
        };
        prop_assert!(pragma("freelist_count") * 5 <= pragma("page_count"));
    }
}
