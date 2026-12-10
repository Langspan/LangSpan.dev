use super::common::{Outcome, tighten_two_col};
use crate::lex::{self, strip};
use crate::py::{self, read_text};
use crate::re;
use crate::tables::load_crate_rows;
use crate::ws::walk;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const TEST_BIN_WRITES: &str = "scripts/ratchets/test-bin-writes.tsv";
pub const TEST_EXEC_MODES: &str = "scripts/ratchets/test-exec-modes.tsv";

fn call_span(code: &[u8], open: usize) -> (usize, usize) {
    let (mut depth, mut first_comma) = (0i64, None);
    for (j, &c) in code.iter().enumerate().skip(open) {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return (first_comma.unwrap_or(j), j);
                }
            }
            b',' if depth == 1 && first_comma.is_none() => first_comma = Some(j),
            _ => {}
        }
    }
    (code.len(), code.len())
}

fn norm_target(expr: &str) -> String {
    let mut expr = py::words(expr).join(" ");
    while let Some(rest) = expr.strip_prefix('&') {
        let mut rest = py::lstrip(rest).to_string();
        if let Some(r) = rest.strip_prefix("mut ") {
            rest = py::lstrip(r).to_string();
        }
        expr = rest;
    }
    expr
}

fn without_comments(raw: &str) -> String {
    let marked = strip(raw, lex::MARK);
    let bytes: Vec<u8> = raw
        .bytes()
        .zip(marked.bytes())
        .map(|(c, m)| if m == lex::COMMENT_MARK { b' ' } else { c })
        .collect();
    String::from_utf8(bytes).unwrap_or_default()
}

fn line_starts(code: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for line in code.split('\n') {
        starts.push(starts[starts.len() - 1] + line.len() + 1);
    }
    starts
}

fn bisect(starts: &[usize], at: usize) -> usize {
    starts.partition_point(|&s| s <= at)
}

fn set_perm() -> &'static crate::py::Re {
    re!(r"(\.)?\s*(?:\w+\s*::\s*)*set_permissions\s*\(")
}

fn exec_mode() -> &'static crate::py::Re {
    re!(r"\b0o7[0-7]{2}\b")
}

type Hits = Vec<(usize, String)>;

fn scan_writes(raw: &str) -> (Hits, Hits) {
    let no_comments = without_comments(raw);
    let code = strip(raw, lex::PLAIN);
    let b = code.as_bytes();
    let starts = line_starts(&code);
    let (mut hard, mut bins) = (Vec::new(), Vec::new());
    let viewed = py::Hay::new(&code);
    for m in py::finds(
        re!(r"\b(fs\s*::\s*write|File\s*::\s*create)\s*\("),
        &code,
        0,
    ) {
        let whole = m.get(0).map_or(0..0, |x| x.range());
        let call: String = m[1].chars().filter(|c| !py::is_space(*c)).collect();
        let line = bisect(&starts, whole.start);
        let (arg1_end, close) = call_span(b, whole.end - 1);
        let arg1 = no_comments.get(whole.end..arg1_end).unwrap_or("");
        let end_line = bisect(&starts, close) - 1;
        let window_end = starts[(end_line + 4).min(starts.len() - 1)];
        let window = code.get(..window_end).unwrap_or(&code);
        let mut perm_hit = false;
        for pm in py::finds(set_perm(), window, (close + 1).min(window.len())) {
            let pend = pm.get(0).map_or(0, |x| x.end());
            let (p_arg1_end, p_close) = call_span(b, pend - 1);
            let hay = viewed.slice(0..p_close.min(code.len()));
            let has_mode =
                !py::finds_in(exec_mode(), &hay, pend.min(hay.text().len()), |_| true).is_empty();
            if has_mode {
                let target = no_comments.get(pend..p_arg1_end).unwrap_or("");
                if pm.get(1).is_some() || norm_target(arg1) == norm_target(target) {
                    perm_hit = true;
                    break;
                }
            }
        }
        if perm_hit {
            hard.push((line, call));
        } else if re!(r#""[^"]*(?:bin/|tools/)"#).is_match(arg1) {
            bins.push((line, call));
        }
    }
    (hard, bins)
}

fn chmod_hits(text: &str) -> Vec<usize> {
    let chmod = re!(r"\bchmod\s+(?:-\w+\s+)*(?:[ugoa]*\+[rwst]*x|0?7([0-7]{2})\b)");
    py::finds_where(chmod, text, 0, |c| {
        c.get(1).is_none_or(|d| d.as_str() != "00")
    })
    .iter()
    .map(|m| m.get(0).map_or(0, |x| x.start()))
    .collect()
}

fn scan_exec_modes(raw: &str) -> Vec<usize> {
    let code = strip(raw, lex::PLAIN);
    let no_comments = without_comments(raw);
    let b = code.as_bytes();
    let starts = line_starts(&code);
    let mut lines = Vec::new();
    for call in [set_perm(), re!(r"\.\s*mode\s*\(")] {
        for m in py::finds(call, &code, 0) {
            let end = m.get(0).map_or(0, |x| x.end());
            let close = call_span(b, end - 1).1;
            let hay = code.get(..close).unwrap_or(&code);
            if py::finds(exec_mode(), hay, end.min(hay.len()))
                .iter()
                .any(|e| &e[0] != "0o700")
            {
                lines.push(bisect(&starts, end));
            }
        }
    }
    lines.extend(
        chmod_hits(&no_comments)
            .into_iter()
            .map(|at| bisect(&starts, at)),
    );
    lines.sort_unstable();
    lines
}

