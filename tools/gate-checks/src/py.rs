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

pub struct Re {
    re: Regex,
    bounded: bool,
}

pub struct Hay<'h> {
    text: &'h str,
    seen: Cow<'h, str>,
}

impl<'h> Hay<'h> {
    pub fn new(text: &'h str) -> Self {
        Hay {
            text,
            seen: view(text),
        }
    }

    pub fn text(&self) -> &'h str {
        self.text
    }

    pub fn slice(&self, range: std::ops::Range<usize>) -> Hay<'_> {
        Hay {
            text: &self.text[range.clone()],
            seen: Cow::Borrowed(&self.seen[range]),
        }
    }
}

#[cfg(test)]
thread_local! {
    static VIEW_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn view_scans() -> usize {
    VIEW_SCANS.with(std::cell::Cell::get)
}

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
    #[cfg(test)]
    VIEW_SCANS.with(|n| n.set(n.get() + 1));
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
    fn seen<'s>(&self, hay: &'s str) -> Cow<'s, str> {
        if self.bounded {
            view(hay)
        } else {
            Cow::Borrowed(hay)
        }
    }

    fn on<'s>(&self, hay: &'s Hay<'_>) -> &'s str {
        if self.bounded { &hay.seen } else { hay.text }
    }

    pub fn is_match(&self, hay: &str) -> bool {
        self.re.is_match(&self.seen(hay))
    }

    pub fn find<'h>(&self, hay: &'h str) -> Option<M<'h>> {
        self.find_at(hay, 0)
    }

    pub fn find_at<'h>(&self, hay: &'h str, at: usize) -> Option<M<'h>> {
        let seen = self.seen(hay);
        let m = self.re.find_at(&seen, at)?;
        Some(M {
            hay,
            start: m.start(),
            end: m.end(),
        })
    }

    pub fn split<'h>(&self, hay: &'h str) -> impl Iterator<Item = &'h str> {
        let seen = self.seen(hay);
        let mut pieces = Vec::new();
        let mut last = 0;
        for m in self.re.find_iter(&seen) {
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
        Some(caps(hay, &self.re.captures_at(&self.seen(hay), at)?))
    }

    pub fn captures_in<'h>(&self, hay: &Hay<'h>, at: usize) -> Option<Caps<'h>> {
        Some(caps(hay.text, &self.re.captures_at(self.on(hay), at)?))
    }
}

pub fn compile(pattern: &str) -> Re {
    let (translated, bounded) =
        translate(pattern).unwrap_or_else(|e| panic!("unsupported pattern {pattern}: {e}"));
    let re = Regex::new(&translated).unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}"));
    Re { re, bounded }
}

fn flags_at(rest: &str) -> Result<Option<(usize, bool)>, String> {
    let Some(body) = rest.strip_prefix("(?") else {
        return Ok(None);
    };
    let Some(end) = body.find([')', ':']) else {
        return Ok(None);
    };
    let flags = &body[..end];
    if flags.is_empty() || !flags.chars().all(|c| c.is_ascii_alphabetic() || c == '-') {
        return Ok(None);
    }
    let ignore = flags.contains('i');
    if flags.contains('-') {
        return Err(format!("flag removal (?{flags}) is not supported"));
    }
    if ignore && body[end..].starts_with(':') {
        return Err(format!("scoped (?{flags}:...) is not supported"));
    }
    Ok(Some((end + 2, ignore)))
}

pub fn translate(pattern: &str) -> Result<(String, bool), String> {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.char_indices().peekable();
    let (mut in_class, mut class_start, mut fold, mut class_has_i) = (false, false, false, false);
    let mut bounded = false;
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
                ('S' | 'b' | 'B', true) => return Err(format!(r"\{next} inside a class")),
                ('p' | 'P', _) if fold => return Err(format!(r"\{next}{{...}} under (?i)")),
                ('b' | 'B', false) => {
                    bounded = true;
                    out.push('\\');
                    out.push(next);
                }
                _ => {
                    out.push('\\');
                    out.push(next);
                }
            }
            class_start = false;
            continue;
        }
        if !in_class && let Some((skip, ignore)) = flags_at(&pattern[at..])? {
            fold |= ignore;
            out.push_str(&pattern[at..at + skip]);
            for _ in 1..skip {
                chars.next();
            }
            continue;
        }
        if !in_class && fold && c == '(' {
            let rest = &pattern[at..];
            if rest.starts_with("(?P<")
                || (rest.starts_with("(?<")
                    && !rest.starts_with("(?<=")
                    && !rest.starts_with("(?<!"))
            {
                return Err("a named group under (?i)".to_string());
            }
        }
        if in_class {
            let pair = chars.peek().map(|&(_, n)| n);
            if c == '[' {
                return Err("an unescaped [ inside a class".to_string());
            }
            if matches!(c, '-' | '&' | '~') && pair == Some(c) {
                return Err(format!("{c}{c} inside a class"));
            }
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
    Ok((out, bounded))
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
    let seen = re.seen(hay);
    finds_on(re, hay, &seen, pos, keep)
}

pub fn finds_in<'h>(
    re: &Re,
    hay: &Hay<'h>,
    pos: usize,
    keep: impl Fn(&Caps<'h>) -> bool,
) -> Vec<Caps<'h>> {
    finds_on(re, hay.text, re.on(hay), pos, keep)
}

