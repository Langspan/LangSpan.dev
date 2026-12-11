use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const FLOOR: usize = 90;
const NEEDS_ROW: usize = 100;
const MARGIN: i64 = 20;
const BASELINE: &str = "scripts/coverage-baseline.tsv";
const EXPORTS: [&str; 2] = ["production.lcov", "all.lcov"];
const USAGE: &str = "usage: gate-checks coverage-report [--prepare | --write-baseline] ROOT DIR";
const HOW: &str = " (docs/development-process.md#coverage)";

type Counts = BTreeMap<usize, u64>;

fn production(relative: &str) -> bool {
    if relative.starts_with("src/") {
        return true;
    }
    relative
        .strip_prefix("crates/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(name, rest)| !name.is_empty() && rest.starts_with("src/"))
}

fn normpath(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn int(text: &str) -> Result<i64, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("invalid literal for int() with base 10: '{text}'"))
}

fn da(line: &str) -> Result<(i64, i64), String> {
    let mut fields = line[3..].trim_end_matches('\n').split(',');
    let number = int(fields.next().unwrap_or(""))?;
    let count = int(fields.next().ok_or("not enough values to unpack")?)?;
    Ok((number, count))
}

fn lines(path: &Path) -> Result<(BTreeMap<String, Counts>, usize), String> {
    let mut files: BTreeMap<String, Counts> = BTreeMap::new();
    let mut current: Option<String> = None;
    let mut outside = 0;
    for line in read(path)?.lines() {
        if let Some(source) = line.strip_prefix("SF:") {
            let source = source.trim();
            if source.starts_with('/') {
                outside += 1;
                current = None;
                continue;
            }
            let relative = normpath(source);
            current = if production(&relative) {
                files.entry(relative.clone()).or_default();
                Some(relative)
            } else {
                None
            };
        } else if line.starts_with("DA:")
            && let Some(file) = &current
        {
            let (number, count) = da(line)?;
            let counts = files.entry(file.clone()).or_default();
            let number = number.max(0) as usize;
            let count = count.max(0) as u64;
            let slot = counts.entry(number).or_insert(0);
            *slot = (*slot).max(count);
        }
    }
    Ok((files, outside))
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn starts(text: &[char], at: usize, word: &str) -> bool {
    word.chars()
        .enumerate()
        .all(|(k, c)| text.get(at + k) == Some(&c))
}

fn find(text: &[char], from: usize, word: &str) -> Option<usize> {
    (from..text.len()).find(|&i| starts(text, i, word))
}

fn code_only(text: &[char]) -> Vec<char> {
    let n = text.len();
    let mut out = text.to_vec();
    let mut i = 0;
    while i < n {
        let c = text[i];
        let end = if starts(text, i, "//") {
            find(text, i, "\n").unwrap_or(n)
        } else if starts(text, i, "/*") {
            let (mut e, mut depth) = (i + 2, 1);
            while e < n && depth > 0 {
                if starts(text, e, "/*") {
                    depth += 1;
                    e += 2;
                } else if starts(text, e, "*/") {
                    depth -= 1;
                    e += 2;
                } else {
                    e += 1;
                }
            }
            e
        } else if c == 'r'
            && (i == 0
                || !ident(text[i - 1])
                || (text[i - 1] == 'b' && (i < 2 || !ident(text[i - 2]))))
        {
            let hashes = text[i + 1..].iter().take_while(|c| **c == '#').count();
            if text.get(i + 1 + hashes) != Some(&'"') {
                i += 1;
                continue;
            }
            let close: String = std::iter::once('"')
                .chain(std::iter::repeat_n('#', hashes))
                .collect();
            find(text, i + 2 + hashes, &close).map_or(n, |p| p + 1 + hashes)
        } else if c == '"' {
            let mut e = i + 1;
            while e < n && text[e] != '"' {
                e += if text[e] == '\\' { 2 } else { 1 };
            }
            e + 1
        } else if c == '\'' && i + 1 < n && text[i + 1] == '\\' {
            find(text, i + 3, "'").map_or(n, |p| p + 1)
        } else if c == '\'' && i + 2 < n && text[i + 2] == '\'' {
            i + 3
        } else {
            i += 1;
            continue;
        };
        for slot in out.iter_mut().take(end.min(n)).skip(i) {
            if *slot != '\n' {
                *slot = ' ';
            }
        }
        i = end;
    }
    out
}

fn test_only_starts(code: &[char]) -> Vec<usize> {
    let mut found = Vec::new();
    for i in 0..code.len() {
        if !starts(code, i, "#[cfg(") {
            continue;
        }
        let mut at = i + 6;
        if starts(code, at, "all(") {
            at += 4;
        }
        if starts(code, at, "test") && !code.get(at + 4).is_some_and(|c| ident(*c)) {
            found.push(i);
        }
    }
    found
}

fn newlines(code: &[char], end: usize) -> usize {
    code[..end.min(code.len())]
        .iter()
        .filter(|c| **c == '\n')
        .count()
}

fn test_only(text: &str) -> BTreeSet<usize> {
    let chars: Vec<char> = text.chars().collect();
    let code = code_only(&chars);
    let mut found = BTreeSet::new();
    let mut after = 0;
    for start in test_only_starts(&code) {
        if start < after {
            continue;
        }
        let mut stack = Vec::new();
        let mut end = code.len();
        for (q, &c) in code.iter().enumerate().skip(start + 1) {
            if "([{".contains(c) {
                stack.push(c);
            } else if ")]}".contains(c) {
                let Some(opened) = stack.pop() else {
                    end = q.saturating_sub(1);
                    break;
                };
                if c == '}' && opened == '{' && stack.is_empty() {
                    end = q;
                    break;
                }
            } else if ";,".contains(c) && stack.is_empty() {
                end = q;
                break;
            }
        }
        let first = newlines(&code, start) + 1;
        found.extend(first..newlines(&code, end) + 2);
        after = end;
    }
    found
}

fn realpath(path: &Path) -> PathBuf {
    if let Ok(found) = std::fs::canonicalize(path) {
        return found;
    }
    let mut kept = PathBuf::new();
    let mut rest = Vec::new();
    let mut probe = path.to_path_buf();
    loop {
        if let Ok(found) = std::fs::canonicalize(&probe) {
            kept = found;
            break;
        }
        match (probe.file_name().map(|n| n.to_owned()), probe.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                probe = parent.to_path_buf();
            }
            _ => break,
        }
    }
    for name in rest.into_iter().rev() {
        kept.push(name);
    }
    kept
}

