use super::common::{Outcome, git};
use crate::py::{self, is_digits, read_text, repr, write_text};

pub const FILE_CEILINGS: &str = "scripts/ratchets/file-ceilings.tsv";
const PYTHON_FILES: &str = "python_files";

type Rows = Vec<(String, i64)>;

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
        if fields.len() != 2 || fields[0] != PYTHON_FILES || !is_digits(fields[1]) {
            return Err(format!(
                "{at}: expected `{PYTHON_FILES}\\tN`, tab-separated; got {}",
                repr(line)
            ));
        }
        if rows.iter().any(|(key, _)| key == fields[0]) {
            return Err(format!("{at}: duplicate key {}", repr(fields[0])));
        }
        rows.push((fields[0].to_string(), fields[1].parse().unwrap_or(0)));
    }
    Ok(Some(rows))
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
        return Ok((Vec::new(), Vec::new()));
    };
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for (key, cap) in rows {
        let files = python_files(root)?;
        let actual = files.len() as i64;
        if actual > cap {
            failures.push(format!(
                "{FILE_CEILINGS}: {actual} Python files, ceiling {cap}; write new tooling in Rust (tools/gate-checks or a langspan subcommand), or port or delete a Python file for each one you add: {}",
                files.join(", ")
            ));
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
    let mut text = String::new();
    for line in read_text(&path)?.lines() {
        let key = line.split('\t').next().filter(|_| !line.starts_with('#'));
        match rows.iter().find(|(name, _)| Some(name.as_str()) == key) {
            Some((name, cap)) => {
                let actual = python_files(root)?.len() as i64;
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
