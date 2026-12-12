use super::fixed_sleeps::{policy_file, read_source, walk};
use crate::paths::normpath;
use crate::{py, re, re_at};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const LIMIT_NS: u128 = 5_000_000_000;
const USAGE: &str = "usage: gate-checks test-deadlines DIR [--allowlist PATH] [--tighten]";

type Hit = (usize, &'static str, String);

fn blank(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\n' { '\n' } else { ' ' })
        .collect()
}

fn block_comment_end(src: &str, start: usize) -> usize {
    let bytes = src.as_bytes();
    let (mut depth, mut index) = (1, start + 2);
    while index < bytes.len() && depth > 0 {
        if bytes[index..].starts_with(b"/*") {
            depth += 1;
            index += 2;
        } else if bytes[index..].starts_with(b"*/") {
            depth -= 1;
            index += 2;
        } else {
            index += 1;
        }
    }
    index
}

fn boundary(src: &str, mut at: usize) -> usize {
    while at < src.len() && !src.is_char_boundary(at) {
        at += 1;
    }
    at.min(src.len())
}

pub fn strip_rust(src: &str) -> String {
    let total = src.len();
    let mut out = String::with_capacity(total);
    let mut index = 0;
    while index < total {
        let Some(found) = re!(r#"//|/\*|b?r#*"|b?"|b?'"#).find_at(src, index) else {
            out.push_str(&src[index..]);
            break;
        };
        out.push_str(&src[index..found.start()]);
        index = found.start();
        let tok = found.as_str();
        let end = if tok == "//" {
            py::find_from(src, "\n", index).unwrap_or(total)
        } else if tok == "/*" {
            boundary(src, block_comment_end(src, index))
        } else if tok.ends_with('\'') {
            match re_at!(r"b?'(?:\\.[^']*|[^\\'])'").find(&src[index..]) {
                Some(char_match) => index + char_match.end(),
                None => {
                    out.push_str(&src[index..found.end()]);
                    index = found.end();
                    continue;
                }
            }
        } else if tok.contains('r') {
            let hashes = tok.chars().filter(|&c| c == '#').count();
            let close = format!("\"{}", "#".repeat(hashes));
            py::find_from(src, &close, found.end()).map_or(total, |at| at + close.len())
        } else {
            let bytes = src.as_bytes();
            let mut end = found.end();
            while end < total && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            (end + 1).min(total)
        };
        out.push_str(&blank(&src[index..end]));
        index = end;
    }
    out
}

pub fn call_args(code: &str, open_paren: usize) -> Vec<(usize, usize)> {
    let mut depth = 0i64;
    let mut start = open_paren + 1;
    let mut args = Vec::new();
    for (offset, ch) in code[open_paren..].bytes().enumerate() {
        let index = open_paren + offset;
        match ch {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    args.push((start, index));
                    return args;
                }
            }
            b',' if depth == 1 => {
                args.push((start, index));
                start = index + 1;
            }
            _ => {}
        }
    }
    args
}

fn is_short(unit: &str, raw: &str) -> bool {
    let per: u128 = match unit {
        "secs" => 1_000_000_000,
        "millis" => 1_000_000,
        "micros" => 1_000,
        _ => 1,
    };
    raw.replace('_', "")
        .parse::<u128>()
        .is_ok_and(|value| value.saturating_mul(per) < LIMIT_NS)
}

pub fn has_invariant(raw_lines: &[&str], lines: &[usize]) -> bool {
    lines
        .iter()
        .flat_map(|&line| [line, line.wrapping_sub(1)])
        .any(|line| {
            (1..=raw_lines.len()).contains(&line)
                && re!(r"(?://|/\*)[^\n]*\bINVARIANT:\s*\S").is_match(raw_lines[line - 1])
        })
}

fn tail(code: &str, end: usize, chars: usize) -> &str {
    let start = code[..end]
        .char_indices()
        .rev()
        .nth(chars - 1)
        .map_or(0, |(at, _)| at);
    &code[start..end]
}

pub fn format_violation(path: &str, line: usize, kind: &str, detail: &str) -> String {
    if kind == "sleep" {
        return format!(
            "{path}:{line}: raw sleep in a test; wait on the real signal with support::wait_for(...) (or mark a deliberate short-timeout test with // INVARIANT: why)"
        );
    }
    format!(
        "{path}:{line}: short wait/poll ceiling ({detail}) under 5 s; wait on the real signal with support::wait_for(...) using >= 5 s (or mark a deliberate short-timeout test with // INVARIANT: why)"
    )
}

