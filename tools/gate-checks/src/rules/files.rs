use super::common::{Outcome, git};
use crate::py::{self, is_digits, read_text, repr, write_text};

pub const FILE_CEILINGS: &str = "scripts/ratchets/file-ceilings.tsv";
const PYTHON_FILES: &str = "python_files";
const FROZEN_PYTHON_FILES: &str = "frozen_benchmark_python_files";
const OWN_GIT_TEST_FILES: &str = "own_git_test_files";
const OWN_GIT_OR_HOOK_TEST_FILES: &str = "own_git_or_hook_test_files";
const FROZEN_DIRS: [&str; 2] = ["benchmarks/coordination/", "benchmarks/skills/"];
const EXEMPT_PYTHON: [&str; 2] = [
    "tests/fixtures/conformance/sessions_coordinator.py",
    "fuzz/corpus/graph_python/sample.py",
];

enum Measure {
    PythonFiles,
    FrozenPythonFiles,
    OwnGitTestFiles,
    OwnGitOrHookTestFiles,
    Bytes(String),
    Lines(String),
}

fn frozen(path: &str) -> bool {
    FROZEN_DIRS.iter().any(|dir| path.starts_with(dir))
}

impl Measure {
    fn parse(key: &str) -> Option<Measure> {
        if key == PYTHON_FILES {
            return Some(Measure::PythonFiles);
        }
        if key == FROZEN_PYTHON_FILES {
            return Some(Measure::FrozenPythonFiles);
        }
        if key == OWN_GIT_TEST_FILES {
            return Some(Measure::OwnGitTestFiles);
        }
        if key == OWN_GIT_OR_HOOK_TEST_FILES {
            return Some(Measure::OwnGitOrHookTestFiles);
        }
        let (file, unit) = key.rsplit_once(':')?;
        let plain = !file.is_empty()
            && !file.starts_with('/')
            && file
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..");
        match unit {
            "bytes" if plain => Some(Measure::Bytes(file.to_string())),
            "lines" if plain => Some(Measure::Lines(file.to_string())),
            _ => None,
        }
    }

    fn take(&self, root: &str, split: bool) -> Result<(i64, String), String> {
        match self {
            Measure::PythonFiles | Measure::FrozenPythonFiles => {
                let want = matches!(self, Measure::FrozenPythonFiles);
                let files: Vec<String> = python_files(root)?
                    .into_iter()
                    .filter(|path| {
                        !split || (!EXEMPT_PYTHON.contains(&path.as_str()) && frozen(path) == want)
                    })
                    .collect();
                Ok((files.len() as i64, files.join(", ")))
            }
            Measure::OwnGitTestFiles | Measure::OwnGitOrHookTestFiles => {
                let names: &[&str] = match self {
                    Measure::OwnGitTestFiles => &["git"],
                    _ => &["git", "hook"],
                };
                let files = own_helper_test_files(root, names)?;
                Ok((files.len() as i64, files.join(", ")))
            }
            Measure::Bytes(file) => Ok((prose(root, file)?.len() as i64, String::new())),
            Measure::Lines(file) => {
                let text = prose(root, file)?;
                Ok((
                    text.iter().filter(|&&b| b == b'\n').count() as i64,
                    String::new(),
                ))
            }
        }
    }

    fn failure(&self, actual: i64, cap: i64, named: &str) -> String {
        let (file, unit) = match self {
            Measure::PythonFiles => {
                return format!(
                    "{FILE_CEILINGS}: {actual} Python files, ceiling {cap}; write new tooling in Rust (tools/gate-checks or a langspan subcommand), or port or delete a Python file for each one you add: {named}"
                );
            }
            Measure::FrozenPythonFiles => {
                return format!(
                    "{FILE_CEILINGS}: {actual} frozen benchmark Python files, ceiling {cap}; benchmarks/coordination and benchmarks/skills are frozen, so add no Python there: {named}"
                );
            }
            Measure::OwnGitTestFiles => {
                return format!(
                    "{FILE_CEILINGS}: {actual} test files define their own `fn git(`, ceiling {cap}; use tests/support's `git` instead: {named}"
                );
            }
            Measure::OwnGitOrHookTestFiles => {
                return format!(
                    "{FILE_CEILINGS}: {actual} test files define their own `fn git(` or `fn hook(`, ceiling {cap}; use tests/support's `git` or `hook_call` instead: {named}"
                );
            }
            Measure::Bytes(file) => (file, "bytes"),
            Measure::Lines(file) => (file, "lines"),
        };
        format!(
            "{FILE_CEILINGS}: {file} has {actual} {unit}, ceiling {cap}; {file} is loaded into every agent session, so keep it to pointers: put the detail in the doc that owns it (docs/engineering/catalog.md routes topics) and link it"
        )
    }
}

