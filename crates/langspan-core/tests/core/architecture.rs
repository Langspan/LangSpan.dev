use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[test]
fn pure_core_dependencies_point_inward_and_import_no_effect_adapters() {
    // Cargo includes optional, renamed, build and target-specific declarations even
    // on hosts where those dependencies are inactive. Read their package names.
    let cargo = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--no-deps", "--frozen"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("read Cargo metadata for the core boundary");
    assert!(
        cargo.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&cargo.stdout).unwrap();
    let core = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "langspan-core")
        .unwrap();
    let dependencies: BTreeSet<_> = core["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dep| {
            assert!(
                dep["rename"].is_null(),
                "unreviewed core dependency alias: {dep}"
            );
            assert!(
                dep["target"].is_null(),
                "target-specific core dependency: {dep}"
            );
            (
                dep["kind"].as_str().unwrap_or("normal"),
                dep["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        dependencies,
        BTreeSet::from([
            ("normal", "serde"),
            ("dev", "proptest"),
            ("dev", "serde_json"),
        ]),
        "unreviewed dependency in the pure core"
    );

    let source = include_str!("../../src/lib.rs");
    let allowed_imports = [
        "use std::collections::{BTreeMap, BTreeSet};",
        "use std::fmt;",
        "use serde::{Deserialize, Serialize};",
    ];
    for line in source.lines().map(str::trim) {
        if line.starts_with("use ") {
            assert!(
                allowed_imports.contains(&line),
                "unreviewed core import: {line}"
            );
        }
        if line.contains("std::") && !line.starts_with("use ") {
            assert_eq!(
                line, "impl std::error::Error for CoreError {}",
                "unreviewed fully qualified standard-library access"
            );
        }
        assert!(
            !line.contains("extern crate"),
            "an extern alias bypasses the explicit import boundary"
        );
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = rust_files(&src);
    let submodules: Vec<String> = files
        .iter()
        .filter(|path| **path != src.join("lib.rs"))
        .map(|path| fs::read_to_string(path).expect("read a core source file"))
        .collect();
    let allowed_imports = [
        &allowed_imports[..],
        &[
            "use serde::Serialize;",
            "use std::borrow::Borrow;",
            "use std::cell::Cell;",
            "use std::collections::BTreeMap;",
            "use std::collections::BTreeSet;",
            "use std::collections::VecDeque;",
            "use std::mem;",
            "use std::ops::Bound;",
            "use std::ops::Deref;",
            "use std::ops::{Deref, DerefMut};",
            "use std::sync::Arc;",
            "use std::{iter, mem};",
        ],
    ]
    .concat();
    for line in submodules
        .iter()
        .flat_map(|module| module.lines())
        .map(str::trim)
    {
        if line.starts_with("use ") {
            assert!(
                allowed_imports.contains(&line) || line.starts_with("use crate::"),
                "unreviewed core import: {line}"
            );
        }
        assert!(
            !line.contains("std::") || allowed_imports.contains(&line),
            "unreviewed standard-library access in a core submodule: {line}"
        );
        assert!(!line.contains("extern crate"));
    }
    assert!(
        !source.contains("#[path"),
        "a core module must live under src/"
    );
    for line in source.lines().map(str::trim) {
        let Some(name) = line
            .strip_prefix("pub ")
            .unwrap_or(line)
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        else {
            continue;
        };
        assert!(
            files.contains(&src.join(format!("{name}.rs")))
                || files.contains(&src.join(name).join("mod.rs")),
            "core module {name} is not a file under src/"
        );
    }
}

/// The names at the crate root are its public interface: `pub` items of lib.rs
/// and what its `pub use` lines re-export, through `*` from a module's own
/// top-level `pub` items. A change shows as a diff of the golden list, which
/// `LANGSPAN_UPDATE_GOLDEN=1` rewrites.
#[test]
fn the_root_names_of_the_core_match_their_golden_list() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden = crate_dir.join("../../scripts/ratchets/baseline/crates/langspan-core/api.txt");
    let lib = fs::read_to_string(crate_dir.join("src/lib.rs")).expect("read the core lib.rs");
    let mut names = BTreeSet::new();
    for item in root_items(&lib) {
        let Some(used) = item.strip_prefix("pub use ") else {
            names.insert(item_name(&item).expect("a named pub item").to_owned());
            continue;
        };
        if let Some(module) = used.strip_suffix("::*;") {
            let path = module_file(&crate_dir.join("src"), module);
            let text = fs::read_to_string(&path).expect("read a re-exported core module");
            names.extend(
                root_items(&text)
                    .iter()
                    .filter_map(|item| item_name(item))
                    .map(str::to_owned),
            );
            continue;
        }
        let list = used.split_once('{').map_or(used, |(_, list)| list);
        for part in list.trim_end_matches([';', '}']).split(',') {
            let part = part.trim();
            let name = part.rsplit(" as ").next().expect("a re-export");
            let name = name.rsplit("::").next().expect("a re-export");
            if !name.is_empty() {
                names.insert(name.to_owned());
            }
        }
    }
    let actual: String = names.iter().map(|name| format!("{name}\n")).collect();
    if std::env::var_os("LANGSPAN_UPDATE_GOLDEN").is_some() {
        fs::write(&golden, &actual).expect("write the core API golden");
    }
    let expected = fs::read_to_string(&golden).unwrap_or_default();
    assert!(
        expected == actual,
        "the core's root names changed; review the change to its public interface, then \
         rerun with LANGSPAN_UPDATE_GOLDEN=1 to rewrite {}.\nadded: {:?}\nremoved: {:?}",
        golden.display(),
        names
            .iter()
            .filter(|name| !expected.lines().any(|line| line == name.as_str()))
            .collect::<Vec<_>>(),
        expected
            .lines()
            .filter(|line| !names.contains(*line))
            .collect::<Vec<_>>(),
    );
}

/// The file of the root module `module` under `src`: `module.rs`, or
/// `module/mod.rs` for a directory module.
fn module_file(src: &Path, module: &str) -> PathBuf {
    let file = src.join(format!("{module}.rs"));
    if file.is_file() {
        file
    } else {
        src.join(module).join("mod.rs")
    }
}

/// Touches the file system because a directory module is a layout on disk;
/// the directory is this test's own and is removed after.
#[test]
fn a_glob_re_export_resolves_a_directory_module_too() {
    let src = std::env::temp_dir().join(format!("langspan-core-arch-{}", std::process::id()));
    fs::create_dir_all(src.join("nested")).expect("make a scratch source tree");
    fs::write(src.join("flat.rs"), "pub struct Flat;\n").expect("write flat.rs");
    fs::write(src.join("nested/mod.rs"), "pub struct Nested;\n").expect("write nested/mod.rs");
    let names: Vec<_> = ["flat", "nested"]
        .iter()
        .map(|module| fs::read_to_string(module_file(&src, module)).expect("read the module"))
        .collect();
    fs::remove_dir_all(&src).expect("remove the scratch source tree");
    assert_eq!(names, ["pub struct Flat;\n", "pub struct Nested;\n"]);
}

/// The top-level `pub` items of a rustfmt-formatted file, each joined onto one
/// line: they start in the first column, and a `pub use` ends at its `;`.
fn root_items(text: &str) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if open {
            let last = items.last_mut().expect("an open pub use");
            last.push_str(line.trim());
            open = !line.ends_with(';');
        } else if line.starts_with("pub ") {
            items.push(line.to_owned());
            open = line.starts_with("pub use ") && !line.ends_with(';');
        }
    }
    items
}