pub fn find_violations(text: &str) -> Vec<Hit> {
    let code = strip_rust(text);
    let raw_lines = py::splitlines(text);
    let mut hits: Vec<Hit> = Vec::new();
    let mut seen: BTreeSet<(usize, &str)> = BTreeSet::new();
    let line_at = |at: usize| py::count_nl(&code, at) + 1;

    for m in py::finds(
        re!(r"(?:(?:std::)?thread::|(?:tokio::)?time::)?\bsleep\s*\("),
        &code,
        0,
    ) {
        let Some(m) = m.get(0) else { continue };
        if re!(r"(?:\bfn\s+|\.)\Z").is_match(tail(&code, m.start(), 12)) {
            continue;
        }
        let line = line_at(m.start());
        if !has_invariant(&raw_lines, &[line]) && seen.insert((line, "sleep")) {
            hits.push((line, "sleep", String::new()));
        }
    }

    let duration =
        re!(r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)");
    for found in py::finds(
        re!(
            r"\b(wait_for|wait_until|poll_until|wait_\w+|poll_\w+|recv_timeout|with_timeout|timeout|settles)\s*\("
        ),
        &code,
        0,
    ) {
        let (Some(m), Some(name)) = (found.get(0), found.get(1)) else {
            continue;
        };
        if re!(r"\bfn\s+\Z").is_match(tail(&code, m.start(), 12)) {
            continue;
        }
        let call_line = line_at(m.start());
        for (index, (start, end)) in call_args(&code, m.end() - 1).into_iter().enumerate() {
            if name.as_str() == "settles" && index != 2 {
                continue;
            }
            let segment = &code[start..end];
            if re!(r"^\s*(?:async\s+)?(?:move\s+)?\|").is_match(segment) {
                continue;
            }
            for dur in py::finds(duration, segment, 0) {
                let (Some(whole), Some(unit), Some(value)) = (dur.get(0), dur.get(1), dur.get(2))
                else {
                    continue;
                };
                if !is_short(unit.as_str(), value.as_str()) {
                    continue;
                }
                let line = line_at(start + whole.start());
                if !has_invariant(&raw_lines, &[line, call_line]) && seen.insert((line, "short")) {
                    hits.push((line, "short", whole.as_str().to_string()));
                }
            }
        }
    }

    for pattern in [
        re!(
            r"\blet\s+(?:mut\s+)?\w+\s*(?::[^=]+)?=\s*(?:std::time::)?Instant::now\(\)\s*\+\s*(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
        ),
        re!(
            r"\blet\s+(?:mut\s+)?\w*(?:deadline|until)\w*\s*(?::[^=]+)?=[^;\n]*\+\s*(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
        ),
        re!(
            r"\bwhile\b[^{;\n]*\.elapsed\(\)\s*<=?\s*(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)"
        ),
    ] {
        for found in py::finds(pattern, &code, 0) {
            let (Some(m), Some(unit), Some(value)) = (found.get(0), found.get(1), found.get(2))
            else {
                continue;
            };
            if !is_short(unit.as_str(), value.as_str()) {
                continue;
            }
            let line = line_at(m.start());
            if !has_invariant(&raw_lines, &[line]) && seen.insert((line, "short")) {
                hits.push((
                    line,
                    "short",
                    format!("Duration::from_{}({})", unit.as_str(), value.as_str()),
                ));
            }
        }
    }
    hits.sort();
    hits
}

fn is_support_helper(root: &str, path: &str) -> bool {
    let rel = path
        .strip_prefix(root)
        .map_or(path, |rest| rest.trim_start_matches('/'));
    rel == "support" || rel.starts_with("support/")
}

fn load_allowlist(path: &Path) -> Result<Vec<(String, usize)>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = py::read_text(path)?;
    let mut allowed = Vec::new();
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let line = line.strip_suffix('\n').unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 2
            || fields[1].is_empty()
            || !fields[1].chars().all(|c| c.is_ascii_digit())
        {
            return Err(format!(
                "{}:{}: expected PATH<TAB>COUNT, found {}",
                path.display(),
                number + 1,
                py::repr(line)
            ));
        }
        allowed.push((
            fields[0].to_string(),
            fields[1].parse().unwrap_or(usize::MAX),
        ));
    }
    Ok(allowed)
}