type Rows = Vec<(String, Measure, i64)>;

fn split(rows: &Rows) -> bool {
    rows.iter()
        .any(|(_, measure, _)| matches!(measure, Measure::FrozenPythonFiles))
}

fn load(root: &str) -> Result<Option<Rows>, String> {
    let path = py::join(root, FILE_CEILINGS);
    if !path.is_file() {
        return Ok(None);
    }
    let mut rows: Rows = Vec::new();
    for (number, line) in read_text(&path)?.lines().enumerate() {
        if py::strip(line).is_empty() || line.starts_with('#') {
            continue;
        }
        let at = format!("{FILE_CEILINGS}:{}", number + 1);
        let fields: Vec<&str> = line.split('\t').collect();
        let measure = fields.first().and_then(|key| Measure::parse(key));
        let Some(measure) = measure.filter(|_| fields.len() == 2 && is_digits(fields[1])) else {
            return Err(format!(
                "{at}: expected `{PYTHON_FILES}\\tN`, `{FROZEN_PYTHON_FILES}\\tN`, `FILE:bytes\\tN` or `FILE:lines\\tN`, or `{OWN_GIT_TEST_FILES}\\tN` or `{OWN_GIT_OR_HOOK_TEST_FILES}\\tN`, tab-separated, FILE relative to the root; got {}",
                repr(line)
            ));
        };
        if rows.iter().any(|(key, _, _)| key == fields[0]) {
            return Err(format!("{at}: duplicate key {}", repr(fields[0])));
        }
        rows.push((
            fields[0].to_string(),
            measure,
            fields[1].parse().unwrap_or(0),
        ));
    }
    Ok(Some(rows))
}

fn bases(root: &str) -> (Vec<(String, String)>, bool) {
    let commit = |rev: &str| {
        git(
            root,
            &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
        )
        .map(|sha| py::strip(&sha).to_string())
        .filter(|sha| !sha.is_empty())
    };
    let mut out: Vec<(String, String)> = commit("HEAD")
        .map(|head| ("HEAD".to_string(), head))
        .into_iter()
        .collect();
    let mut targets: Vec<String> = std::env::var("LANGSPAN_GATE_BASE")
        .ok()
        .filter(|base| !base.is_empty())
        .into_iter()
        .collect();
    targets.extend(super::common::land_refs(root));
    let mut resolved = false;
    for target in targets {
        let Some(base) = git(root, &["merge-base", "HEAD", &target])
            .map(|sha| py::strip(&sha).to_string())
            .filter(|sha| !sha.is_empty())
        else {
            continue;
        };
        resolved = true;
        if !out.iter().any(|(_, rev)| *rev == base) {
            out.push((format!("the merge base with {target}"), base));
        }
    }
    (out, resolved)
}

const NO_BASE: &str = "cannot verify file ceilings: no base; set LANGSPAN_GATE_BASE or fetch the branch .langspan/land.json lands onto";

fn ceilings_at(root: &str, rev: &str) -> Option<Vec<(String, i64)>> {
    let text = git(root, &["show", &format!("{rev}:{FILE_CEILINGS}")])?;
    Some(
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .filter(|(_, cap)| is_digits(cap))
            .map(|(key, cap)| (key.to_string(), cap.parse().unwrap_or(0)))
            .collect(),
    )
}

fn restore_from(label: &str, rev: &str) -> String {
    if label == "HEAD" {
        "HEAD".to_string()
    } else {
        rev.chars().take(12).collect()
    }
}

fn deleted_table(root: &str) -> Vec<String> {
    let (bases, resolved) = bases(root);
    let had = bases
        .iter()
        .find(|(_, rev)| ceilings_at(root, rev).is_some());
    let in_history = || {
        git(
            root,
            &["log", "-1", "--format=%H", "HEAD", "--", FILE_CEILINGS],
        )
        .is_some_and(|sha| !py::strip(&sha).is_empty())
    };
    match had {
        Some((label, rev)) => vec![format!(
            "{FILE_CEILINGS}: missing, but {label} has it; ceilings only go down: restore it with `git checkout {} -- {FILE_CEILINGS}`",
            restore_from(label, rev)
        )],
        None if !resolved && in_history() => vec![format!("{FILE_CEILINGS}: {NO_BASE}")],
        None => Vec::new(),
    }
}

