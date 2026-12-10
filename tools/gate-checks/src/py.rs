use regex::Regex;
use std::borrow::Cow;
use std::fmt::Write as _;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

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

const PY_WORD: &str = r"\p{L}\p{N}_";
const DOTTED_I: &str = r"\x{130}\x{131}";

static DISAGREE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\w--[\p{L}\p{N}_]]|[[\p{L}\p{N}]--\w]").unwrap_or_else(|e| panic!("{e}"))
});
static PY_WORD_CHAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").unwrap_or_else(|e| panic!("{e}")));

pub struct Re(Regex);

#[derive(Clone, Copy)]
pub struct M<'h> {
    hay: &'h str,
    start: usize,
    end: usize,
}

impl<'h> M<'h> {
    pub fn start(&self) -> usize {
        self.start
    }

    pub fn end(&self) -> usize {
        self.end
    }

    pub fn range(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }

    pub fn as_str(&self) -> &'h str {
        &self.hay[self.start..self.end]
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

pub struct Caps<'h> {
    hay: &'h str,
    spans: Vec<Option<(usize, usize)>>,
}

impl<'h> Caps<'h> {
    pub fn get(&self, i: usize) -> Option<M<'h>> {
        let (start, end) = (*self.spans.get(i)?)?;
        Some(M {
            hay: self.hay,
            start,
            end,
        })
    }
}

impl std::ops::Index<usize> for Caps<'_> {
    type Output = str;

    fn index(&self, i: usize) -> &str {
        self.get(i)
            .map_or_else(|| panic!("no group {i}"), |m| m.as_str())
    }
}

fn view(hay: &str) -> Cow<'_, str> {
    if hay.is_ascii() || !DISAGREE.is_match(hay) {
        return Cow::Borrowed(hay);
    }
    let mut out = String::with_capacity(hay.len());
    let mut buf = [0u8; 4];
    for c in hay.chars() {
        let text: &str = c.encode_utf8(&mut buf);
        if c.is_ascii() || !DISAGREE.is_match(text) {
            out.push(c);
            continue;
        }
        let word = PY_WORD_CHAR.is_match(text);
        out.push(match (c.len_utf8(), word) {
            (2, false) => '\u{a7}',
            (3, false) => '\u{203b}',
            (_, false) => '\u{10100}',
            (2, true) => '\u{aa}',
            (3, true) => '\u{3041}',
            (_, true) => '\u{10000}',
        });
    }
    Cow::Owned(out)
}

fn caps<'h>(hay: &'h str, c: &regex::Captures) -> Caps<'h> {
    let spans = (0..c.len())
        .map(|i| c.get(i).map(|m| (m.start(), m.end())))
        .collect();
    Caps { hay, spans }
}

impl Re {
    pub fn is_match(&self, hay: &str) -> bool {
        self.0.is_match(&view(hay))
    }

    pub fn find<'h>(&self, hay: &'h str) -> Option<M<'h>> {
        self.find_at(hay, 0)
    }

    pub fn find_at<'h>(&self, hay: &'h str, at: usize) -> Option<M<'h>> {
        let seen = view(hay);
        let m = self.0.find_at(&seen, at)?;
        Some(M {
            hay,
            start: m.start(),
            end: m.end(),
        })
    }

    pub fn split<'h>(&self, hay: &'h str) -> impl Iterator<Item = &'h str> {
        let seen = view(hay);
        let mut pieces = Vec::new();
        let mut last = 0;
        for m in self.0.find_iter(&seen) {
            pieces.push(&hay[last..m.start()]);
            last = m.end();
        }
        pieces.push(&hay[last..]);
        pieces.into_iter()
    }

    pub fn captures<'h>(&self, hay: &'h str) -> Option<Caps<'h>> {
        self.captures_at(hay, 0)
    }

    pub fn captures_at<'h>(&self, hay: &'h str, at: usize) -> Option<Caps<'h>> {
        Some(caps(hay, &self.0.captures_at(&view(hay), at)?))
    }
}

pub fn compile(pattern: &str) -> Re {
    let translated = translate(pattern);
    Re(Regex::new(&translated).unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}")))
}

fn flags_at(rest: &str) -> Option<(usize, bool)> {
    let body = rest.strip_prefix("(?")?;
    let end = body.find([')', ':'])?;
    let flags = &body[..end];
    (!flags.is_empty() && flags.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        .then(|| (end + 2, flags.split('-').next().unwrap_or("").contains('i')))
}

pub fn translate(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.char_indices().peekable();
    let (mut in_class, mut class_start, mut fold, mut class_has_i) = (false, false, false, false);
    while let Some((at, c)) = chars.next() {
        if c == '\\' {
            let next = chars.next().map_or('\\', |n| n.1);
            match (next, in_class) {
                ('s', false) => out.push_str(r"[\s\x1c-\x1f]"),
                ('s', true) => out.push_str(r"\s\x1c-\x1f"),
                ('S', false) => out.push_str(r"[^\s\x1c-\x1f]"),
                ('w', false) => write!(out, "[{PY_WORD}]").unwrap_or(()),
                ('w', true) => out.push_str(PY_WORD),
                ('W', false) => write!(out, "[^{PY_WORD}]").unwrap_or(()),
                ('W', true) => write!(out, "[^{PY_WORD}]").unwrap_or(()),
                ('Z', false) => out.push_str(r"\z"),
                _ => {
                    out.push('\\');
                    out.push(next);
                }
            }
            class_start = false;
            continue;
        }
        if !in_class && let Some((skip, ignore)) = flags_at(&pattern[at..]) {
            fold |= ignore;
            out.push_str(&pattern[at..at + skip]);
            for _ in 1..skip {
                chars.next();
            }
            continue;
        }
        if in_class {
            if c == ']' && !class_start {
                in_class = false;
                if fold && class_has_i {
                    out.push_str(DOTTED_I);
                }
                out.push(c);
                continue;
            }
            if fold && (c == 'i' || c == 'I') {
                class_has_i = true;
            }
            if fold
                && c == '-'
                && !class_start
                && let (Some(lo), Some(&(_, hi))) = (out.chars().last(), chars.peek())
                && hi != ']'
                && ((lo..=hi).contains(&'i') || (lo..=hi).contains(&'I'))
            {
                class_has_i = true;
            }
            if c == '-' && !class_start && chars.peek().is_some_and(|&(_, n)| n == ']') {
                out.push_str(r"\-");
                continue;
            }
            class_start = class_start && c == '^';
        } else if c == '[' {
            in_class = true;
            class_start = true;
            class_has_i = false;
        } else if fold && (c == 'i' || c == 'I') {
            write!(out, "[iI{DOTTED_I}]").unwrap_or(());
            continue;
        }
        out.push(c);
    }
    out
}

pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub fn is_word(c: char) -> bool {
    c == '_' || is_alnum(c)
}

pub fn is_alnum(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    let mut buf = [0u8; 4];
    let text: &str = c.encode_utf8(&mut buf);
    PY_WORD_CHAR.is_match(text) && c != '_'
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

pub fn finds<'h>(re: &Re, hay: &'h str, pos: usize) -> Vec<Caps<'h>> {
    finds_where(re, hay, pos, |_| true)
}

pub fn finds_where<'h>(
    re: &Re,
    hay: &'h str,
    pos: usize,
    keep: impl Fn(&Caps<'h>) -> bool,
) -> Vec<Caps<'h>> {
    let seen = view(hay);
    let mut out = Vec::new();
    let mut at = pos;
    while at <= hay.len() {
        let Some(found) = re.0.captures_at(&seen, at) else {
            break;
        };
        let c = caps(hay, &found);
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