fn scan(root: &str) -> Result<BTreeMap<String, Vec<Hit>>, String> {
    let mut found = BTreeMap::new();
    walk(root, &mut |directory, name| {
        if !name.ends_with(".rs") {
            return Ok(());
        }
        let path = format!("{directory}/{name}");
        if is_support_helper(root, &path) {
            return Ok(());
        }
        let hits = find_violations(&read_source(&path)?);
        if !hits.is_empty() {
            found.insert(normpath(&path), hits);
        }
        Ok(())
    })?;
    Ok(found)
}

fn tighten(root: &str, allowlist_path: &Path) -> Result<(), String> {
    if !allowlist_path.exists() {
        return Ok(());
    }
    load_allowlist(allowlist_path)?;
    let found = scan(root)?;
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let raw = py::read_text(allowlist_path)?;
    let mut out = String::new();
    for line in py::splitlines(&raw) {
        if line.is_empty() || line.starts_with('#') {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let (raw_path, raw_count) = line.split_once('\t').unwrap_or((line, "0"));
        let norm = normpath(raw_path);
        if !norm.starts_with(&prefix) {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let count = raw_count
            .parse::<usize>()
            .unwrap_or(0)
            .min(found.get(&norm).map_or(0, Vec::len));
        if count > 0 {
            out.push_str(&format!("{raw_path}\t{count}\n"));
        }
    }
    py::write_text(allowlist_path, &out)
}

fn parse_args(args: &[String]) -> Result<(String, String, bool), String> {
    let mut args = args.to_vec();
    let mut allowlist = policy_file("scripts/ratchets/test-deadlines.tsv")
        .to_string_lossy()
        .into_owned();
    if let Some(at) = args.iter().position(|a| a == "--allowlist") {
        if at + 1 >= args.len() {
            return Err(USAGE.to_string());
        }
        allowlist = args[at + 1].clone();
        args.drain(at..at + 2);
    }
    let mut tighten = false;
    if let Some(at) = args.iter().position(|a| a == "--tighten") {
        args.remove(at);
        tighten = true;
    }
    if args.len() != 1 {
        return Err(USAGE.to_string());
    }
    Ok((normpath(&args[0]), allowlist, tighten))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn run(args: &[String]) -> (i32, String, String) {
    let fail = |e: String| (1, String::new(), format!("{e}\n"));
    let (root, allowlist_path, tightening) = match parse_args(args) {
        Ok(parsed) => parsed,
        Err(e) => return fail(e),
    };
    if tightening {
        return match tighten(&root, Path::new(&allowlist_path)) {
            Ok(()) => (0, String::new(), String::new()),
            Err(e) => fail(e),
        };
    }
    let found = match scan(&root) {
        Ok(found) => found,
        Err(e) => return fail(e),
    };
    let listed = match load_allowlist(Path::new(&allowlist_path)) {
        Ok(listed) => listed,
        Err(e) => return fail(e),
    };
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let allowed: BTreeMap<String, usize> = listed
        .into_iter()
        .map(|(path, count)| (normpath(&path), count))
        .filter(|(path, _)| path.starts_with(&prefix))
        .collect();
    let name = basename(&allowlist_path);
    let (mut errors, mut improvements) = (Vec::new(), Vec::new());
    let paths: BTreeSet<&String> = found.keys().chain(allowed.keys()).collect();
    for path in paths {
        let hits = found.get(path).map_or(&[][..], Vec::as_slice);
        let ceiling = allowed.get(path).copied().unwrap_or(0);
        if hits.len() > ceiling {
            if ceiling > 0 {
                errors.push(format!(
                    "{path}: {} test-deadline violation(s), {ceiling} allowed in {name}",
                    hits.len()
                ));
            }
            for (line, kind, detail) in hits {
                errors.push(format_violation(path, *line, kind, detail));
            }
        } else if hits.len() < ceiling {
            improvements.push(format!(
                "{path}: {} test-deadline violation(s), ceiling {ceiling}; run `bash scripts/gate-checks.sh test-deadlines {root} --tighten`",
                hits.len()
            ));
        }
    }
    let mut out: String = improvements
        .iter()
        .map(|line| format!("improved: {line}\n"))
        .collect();
    if !errors.is_empty() {
        let err = errors.iter().map(|line| format!("{line}\n")).collect();
        return (1, out, err);
    }
    let total: usize = found.values().map(Vec::len).sum();
    out.push_str(&format!(
        "test-deadlines: {total} allowlisted violation(s) in {root}, as {name} allows\n"
    ));
    (0, out, String::new())
}

pub fn main(args: &[String]) -> i32 {
    let (code, out, err) = run(args);
    py::emit(&out, &err);
    code
}