fn raised(root: &str, rows: &Rows) -> Vec<String> {
    let (bases, resolved) = bases(root);
    if !resolved {
        return vec![format!("{FILE_CEILINGS}: {NO_BASE}")];
    }
    let mut failures: Vec<(String, String)> = Vec::new();
    for (label, rev) in bases {
        for (key, before) in ceilings_at(root, &rev).unwrap_or_default() {
            if failures.iter().any(|(seen, _)| *seen == key) {
                continue;
            }
            let failure = match rows.iter().find(|(name, _, _)| *name == key) {
                None => format!(
                    "{FILE_CEILINGS}: {key} has a ceiling of {before} at {label} and no row now; ceilings only go down: restore the row `{key}\t{before}`, or a lower ceiling"
                ),
                Some((_, _, cap)) if *cap > before => format!(
                    "{FILE_CEILINGS}: {key} ceiling {cap} is higher than {before} at {label}; ceilings only go down: set it back to {before} or lower, and shrink what it measures instead"
                ),
                Some(_) => continue,
            };
            failures.push((key, failure));
        }
    }
    failures.into_iter().map(|(_, failure)| failure).collect()
}

fn prose(root: &str, file: &str) -> Result<Vec<u8>, String> {
    let path = py::join(root, file);
    if !path.exists() {
        return Ok(Vec::new());
    }
    std::fs::read(&path).map_err(|e| format!("{FILE_CEILINGS}: {file}: {e}"))
}

fn defines_fn(source: &str, name: &str) -> bool {
    let needle = format!("fn {name}(");
    source.lines().any(|line| {
        let mut rest = line.trim_start();
        for prefix in ["pub(crate) ", "pub(super) ", "pub ", "async ", "unsafe "] {
            if let Some(after) = rest.strip_prefix(prefix) {
                rest = after.trim_start();
            }
        }
        rest.starts_with(&needle)
    })
}

fn own_helper_test_files(root: &str, names: &[&str]) -> Result<Vec<String>, String> {
    let mut pending = vec![py::join(root, "tests")];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry
                .map_err(|e| format!("{FILE_CEILINGS}: {}: {e}", dir.display()))?
                .path();
            let relative = path
                .strip_prefix(root)
                .map_err(|e| format!("{FILE_CEILINGS}: {}: {e}", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                if relative != "tests/support" {
                    pending.push(path);
                }
            } else if relative.ends_with(".rs") {
                let text = read_text(&path)?;
                if names.iter().any(|name| defines_fn(&text, name)) {
                    files.push(relative);
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

fn python_files(root: &str) -> Result<Vec<String>, String> {
    let args = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        "*.py",
    ];
    let Some(out) = git(root, &args) else {
        return Err(format!(
            "{FILE_CEILINGS}: counting Python files needs `git ls-files`, and {root} isn't a Git work tree"
        ));
    };
    let mut files: Vec<String> = out
        .split('\0')
        .filter(|path| !path.is_empty() && py::join(root, path).is_file())
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

pub fn check(root: &str) -> Outcome {
    let Some(rows) = load(root)? else {
        return Ok((deleted_table(root), Vec::new()));
    };
    let (mut failures, mut improvements) = (raised(root, &rows), Vec::new());
    let split = split(&rows);
    for (key, measure, cap) in rows {
        let (actual, named) = measure.take(root, split)?;
        if actual > cap {
            failures.push(measure.failure(actual, cap, &named));
        } else if actual < cap {
            improvements.push(format!(
                "{FILE_CEILINGS}: {key} is {actual}, ceiling {cap}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {FILE_CEILINGS}`"
            ));
        }
    }
    Ok((failures, improvements))
}

pub fn tighten(root: &str) -> Result<(), String> {
    let Some(rows) = load(root)? else {
        return Err(format!("{FILE_CEILINGS}: file not found"));
    };
    let path = py::join(root, FILE_CEILINGS);
    let split = split(&rows);
    let mut text = String::new();
    for line in read_text(&path)?.lines() {
        let key = line.split('\t').next().filter(|_| !line.starts_with('#'));
        match rows.iter().find(|(name, _, _)| Some(name.as_str()) == key) {
            Some((name, measure, cap)) => {
                let (actual, _) = measure.take(root, split)?;
                text.push_str(&format!("{name}\t{}\n", (*cap).min(actual)));
            }
            None => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    write_text(&path, &text)
}