fn test_files(root: &str) -> Vec<String> {
    let mut out = Vec::new();
    let skip = |rel: &str, name: &str| rel == "tests" && (name == "support" || name == "fixtures");
    walk(Path::new(root), "tests", &skip, &mut out);
    out.retain(|p| p.ends_with(".rs"));
    out
}

fn has_tests(root: &str) -> bool {
    py::join(root, "tests").is_dir()
}

fn exec_mode_scan(root: &str) -> Result<BTreeMap<String, Vec<usize>>, String> {
    let mut found = BTreeMap::new();
    for path in test_files(root) {
        let lines = scan_exec_modes(&read_text(&py::join(root, &path))?);
        if !lines.is_empty() {
            found.insert(path, lines);
        }
    }
    Ok(found)
}

type WriteScan = (Vec<(String, usize, String)>, BTreeMap<String, Hits>);

fn write_scan(root: &str) -> Result<WriteScan, String> {
    let (mut hard_all, mut bins_all) = (Vec::new(), BTreeMap::new());
    for path in test_files(root) {
        let (hard, bins) = scan_writes(&read_text(&py::join(root, &path))?);
        hard_all.extend(hard.into_iter().map(|(l, c)| (path.clone(), l, c)));
        if !bins.is_empty() {
            bins_all.insert(path, bins);
        }
    }
    Ok((hard_all, bins_all))
}

fn write_failure(path: &str, line: usize, call: &str) -> String {
    format!(
        "{path}:{line}: writes a fixture executable with {call}, which follows a symlink to the real tool; use support::write_executable(path, body)"
    )
}

fn writes_check(root: &str) -> Outcome {
    if !has_tests(root) {
        return Ok((Vec::new(), Vec::new()));
    }
    let allowed = load_crate_rows(root, TEST_BIN_WRITES)?;
    let (hard, bins) = write_scan(root)?;
    let mut failures: Vec<String> = hard
        .iter()
        .map(|(p, l, c)| write_failure(p, *l, c))
        .collect();
    let mut improvements = Vec::new();
    let keys: BTreeSet<&String> = bins.keys().chain(allowed.keys()).collect();
    for path in keys {
        let hits = bins.get(path).map_or(&[][..], Vec::as_slice);
        let cap = allowed.get(path).copied().unwrap_or(0);
        if hits.len() as i64 > cap {
            failures.extend(hits.iter().map(|(l, c)| write_failure(path, *l, c)));
        } else if (hits.len() as i64) < cap {
            improvements.push(format!(
                "{TEST_BIN_WRITES}: {path} has {} bin/ writes, allowlist {cap}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {TEST_BIN_WRITES}`",
                hits.len()
            ));
        }
    }
    Ok((failures, improvements))
}

fn modes_check(root: &str) -> Outcome {
    if !has_tests(root) {
        return Ok((Vec::new(), Vec::new()));
    }
    let allowed = load_crate_rows(root, TEST_EXEC_MODES)?;
    let found = exec_mode_scan(root)?;
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    let keys: BTreeSet<&String> = found.keys().chain(allowed.keys()).collect();
    for path in keys {
        let lines = found.get(path).map_or(&[][..], Vec::as_slice);
        let cap = allowed.get(path).copied().unwrap_or(0);
        let n = lines.len();
        if n as i64 > cap {
            failures.extend(lines.iter().map(|line| {
                format!(
                    "{path}:{line}: makes a file executable by hand ({n} in this file, allowlist {cap}); use support::write_prewarmed_executable(path, body), which pre-warms the stub so a timed call never waits for macOS's first-run scan (#1377)"
                )
            }));
        } else if (n as i64) < cap {
            improvements.push(format!(
                "{TEST_EXEC_MODES}: {path} has {n} hand-made executables, allowlist {cap}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {TEST_EXEC_MODES}`"
            ));
        }
    }
    Ok((failures, improvements))
}

pub fn check(root: &str) -> Outcome {
    let (mut failures, mut improvements) = writes_check(root)?;
    let (f, i) = modes_check(root)?;
    failures.extend(f);
    improvements.extend(i);
    Ok((failures, improvements))
}

pub fn tighten_exec_modes(root: &str) -> Result<(), String> {
    let counts = exec_mode_scan(root)?
        .into_iter()
        .map(|(p, l)| (p, l.len()))
        .collect();
    tighten_two_col(root, TEST_EXEC_MODES, &counts)
}

pub fn tighten_bin_writes(root: &str) -> Result<(), String> {
    let counts = write_scan(root)?
        .1
        .into_iter()
        .map(|(p, h)| (p, h.len()))
        .collect();
    tighten_two_col(root, TEST_BIN_WRITES, &counts)
}

#[cfg(test)]
mod tests {
    #[test]
    fn write_scans_view_each_file_a_fixed_number_of_times() {
        let (few, many) = crate::py::scans_grow(|n| {
            let src = "fn t() {\n    let p = \"bin/e\u{301}\";\n    fs::write(&p, \"x\").unwrap();\n    fs::set_permissions(&p, Permissions::from_mode(0o755)).unwrap();\n}\n".repeat(n);
            let (hard, bins) = super::scan_writes(&src);
            hard.len() + bins.len()
        });
        assert_eq!(few, many);
    }
}
