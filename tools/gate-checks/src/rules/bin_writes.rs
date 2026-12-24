use crate::lex::{self, strip};
use crate::py::{self, read_text};
use crate::re;
use crate::ws::walk;
use std::path::Path;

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

pub(super) fn without_comments(raw: &str) -> String {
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

fn scan_writes(raw: &str) -> Vec<(usize, String)> {
    let no_comments = without_comments(raw);
    let code = strip(raw, lex::PLAIN);
    let b = code.as_bytes();
    let starts = line_starts(&code);
    let mut hits = Vec::new();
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
            let hay = &code[..p_close.min(code.len())];
            if exec_mode().find_at(hay, pend.min(hay.len())).is_some() {
                let target = no_comments.get(pend..p_arg1_end).unwrap_or("");
                if pm.get(1).is_some() || norm_target(arg1) == norm_target(target) {
                    perm_hit = true;
                    break;
                }
            }
        }
        if perm_hit || re!(r#""[^"]*(?:bin/|tools/)"#).is_match(arg1) {
            hits.push((line, call));
        }
    }
    hits
}

pub fn check(root: &str) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    let skip = |rel: &str, name: &str| rel == "tests" && (name == "support" || name == "fixtures");
    walk(Path::new(root), "tests", &skip, &mut files);
    let mut refused = Vec::new();
    for path in files.iter().filter(|path| path.ends_with(".rs")) {
        for (line, call) in scan_writes(&read_text(&py::join(root, path))?) {
            refused.push(format!(
                "{path}:{line}: writes a fixture executable with {call}, which follows a symlink to the real tool; use support::write_executable(path, body)"
            ));
        }
    }
    Ok(refused)
}