/// The name a `pub` item declares, such as `State` in `pub struct State {`.
fn item_name(item: &str) -> Option<&str> {
    let mut words = item.split_whitespace().skip(1).peekable();
    loop {
        match words.peek().copied() {
            Some("async" | "unsafe" | "extern") => {
                words.next();
            }
            Some("const") => {
                words.next();
                if !matches!(words.peek().copied(), Some("fn" | "unsafe" | "extern")) {
                    break;
                }
            }
            Some("fn" | "struct" | "enum" | "trait" | "type" | "static" | "mod" | "union") => {
                words.next();
                break;
            }
            Some(_) => {
                words.next();
            }
            None => return None,
        }
    }
    words
        .next()?
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .next()
}

/// Every `.rs` file under `dir`, sorted.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("read a core source directory") {
        let path = entry.expect("read a core source directory entry").path();
        if path.is_dir() {
            out.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    out.sort();
    out
}

#[test]
fn item_name_strips_leading_qualifiers() {
    assert_eq!(item_name("pub const fn foo() {}"), Some("foo"));
    assert_eq!(item_name("pub const unsafe fn bar() {}"), Some("bar"));
    assert_eq!(item_name("pub async fn baz() {}"), Some("baz"));
    assert_eq!(item_name("pub unsafe fn qux() {}"), Some("qux"));
    assert_eq!(item_name("pub extern \"C\" fn quux() {}"), Some("quux"));
    assert_eq!(item_name("pub const MAX: usize = 1;"), Some("MAX"));
    assert_eq!(item_name("pub struct State {"), Some("State"));
}
