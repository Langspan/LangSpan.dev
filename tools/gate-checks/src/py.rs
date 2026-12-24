use std::io::Write as _;
use std::path::{Path, PathBuf};

pub use regex::{Captures as Caps, Regex as Re};

#[macro_export]
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::LazyLock<$crate::py::Re> =
            std::sync::LazyLock::new(|| $crate::py::compile($p));
        &*R
    }};
}

#[macro_export]
macro_rules! re_at {
    ($p:expr) => {{
        static R: std::sync::LazyLock<$crate::py::Re> =
            std::sync::LazyLock::new(|| $crate::py::compile(&format!("^(?:{})", $p)));
        &*R
    }};
}

pub fn compile(pattern: &str) -> Re {
    Re::new(pattern).unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}"))
}

pub fn translate(pattern: &str) -> Result<(String, bool), String> {
    Ok((pattern.to_string(), false))
}

pub fn finds<'h>(re: &Re, hay: &'h str, pos: usize) -> Vec<Caps<'h>> {
    finds_where(re, hay, pos, |_| true)
}

pub fn finds_where<'h>(
    re: &Re,
    hay: &'h str,
    pos: usize,
    keep: impl Fn(&Caps<'h>) -> bool,
) -> Vec<Caps<'h>> {
    let mut out = Vec::new();
    let mut at = pos;
    while at <= hay.len()
        && let Some(found) = re.captures_at(hay, at)
    {
        let whole = found.get_match().range();
        if !keep(&found) {
            at = next_char(hay, whole.start);
            continue;
        }
        at = if whole.is_empty() {
            next_char(hay, whole.end)
        } else {
            whole.end
        };
        out.push(found);
    }
    out
}

pub fn next_char(s: &str, at: usize) -> usize {
    at + s[at..].chars().next().map_or(1, char::len_utf8)
}

pub fn char_before(s: &str, at: usize) -> Option<char> {
    s.get(..at)?.chars().next_back()
}

pub fn find_from(s: &str, needle: &str, from: usize) -> Option<usize> {
    s.get(from..)?.find(needle).map(|i| i + from)
}

pub fn count_nl(s: &str, end: usize) -> usize {
    let end = end.min(s.len());
    s.as_bytes()[..end].iter().filter(|&&b| b == b'\n').count()
}

pub fn is_space(c: char) -> bool {
    c.is_whitespace()
}

pub fn is_word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

pub fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

pub fn strip(s: &str) -> &str {
    s.trim()
}

pub fn strip_end(s: &str) -> &str {
    s.trim_end()
}

pub fn lstrip(s: &str) -> &str {
    s.trim_start()
}

pub fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

pub fn splitlines(s: &str) -> Vec<&str> {
    let ends = re!(r"\r\n|[\n\r\x0b\x0c\x1c-\x1e\x{85}\x{2028}\x{2029}]");
    let mut lines: Vec<&str> = ends.split(s).collect();
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}

pub fn repr(s: &str) -> String {
    let quoted = format!("{s:?}");
    if s.contains('\'') && !s.contains('"') {
        return quoted;
    }
    let body = &quoted[1..quoted.len() - 1];
    format!("'{}'", body.replace("\\\"", "\"").replace('\'', "\\'"))
}

pub fn emit(out: &str, err: &str) {
    let _ = std::io::stderr().write_all(err.as_bytes());
    let _ = std::io::stdout().write_all(out.as_bytes());
}

pub fn os_error(e: &std::io::Error, path: &Path) -> String {
    let text = e.to_string();
    let reason = text.split(" (os error").next().unwrap_or(&text);
    let name = repr(&path.to_string_lossy());
    match e.raw_os_error() {
        Some(code) => format!("[Errno {code}] {reason}: {name}"),
        None => format!("{reason}: {name}"),
    }
}

pub fn universal_newlines(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| os_error(&e, path))?;
    String::from_utf8(bytes)
        .map(universal_newlines)
        .map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| os_error(&e, path))
}

pub fn join(root: &str, rel: &str) -> PathBuf {
    Path::new(root).join(rel)
}
