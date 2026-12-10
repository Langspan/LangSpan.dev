use regex::{Captures, Regex};
use std::fmt::Write as _;
use std::io;
use std::path::Path;

#[macro_export]
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::py::compile($p));
        &*R
    }};
}

#[macro_export]
macro_rules! re_at {
    ($p:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::py::compile(&format!("^(?:{})", $p)));
        &*R
    }};
}

pub fn compile(pattern: &str) -> Regex {
    Regex::new(&translate(pattern)).unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}"))
}

fn translate(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    let mut class_start = false;
    while let Some(c) = chars.next() {
        if c == '\\' {
            let next = chars.next().unwrap_or('\\');
            match (next, in_class) {
                ('s', false) => out.push_str(r"[\s\x1c-\x1f]"),
                ('s', true) => out.push_str(r"\s\x1c-\x1f"),
                ('S', false) => out.push_str(r"[^\s\x1c-\x1f]"),
                ('Z', false) => out.push_str(r"\z"),
                _ => {
                    out.push('\\');
                    out.push(next);
                }
            }
            class_start = false;
            continue;
        }
        if in_class {
            if c == ']' && !class_start {
                in_class = false;
            }
            class_start = class_start && c == '^';
        } else if c == '[' {
            in_class = true;
            class_start = true;
        }
        out.push(c);
    }
    out
}

pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn strip_end(s: &str) -> &str {
    s.trim_end_matches(is_space)
}

pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

pub fn words(s: &str) -> Vec<&str> {
    s.split(is_space).filter(|w| !w.is_empty()).collect()
}

pub fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        let breaks = matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !breaks {
            continue;
        }
        out.push(&s[start..i]);
        start = i + c.len_utf8();
        if c == '\r' && iter.peek().map(|p| p.1) == Some('\n') {
            iter.next();
            start += 1;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

pub fn char_before(s: &str, at: usize) -> Option<char> {
    s.get(..at)?.chars().next_back()
}

pub fn count_nl(s: &str, end: usize) -> usize {
    let end = end.min(s.len());
    s.as_bytes()[..end].iter().filter(|&&b| b == b'\n').count()
}

pub fn find_from(s: &str, needle: &str, from: usize) -> Option<usize> {
    s.get(from..)?.find(needle).map(|i| i + from)
}

pub fn finds<'h>(re: &Regex, hay: &'h str, pos: usize) -> Vec<Captures<'h>> {
    finds_where(re, hay, pos, |_| true)
}

pub fn finds_where<'h>(
    re: &Regex,
    hay: &'h str,
    pos: usize,
    keep: impl Fn(&Captures<'h>) -> bool,
) -> Vec<Captures<'h>> {
    let mut out = Vec::new();
    let mut at = pos;
    while at <= hay.len() {
        let Some(c) = re.captures_at(hay, at) else {
            break;
        };
        let m = c.get(0).map_or(at..at, |m| m.range());
        if !keep(&c) {
            at = next_char(hay, m.start);
            continue;
        }
        at = if m.is_empty() {
            next_char(hay, m.end)
        } else {
            m.end
        };
        out.push(c);
    }
    out
}

pub fn next_char(s: &str, at: usize) -> usize {
    at + s
        .get(at..)
        .and_then(|r| r.chars().next())
        .map_or(1, char::len_utf8)
}

pub fn emit(out: &str, err: &str) {
    use std::io::{IsTerminal, Write};
    let (mut stdout, mut stderr) = (io::stdout().lock(), io::stderr().lock());
    if stdout.is_terminal() {
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
        let _ = stderr.write_all(err.as_bytes());
    } else {
        let _ = stderr.write_all(err.as_bytes());
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
    }
}

pub fn repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if (0x80..0xa0).contains(&(c as u32)) || c == '\u{ad}' => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

pub fn os_error(e: &io::Error, path: &Path) -> String {
    let text = e.to_string();
    let strerror = text
        .rsplit_once(" (os error")
        .map_or(text.as_str(), |p| p.0);
    let name = repr(&path.to_string_lossy());
    match e.raw_os_error() {
        Some(code) => format!("[Errno {code}] {strerror}: {name}"),
        None => format!("{strerror}: {name}"),
    }
}

pub fn decode_error(bytes: &[u8], e: &std::str::Utf8Error) -> String {
    let start = e.valid_up_to();
    let (end, reason) = match e.error_len() {
        None => (bytes.len(), "unexpected end of data"),
        Some(1) if !matches!(bytes[start], 0xc2..=0xf4) => (start + 1, "invalid start byte"),
        Some(n) => (start + n, "invalid continuation byte"),
    };
    if end - start == 1 {
        format!(
            "'utf-8' codec can't decode byte 0x{:02x} in position {start}: {reason}",
            bytes[start]
        )
    } else {
        format!(
            "'utf-8' codec can't decode bytes in position {start}-{}: {reason}",
            end - 1
        )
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
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => return Err(decode_error(e.as_bytes(), &e.utf8_error())),
    };
    Ok(universal_newlines(text))
}

pub fn read_lossy(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| os_error(&e, path))?;
    Ok(universal_newlines(
        String::from_utf8_lossy(&bytes).into_owned(),
    ))
}

pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| os_error(&e, path))
}

pub fn join(root: &str, rel: &str) -> std::path::PathBuf {
    Path::new(root).join(rel)
}