fn relative_to(path: &Path, root: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    if rest
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let text = rest.to_string_lossy().into_owned();
    Some(if text.is_empty() { ".".into() } else { text })
}

fn prepare(root: &Path, out: &Path) -> Result<(), String> {
    for name in EXPORTS {
        let path = out.join(name);
        let text = read(&path)?;
        let mut kept = String::new();
        let mut skip = BTreeSet::new();
        let (mut found, mut hit) = (0usize, 0usize);
        for raw in text.split_inclusive('\n') {
            let mut line = raw.to_string();
            if raw.starts_with("DA:") {
                let (number, count) = da(raw)?;
                if number >= 0 && skip.contains(&(number as usize)) {
                    continue;
                }
                found += 1;
                hit += usize::from(count > 0);
            } else if raw.starts_with("LF:") {
                line = format!("LF:{found}\n");
            } else if raw.starts_with("LH:") {
                line = format!("LH:{hit}\n");
            } else if let Some(source) = raw.strip_prefix("SF:") {
                found = 0;
                hit = 0;
                let mut source = source.trim().to_string();
                if source.starts_with('/')
                    && let Some(relative) = relative_to(&realpath(Path::new(&source)), root)
                {
                    source = relative;
                }
                line = format!("SF:{source}\n");
                skip = BTreeSet::new();
                let file = root.join(&source);
                if name == "production.lcov" && !source.starts_with('/') && file.is_file() {
                    skip = test_only(&read(&file)?);
                }
            }
            kept.push_str(&line);
        }
        let temp = out.join(format!("{name}.tmp"));
        std::fs::write(&temp, kept).map_err(|e| format!("{}: {e}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn tenths(covered: usize, total: usize) -> i64 {
    if total == 0 {
        return 1000;
    }
    (1000.0 * covered as f64 / total as f64).round_ties_even() as i64
}

fn shown(value: i64) -> String {
    format!("{}.{}", value.div_euclid(10), value.rem_euclid(10))
}

fn read_baseline(path: &Path) -> Result<BTreeMap<String, i64>, String> {
    let mut rows = BTreeMap::new();
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parsed = line.split_once('\t').and_then(|(file, value)| {
            let (whole, tenth) = value.split_once('.')?;
            let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
            (!file.is_empty()
                && !file.contains('\t')
                && digits(whole)
                && tenth.len() == 1
                && digits(tenth))
            .then(|| {
                Some((
                    file.to_string(),
                    whole.parse::<i64>().ok()? * 10 + tenth.parse::<i64>().ok()?,
                ))
            })
            .flatten()
        });
        let Some((file, value)) = parsed else {
            return Err(format!(
                "coverage-report: {}:{}: write each row as PATH, a tab, and a percentage with one decimal, such as 91.4",
                path.display(),
                index + 1
            ));
        };
        rows.insert(file, value);
    }
    Ok(rows)
}

fn write_baseline(path: &Path, rows: &BTreeMap<String, i64>) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out: String = text
        .split_inclusive('\n')
        .filter(|line| line.starts_with('#'))
        .collect();
    for (file, value) in rows {
        out.push_str(&format!("{file}\t{}\n", shown(*value)));
    }
    std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

fn report(root: &Path, out: &Path, write: bool) -> Result<i32, String> {
    let (production, outside) = lines(&out.join("production.lcov"))?;
    let (every, _) = lines(&out.join("all.lcov"))?;
    let mut measured: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (file, counts) in &production {
        if counts.is_empty() {
            continue;
        }
        let unit = every.get(file);
        let covered = counts
            .iter()
            .filter(|(n, c)| **c > 0 || unit.and_then(|u| u.get(n)).is_some_and(|u| *u > 0))
            .count();
        measured.insert(file.clone(), (counts.len(), covered));
    }
    if measured.is_empty() {
        let hint = if outside > 0 {
            format!(
                "it names {outside} source{} outside the checkout by absolute path; run gate-checks coverage-report --prepare ROOT DIR in the checkout that built them",
                if outside == 1 { "" } else { "s" }
            )
        } else {
            "did the tests run?".to_string()
        };
        eprintln!(
            "coverage-report: no production lines in {}; {hint}",
            out.display()
        );
        return Ok(1);
    }
    let baseline_path = root.join(BASELINE);
    let current: BTreeMap<&String, i64> = measured
        .iter()
        .map(|(file, (t, c))| (file, tenths(*c, *t)))
        .collect();
    if write {
        let rows = measured
            .iter()
            .filter(|(_, (t, _))| *t >= NEEDS_ROW)
            .map(|(file, _)| (file.clone(), current[file]))
            .collect();
        write_baseline(&baseline_path, &rows)?;
    }
    let baseline = read_baseline(&baseline_path)?;
    let total: usize = measured.values().map(|(t, _)| t).sum();
    let covered: usize = measured.values().map(|(_, c)| c).sum();
    let mut failures = Vec::new();
    if covered * 100 < FLOOR * total {
        failures.push(format!(
            "the total, {}% of production lines, is under the {FLOOR}% floor",
            shown(tenths(covered, total))
        ));
    }
    for (file, base) in &baseline {
        match current.get(file) {
            None if !root.join(file).is_file() => failures.push(format!(
                "`{file}` has a baseline row but no longer exists; move its row to the files its lines went to{HOW}"
            )),
            None => failures.push(format!(
                "`{file}` has a baseline row but no production lines measured; remove the row{HOW}"
            )),
            Some(now) if base - now > MARGIN => failures.push(format!(
                "`{file}` covers {}% of its production lines, more than {} points under its baseline of {}%",
                shown(*now),
                MARGIN / 10,
                shown(*base)
            )),
            Some(_) => {}
        }
    }
    for (file, (t, _)) in &measured {
        if !baseline.contains_key(file) && *t >= NEEDS_ROW {
            failures.push(format!(
                "`{file}` has {t} production lines and no baseline row; add one{HOW}"
            ));
        }
    }
    let mut text = String::from("## Coverage\n\n");
    text.push_str(&format!(
        "Production lines covered: {}% ({covered} of {total}); the floor is {FLOOR}%.\n",
        shown(tenths(covered, total))
    ));
    text.push_str(&format!(
        "No file may fall more than {} points under its baseline row; a file of {NEEDS_ROW} production lines or more needs one.\n\n",
        MARGIN / 10
    ));
    for failure in &failures {
        text.push_str(&format!("- **Fails:** {failure}\n"));
        eprintln!("coverage-report: {failure}");
    }
    if !failures.is_empty() {
        text.push('\n');
    }
    text.push_str("| File | Lines | Covered | % | Baseline |\n");
    text.push_str("| --- | ---: | ---: | ---: | ---: |\n");
    for (file, (t, c)) in &measured {
        let base = baseline.get(file).map_or("none".to_string(), |b| shown(*b));
        text.push_str(&format!(
            "| `{file}` | {t} | {c} | {} | {base} |\n",
            shown(current[file])
        ));
    }
    print!("{text}");
    Ok(i32::from(!failures.is_empty()))
}

fn binaries(path: &str, kinds: &[String]) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let listed = value
        .get("rust-binaries")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| format!("{path}: no rust-binaries"))?;
    let mut out = String::new();
    for binary in listed.values() {
        let kind = binary.get("kind").and_then(serde_json::Value::as_str);
        if kind.is_some_and(|kind| kinds.iter().any(|k| k == kind)) {
            let found = binary
                .get("binary-path")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| format!("{path}: a binary has no binary-path"))?;
            out.push_str(found);
            out.push('\n');
        }
    }
    print!("{out}");
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("--binaries") {
        let Some(path) = args.get(1) else {
            eprintln!("usage: gate-checks coverage-report --binaries BINARIES.json KIND...");
            return 2;
        };
        return match binaries(path, &args[2..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("coverage-report: {e}");
                1
            }
        };
    }
    let write = args.iter().any(|a| a == "--write-baseline");
    let ready = args.iter().any(|a| a == "--prepare");
    let rest: Vec<&String> = args
        .iter()
        .filter(|a| *a != "--prepare" && *a != "--write-baseline")
        .collect();
    if rest.len() != 2 || (write && ready) {
        eprintln!("{USAGE}");
        return 2;
    }
    let root = realpath(Path::new(rest[0]));
    let out = Path::new(rest[1]);
    let outcome = if ready {
        prepare(&root, out).map(|()| 0)
    } else {
        report(&root, out, write)
    };
    match outcome {
        Ok(code) => code,
        Err(e) => {
            eprintln!("coverage-report: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_items_run_from_their_attribute_to_their_end() {
        let source = "fn a() {}\n#[cfg(test)]\nmod t {\n    \"}\";\n}\nfn b() {}\n#[cfg(all(test, unix))]\nuse x;\n#[cfg(tests)]\nfn c() {}\n// #[cfg(test)]\nfn d() {}\n";
        assert_eq!(
            test_only(source).into_iter().collect::<Vec<_>>(),
            [2, 3, 4, 5, 7, 8]
        );
    }

    #[test]
    fn tenths_round_half_to_even_like_python() {
        assert_eq!(tenths(1, 8), 125);
        assert_eq!(tenths(3, 8), 375);
        assert_eq!(tenths(0, 0), 1000);
        assert_eq!(shown(950), "95.0");
    }
}
