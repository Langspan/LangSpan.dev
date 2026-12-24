//! Properties of same-named exported methods (issue #118).

use langspan::graph::{Index, ScanView};
use langspan_graph::{Change, FileGraph, Language, diff, extract};
use proptest::prelude::*;
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const TYPES: [&str; 3] = ["i16", "i32", "i64"];
static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

fn config() -> ProptestConfig {
    crate::generators::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/interfaces.txt"
        ),
        64,
    )
}

fn methods() -> impl Strategy<Value = Vec<usize>> {
    prop::collection::vec(0..TYPES.len(), 1..7)
}

fn source(methods: &[usize]) -> FileGraph {
    let mut rust = String::new();
    for (owner, &kind) in methods.iter().enumerate() {
        let ty = TYPES[kind];
        writeln!(
            rust,
            "pub struct T{owner}; impl T{owner} {{ pub fn text(&self) -> {ty} {{ 0 }} }}"
        )
        .unwrap();
    }
    let graph = extract(Language::Rust, rust.as_bytes()).unwrap();
    assert!(!graph.partial);
    graph
}

fn changes(old: &FileGraph, new: &FileGraph) -> Vec<Change> {
    diff(old, new)
        .into_iter()
        .filter(|item| item.name == "text")
        .map(|item| item.change)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Edit {
    Keep,
    Body,
    Parameter,
    Return,
    Private,
    Remove,
}

fn edits() -> impl Strategy<Value = Vec<(usize, Edit)>> {
    let edit = prop::sample::select(vec![
        Edit::Keep,
        Edit::Body,
        Edit::Parameter,
        Edit::Return,
        Edit::Private,
        Edit::Remove,
    ]);
    prop::collection::vec((0..TYPES.len(), edit), 1..8)
}

fn api(functions: &[(usize, Edit)], edited: bool) -> String {
    let mut rust = String::new();
    for (index, &(kind, edit)) in functions.iter().enumerate() {
        let edit = if edited { edit } else { Edit::Keep };
        let other = TYPES[(kind + 1) % TYPES.len()];
        let (visibility, parameter, output, body) = match edit {
            Edit::Remove => continue,
            Edit::Keep => ("pub ", TYPES[kind], TYPES[kind], "0"),
            Edit::Body => ("pub ", TYPES[kind], TYPES[kind], "1"),
            Edit::Parameter => ("pub ", other, TYPES[kind], "0"),
            Edit::Return => ("pub ", TYPES[kind], other, "0"),
            Edit::Private => ("", TYPES[kind], TYPES[kind], "0"),
        };
        writeln!(
            rust,
            "{visibility}fn api{index}(x: {parameter}) -> {output} {{ {body} }}"
        )
        .unwrap();
    }
    rust
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn every_edit_to_a_used_signature_is_reported_and_no_other(functions in edits()) {
        let graph = |text: String| extract(Language::Rust, text.as_bytes()).unwrap();
        let reported: Vec<String> = diff(&graph(api(&functions, false)), &graph(api(&functions, true)))
            .into_iter()
            .map(|item| item.name)
            .collect();
        for (index, &(_, edit)) in functions.iter().enumerate() {
            let name = format!("api{index}");
            let breaks = !matches!(edit, Edit::Keep | Edit::Body);
            prop_assert_eq!(
                reported.contains(&name),
                breaks,
                "{} after {:?}: reported {:?}",
                name,
                edit,
                reported
            );
        }
    }

    #[test]
    fn a_breaking_edit_to_a_called_function_names_its_caller(
        functions in edits(),
        used in any::<prop::sample::Index>(),
    ) {
        let used = used.index(functions.len());
        let caller = format!("mod api;\nfn main() {{ api::api{used}(0); }}\n");
        let dir = std::env::temp_dir().join(format!(
            "ls-prop-interfaces-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let mut index = Index::open(&dir.join("graph.sqlite3")).unwrap();
        let mut pass = |api: String| {
            let files = [("src/api.rs", api), ("src/main.rs", caller.clone())];
            for (path, text) in &files {
                std::fs::write(dir.join(path), text).unwrap();
            }
            let scan = ScanView {
                dirty: files.iter().map(|(path, _)| ((*path).into(), Some("1".repeat(40)))).collect(),
                files: files
                    .iter()
                    .map(|(path, text)| {
                        let hex = Sha256::digest(text.as_bytes())
                            .iter()
                            .fold(String::new(), |mut hex, byte| {
                                write!(hex, "{byte:02x}").unwrap();
                                hex
                            });
                        ((*path).to_owned(), hex)
                    })
                    .collect(),
                ..ScanView::default()
            };
            index
                .update("w", &dir, 0, &scan, Instant::now() + Duration::from_secs(10))
                .unwrap()
        };
        pass(api(&functions, false));
        let notices = pass(api(&functions, true));
        let _ = std::fs::remove_dir_all(&dir);
        let name = format!("api{used}");
        let edit = functions[used].1;
        let named = notices.iter().any(|notice| {
            notice.changes.iter().any(|change| change.name == name)
                && notice.dependents.iter().any(|path| path == "src/main.rs")
        });
        prop_assert!(
            named || matches!(edit, Edit::Keep | Edit::Body),
            "{} after {:?} does not name src/main.rs: {:?}",
            name,
            edit,
            notices
        );
    }

    #[test]
    fn interface_diff_never_panics_on_damaged_source(
        functions in edits(),
        at in any::<prop::sample::Index>(),
        noise in "\\PC{0,16}",
    ) {
        let before = api(&functions, false);
        let mut after = api(&functions, true);
        let mut cut = at.index(after.len() + 1);
        while !after.is_char_boundary(cut) {
            cut -= 1;
        }
        after.insert_str(cut, &noise);
        if let (Ok(old), Ok(new)) = (
            extract(Language::Rust, before.as_bytes()),
            extract(Language::Rust, after.as_bytes()),
        ) {
            let _ = diff(&old, &new);
            let _ = diff(&new, &old);
        }
    }
}

fn counts(methods: &[usize]) -> [usize; TYPES.len()] {
    std::array::from_fn(|kind| methods.iter().filter(|&&item| item == kind).count())
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_signature_change_requires_both_a_loss_and_a_gain(old in methods(), new in methods()) {
        let result = changes(&source(&old), &source(&new));
        let pairs = counts(&old).into_iter().zip(counts(&new));
        let lost = pairs.clone().any(|(a, b)| a > b);
        let gained = pairs.clone().any(|(a, b)| a < b);
        prop_assert_eq!(result.len(), usize::from(lost || gained));
        let replaced = matches!(result.as_slice(), [Change::SignatureChanged { .. }]);
        prop_assert_eq!(replaced, lost && gained);
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn adding_or_removing_methods_reports_each_affected_signature_once(old in methods(), extra in methods()) {
        let larger: Vec<_> = extra.iter().chain(&old).rev().copied().collect();
        let small = source(&old);
        let large = source(&larger);
        let signatures = TYPES.iter().enumerate()
            .filter(|(i, _)| extra.contains(i))
            .map(|(_, ty)| format!("pub fn text(&self) -> {ty}"))
            .collect::<Vec<_>>().join(" | ");
        let before = old.len() as u32;
        let after = larger.len() as u32;
        let added = Change::DefinitionsAdded { signatures: signatures.clone(), before, after };
        let removed = Change::DefinitionsRemoved { signatures, before: after, after: before };
        prop_assert_eq!(changes(&small, &large), [added]);
        prop_assert_eq!(changes(&large, &small), [removed]);
        let reordered = source(&larger.into_iter().rev().collect::<Vec<_>>());
        prop_assert!(changes(&large, &reordered).is_empty());
    }
}
