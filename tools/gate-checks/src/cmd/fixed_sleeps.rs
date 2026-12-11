use crate::paths::normpath;
use crate::{py, re};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const LIMIT_MS: u128 = 200;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

pub fn policy_file(rel: &str) -> PathBuf {
    match std::env::var_os("LANGSPAN_GATE_POLICY") {
        Some(policy) if !policy.is_empty() => Path::new(&policy).join(rel),
        _ => PathBuf::from(rel),
    }
}

fn argument(text: &str, start: usize) -> &str {
    let mut depth = 0usize;
    for (index, c) in text[start..].char_indices() {
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return &text[start + 1..start + index];
            }
        }
    }
    &text[start + 1..]
}

fn is_short(arg: &str) -> bool {
    let Some(found) =
        re!(r"^\s*(?:std::time::)?Duration::from_(millis|micros|nanos)\(\s*([0-9_]+)\s*\)\s*\z")
            .captures(arg)
    else {
        return false;
    };
    let unit = found.get(1).map_or("", |m| m.as_str());
    let digits = found.get(2).map_or("", |m| m.as_str()).replace('_', "");
    let per_ms: u128 = match unit {
        "millis" => 1,
        "micros" => 1_000,
        _ => 1_000_000,
    };
    digits
        .parse::<u128>()
        .is_ok_and(|value| value < LIMIT_MS * per_ms)
}

pub fn fixed_sleeps(text: &str) -> Vec<usize> {
    let mut code = String::with_capacity(text.len());
    let mut last = 0;
    for m in py::finds(re!(r"//[^\n]*"), text, 0) {
        let range = m.get(0).map_or(0..0, |m| m.range());
        code.push_str(&text[last..range.start]);
        code.extend(std::iter::repeat_n(
            ' ',
            text[range.clone()].chars().count(),
        ));
        last = range.end;
    }
    code.push_str(&text[last..]);
    py::finds(re!(r"\bsleep\("), &code, 0)
        .iter()
        .filter_map(|m| m.get(0))
        .filter(|m| !is_short(argument(&code, m.end() - 1)))
        .map(|m| py::count_nl(&code, m.start()) + 1)
        .collect()
}

fn allowlist(path: &Path) -> Result<BTreeMap<String, usize>, String> {
    let text = py::read_text(path)?;
    let mut allowed = BTreeMap::new();
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let line = line.strip_suffix('\n').unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 2
            || !fields[1].chars().all(|c| c.is_ascii_digit())
            || fields[1].is_empty()
        {
            return Err(format!(
                "{}:{}: expected PATH<TAB>COUNT, found {}",
                path.display(),
                number + 1,
                py::repr(line)
            ));
        }
        allowed.insert(
            fields[0].to_string(),
            fields[1].parse().unwrap_or(usize::MAX),
        );
    }
    Ok(allowed)
}

pub fn walk(
    root: &str,
    each: &mut dyn FnMut(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Ok(());
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{root}/{name}");
        let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
        let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
        if is_dir {
            if !is_link {
                dirs.push(path);
            }
        } else {
            files.push(name);
        }
    }
    files.sort();
    for name in files {
        each(root, &name)?;
    }
    for dir in dirs {
        walk(&dir, each)?;
    }
    Ok(())
}

pub fn read_source(path: &str) -> Result<String, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| py::os_error(&e, Path::new(path)))?
        .len();
    if size > MAX_FILE_BYTES {
        return Err(format!(
            "{path} is over {MAX_FILE_BYTES} bytes; check what wrote it"
        ));
    }
    py::read_text(Path::new(path))
}

fn scan(root: &str) -> Result<BTreeMap<String, Vec<usize>>, String> {
    let mut found = BTreeMap::new();
    walk(root, &mut |directory, name| {
        if !name.ends_with(".rs") {
            return Ok(());
        }
        let path = format!("{directory}/{name}");
        let lines = fixed_sleeps(&read_source(&path)?);
        if !lines.is_empty() {
            found.insert(normpath(&path), lines);
        }
        Ok(())
    })?;
    Ok(found)
}

pub struct Outcome {
    pub code: i32,
    pub out: String,
    pub err: String,
}

