use super::bin_writes::without_comments;
use super::comments::counted_sources;
use crate::paths::normpath;
use crate::py::{self, read_text};
use crate::re;
use crate::ws::{dirname, join_rel};
use std::collections::BTreeSet;
use std::path::Path;

fn in_a_tests_folder(root: &str, path: &str) -> Option<bool> {
    let parts: Vec<&str> = path.split('/').collect();
    let at = (0..parts.len()).find(|&at| {
        let package = parts[..at].join("/");
        parts[at] == "tests" && py::join(root, &join_rel(&package, "Cargo.toml")).is_file()
    })?;
    let below = &parts[at + 1..];
    Some(below.len() == 1 || (below.len() == 2 && below[1] == "main.rs"))
}

fn included(path: &str, by_path: bool, text: &str) -> Vec<(String, bool)> {
    let dir = dirname(path);
    let stem = Path::new(path).file_stem().unwrap_or_default();
    let stem = stem.to_str().unwrap_or_default();
    let home = if by_path || ["mod", "lib", "main"].contains(&stem) {
        dir.to_string()
    } else {
        join_rel(dir, stem)
    };
    let inline = join_rel(&home, "inline_module");
    let mut found = Vec::new();
    for named in re!(r#"(?:\bpath\s*=|\binclude!\s*\()\s*"([^"]+\.rs)""#).captures_iter(text) {
        for from in [dir, &inline] {
            found.push((normpath(&join_rel(from, &named[1])), true));
        }
    }
    for module in re!(r"\bmod\s+(\w+)\s*;").captures_iter(text) {
        for file in [".rs", "/mod.rs"] {
            found.push((join_rel(&home, &format!("{}{file}", &module[1])), false));
        }
    }
    found
}

pub fn check(root: &str) -> Result<Vec<String>, String> {
    let mut left = BTreeSet::new();
    let mut open = Vec::new();
    for path in counted_sources(root)? {
        if !path.ends_with(".rs") {
            continue;
        }
        match in_a_tests_folder(root, &path) {
            Some(false) => _ = left.insert(path),
            root_of_tests => open.push((path, root_of_tests.is_some())),
        }
    }
    while let Some((path, by_path)) = open.pop() {
        let text = without_comments(&read_text(&py::join(root, &path))?);
        for (file, by_path) in included(&path, by_path, &text) {
            if left.remove(&file) {
                open.push((file, by_path));
            }
        }
    }
    let refused = left.iter().map(|path| {
        format!("{path}: no test program includes it, so nothing compiles or runs it. Name it with `mod` in the file above it, or delete it")
    });
    Ok(refused.collect())
}
