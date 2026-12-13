use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const PATTERNS: [&str; 5] = [
    "SystemTime::now(",
    "Instant::now(",
    "wall_now_ms(",
    "clock::now_ms(",
    "UNIX_EPOCH",
];
const FIX: &str = "use langspan::time::clock::UnixMs::now() for Unix wall time (ages shown to people, persisted timestamps), BootMs::now() for deadlines/leases/elapsed on this machine, Store::anchored_now_ms for comparisons with event times; do not add rows to tests/fixtures/clock_calls.tsv";

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap()
        .to_str()
        .unwrap()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

#[test]
fn clock_calls_match_allowlist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }

    let mut hits = BTreeMap::new();
    for file in files {
        let path = relative(&file);
        if path == "src/time/clock.rs" {
            continue;
        }
        let source = fs::read_to_string(file).unwrap();
        for (index, line) in source.lines().enumerate() {
            if line.trim_start().starts_with("pub fn wall_now_ms(") {
                continue;
            }
            for pattern in PATTERNS {
                for _ in line.matches(pattern) {
                    hits.entry((path.clone(), pattern))
                        .or_insert_with(Vec::new)
                        .push(index + 1);
                }
            }
        }
    }

    let mut errors = Vec::new();
    for row in include_str!("fixtures/clock_calls.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [path, pattern, count] = fields[..] else {
            panic!("invalid row: {row}")
        };
        let allowed: usize = count.parse().unwrap();
        let lines = hits.entry((path.to_owned(), pattern)).or_default();
        if lines.len() < allowed {
            errors.push(format!(
                "shrink-only: lower {path} {pattern} to {} in tests/fixtures/clock_calls.tsv",
                lines.len()
            ));
        }
        lines.drain(..allowed.min(lines.len()));
    }
    for ((path, pattern), lines) in hits {
        for line in lines {
            errors.push(format!("{path}:{line}: {pattern}"));
        }
    }
    assert!(errors.is_empty(), "{}\n{FIX}", errors.join("\n"));
}

fn now_ms_definitions(file: &Path) -> Vec<String> {
    fs::read_to_string(file)
        .unwrap()
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let defines_now_ms = line.split_once("fn ").is_some_and(|(_, name)| {
                name.trim_start()
                    .strip_prefix("now_ms")
                    .is_some_and(|rest| rest.trim_start().starts_with('('))
            });
            defines_now_ms.then(|| format!("{}:{}", relative(file), index + 1))
        })
        .collect()
}

#[test]
fn shell_has_no_now_ms() {
    let hits = now_ms_definitions(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell.rs"));
    assert!(hits.is_empty(), "fn now_ms in {}", hits.join(", "));
}

#[test]
fn no_private_now_ms_copies() {
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut hits: Vec<_> = files
        .iter()
        .filter(|file| {
            !matches!(
                relative(file).as_str(),
                "src/time/clock.rs" | "src/daemon.rs"
            )
        })
        .flat_map(|file| now_ms_definitions(file))
        .collect();
    hits.sort();
    assert!(hits.is_empty(), "fn now_ms in {}", hits.join(", "));
}