pub fn check(dir: &str, allowlist_path: &Path) -> Outcome {
    let fail = |e: String| Outcome {
        code: 1,
        out: String::new(),
        err: format!("{e}\n"),
    };
    let root = normpath(dir);
    let found = match scan(&root) {
        Ok(found) => found,
        Err(e) => return fail(e),
    };
    let listed = match allowlist(allowlist_path) {
        Ok(listed) => listed,
        Err(e) => return fail(e),
    };
    let prefix = format!("{root}/");
    let allowed: BTreeMap<String, usize> = listed
        .into_iter()
        .map(|(path, count)| (normpath(&path), count))
        .filter(|(path, _)| path.starts_with(&prefix))
        .collect();
    let mut problems = Vec::new();
    let mut improvements = Vec::new();
    let paths: BTreeSet<&String> = found.keys().chain(allowed.keys()).collect();
    for path in paths {
        let lines = found.get(path).map_or(&[][..], Vec::as_slice);
        let ceiling = allowed.get(path).copied().unwrap_or(0);
        if lines.len() > ceiling {
            let at: Vec<String> = lines.iter().map(usize::to_string).collect();
            problems.push(format!(
                "{path}: {} fixed sleep(s) of {LIMIT_MS} ms or more (lines {}), {ceiling} allowed; wait on the condition with tests/support/waits.rs instead",
                lines.len(),
                at.join(", ")
            ));
        } else if lines.len() < ceiling {
            let fix = if lines.is_empty() {
                "remove its line".to_string()
            } else {
                format!("lower its count to {}", lines.len())
            };
            improvements.push(format!(
                "{path}: {} fixed sleep(s), ceiling {ceiling}; {fix} in scripts/fixed-sleeps.tsv by hand",
                lines.len()
            ));
        }
    }
    let total: usize = found.values().map(Vec::len).sum();
    let mut out: String = improvements
        .iter()
        .map(|line| format!("improved: {line}\n"))
        .collect();
    let err: String = problems
        .iter()
        .map(|problem| format!("fixed-sleeps: {problem}\n"))
        .collect();
    if !problems.is_empty() {
        return Outcome { code: 1, out, err };
    }
    out.push_str(&format!(
        "fixed-sleeps: {total} fixed sleep(s) in {root}, as scripts/fixed-sleeps.tsv allows\n"
    ));
    Outcome { code: 0, out, err }
}

pub fn main(args: &[String]) -> i32 {
    if args.len() != 1 {
        eprintln!("usage: gate-checks fixed-sleeps DIR");
        return 1;
    }
    let outcome = check(&args[0], &policy_file("scripts/fixed-sleeps.tsv"));
    py::emit(&outcome.out, &outcome.err);
    outcome.code
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree(PathBuf);

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn higher_count_fails_and_lower_count_prints_improved_and_passes() {
        let tree = Tree(std::env::temp_dir().join(format!("fixed-sleeps-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&tree.0);
        std::fs::create_dir_all(tree.0.join("tests")).unwrap();
        let allowlist = tree.0.join("fixed-sleeps.tsv");
        std::fs::write(&allowlist, "tests/legacy.rs\t1\n").unwrap();
        let source = tree.0.join("tests/legacy.rs");
        let dir = format!("{}/tests", tree.0.display());
        let legacy = format!("{dir}/legacy.rs");
        std::fs::write(&allowlist, format!("{legacy}\t1\n")).unwrap();
        std::fs::write(
            &source,
            "fn a() {\n    std::thread::sleep(Duration::from_millis(250));\n}\n",
        )
        .unwrap();
        let first = check(&dir, &allowlist);
        assert_eq!(first.code, 0, "{}", first.err);

        std::fs::write(
            &source,
            "fn a() {\n    std::thread::sleep(Duration::from_millis(250));\n    std::thread::sleep(Duration::from_secs(1));\n}\n",
        )
        .unwrap();
        let grew = check(&dir, &allowlist);
        assert_eq!(grew.code, 1);
        assert!(grew.err.contains("2 fixed sleep(s)"), "{}", grew.err);
        assert!(grew.err.contains("1 allowed"), "{}", grew.err);
        assert!(grew.err.contains("(lines 2, 3)"), "{}", grew.err);

        std::fs::write(&source, "fn a() {}\n").unwrap();
        let shrunk = check(&dir, &allowlist);
        assert_eq!(shrunk.code, 0, "{}", shrunk.err);
        assert!(
            shrunk
                .out
                .contains(&format!("improved: {legacy}: 0 fixed sleep(s), ceiling 1")),
            "{}",
            shrunk.out
        );
        assert_eq!(shrunk.err, "");
    }

    #[test]
    fn short_literal_sleeps_and_commented_sleeps_do_not_count() {
        let text = "fn a() {\n    sleep(Duration::from_millis(199));\n    sleep(std::time::Duration::from_micros(150_000));\n    // sleep(Duration::from_secs(9));\n    sleep(Duration::from_millis(200));\n    sleep(TICK);\n}\n";
        assert_eq!(fixed_sleeps(text), vec![5, 6]);
    }
}