fn finds_on<'h>(
    re: &Re,
    hay: &'h str,
    seen: &str,
    pos: usize,
    keep: impl Fn(&Caps<'h>) -> bool,
) -> Vec<Caps<'h>> {
    let mut out = Vec::new();
    let mut at = pos;
    while at <= hay.len() {
        let Some(found) = re.re.captures_at(seen, at) else {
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

#[cfg(test)]
pub fn scans_grow(run: impl Fn(usize) -> usize) -> (usize, usize) {
    let count = |n: usize| {
        let before = view_scans();
        assert!(
            run(n) >= n,
            "the fixture with {n} items found fewer than {n}"
        );
        view_scans() - before
    };
    (count(4), count(64))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCES: &[&str] = &[
        include_str!("content.rs"),
        include_str!("lex.rs"),
        include_str!("paths.rs"),
        include_str!("pylex.rs"),
        include_str!("ratchets.rs"),
        include_str!("source.rs"),
        include_str!("tables.rs"),
        include_str!("ws.rs"),
        include_str!("rules/comments.rs"),
        include_str!("rules/common.rs"),
        include_str!("rules/exec_modes.rs"),
        include_str!("rules/registries.rs"),
        include_str!("rules/restricted.rs"),
        include_str!("rules/simple.rs"),
        include_str!("rules/stderr_json.rs"),
        include_str!("rules/suppressions.rs"),
    ];

    fn literal(src: &str) -> Option<String> {
        let rest = src.strip_prefix('r')?;
        let hashes = rest.len() - rest.trim_start_matches('#').len();
        let body = rest[hashes..].strip_prefix('"')?;
        let close = format!("\"{}", "#".repeat(hashes));
        Some(body[..body.find(&close)?].to_string())
    }

    fn constant(file: &str, name: &str) -> Option<String> {
        let decl = format!("const {name}: &str = ");
        literal(&file[file.find(&decl)? + decl.len()..])
    }

    fn fill(file: &str, template: &str) -> String {
        let (mut out, mut rest) = (String::new(), template);
        while let Some(i) = rest.find(['{', '}']) {
            out.push_str(&rest[..i]);
            let tail = &rest[i..];
            if tail.starts_with("{{") || tail.starts_with("}}") {
                out.push_str(&tail[..1]);
                rest = &tail[2..];
            } else if let (true, Some(e)) = (tail.starts_with('{'), tail.find('}')) {
                out.push_str(&constant(file, &tail[1..e]).unwrap_or_else(|| "abc".to_string()));
                rest = &tail[e + 1..];
            } else {
                out.push_str(&tail[..1]);
                rest = &tail[1..];
            }
        }
        out + rest
    }

    fn patterns() -> Vec<String> {
        let mut out = Vec::new();
        for file in SOURCES {
            for site in ["re!(", "re_at!(", "py::compile("] {
                for (at, _) in file.match_indices(site) {
                    let mut rest = file[at + site.len()..].trim_start();
                    let formatted = rest.starts_with("&format!(");
                    if formatted {
                        rest = rest["&format!(".len()..].trim_start();
                    }
                    let pattern = match literal(rest) {
                        Some(text) if formatted => fill(file, &text),
                        Some(text) => text,
                        None => {
                            let name: String = rest
                                .chars()
                                .take_while(|c| c.is_ascii_uppercase() || *c == '_')
                                .collect();
                            constant(file, &name).unwrap_or_else(|| {
                                panic!("unparsed site {site}{}", &rest[..rest.len().min(40)])
                            })
                        }
                    };
                    out.push(if site == "re_at!(" {
                        format!("^(?:{pattern})")
                    } else {
                        pattern
                    });
                }
            }
        }
        out
    }

    #[test]
    fn every_pattern_in_the_tool_translates_and_compiles() {
        let all = patterns();
        assert_eq!(all.len(), 109, "{all:#?}");
        for pattern in &all {
            translate(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}"));
            compile(pattern);
        }
    }

    #[test]
    fn syntax_the_translation_does_not_model_is_refused() {
        for pattern in [
            r"(?-i)a",
            r"(?i:a)b",
            r"(?i)\p{L}",
            r"(?i)a\P{Lu}",
            r"(?i)(?P<n>a)",
            r"(?i)(?<n>a)",
            r"[\S]",
            r"[\b]",
            r"x[\B]",
            r"[a--b]",
            r"[a&&b]",
            r"[a~~b]",
            r"[[a]]",
            r"[a[b]",
        ] {
            assert!(translate(pattern).is_err(), "{pattern}");
        }
        for pattern in [
            r"(?i)(?<=a)b",
            r"(?i)(?<!a)b",
            r"(?:a)",
            r"(?ms)^a.",
            r"[a-]",
            r"[-a]",
            r"[]a]",
            r"\p{L}",
            r"(?P<n>a)",
            r"[\s\w\W]",
            r"\[\]",
        ] {
            assert!(translate(pattern).is_ok(), "{pattern}");
        }
    }

    #[test]
    fn only_patterns_with_a_word_boundary_view_the_haystack() {
        let text = "e\u{301} x\u{b2} word";
        let before = view_scans();
        compile(r"\w+").find(text);
        compile(r"(?i)X").is_match(text);
        assert_eq!(view_scans(), before);
        compile(r"\bword\b").find(text);
        assert_eq!(view_scans(), before + 1);
    }

    #[test]
    fn a_hay_views_once_however_many_searches_and_slices_use_it() {
        let text = "e\u{301}x word ".repeat(200);
        let hay = Hay::new(&text);
        let before = view_scans();
        let re = compile(r"\bword\b");
        assert_eq!(finds_in(&re, &hay, 0, |_| true).len(), 200);
        for end in (0..text.len()).step_by(97) {
            if text.is_char_boundary(end) {
                finds_in(&re, &hay.slice(0..end), 0, |_| true);
            }
        }
        assert!(re.captures_in(&hay, 5).is_some());
        assert_eq!(view_scans(), before);
    }
}
