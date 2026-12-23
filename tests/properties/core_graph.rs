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
            1,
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
        prop_assert!(before.keys().any(|(table, _)| table == "symbols"));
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
