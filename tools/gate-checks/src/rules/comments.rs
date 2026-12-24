use super::common::{Outcome, git, land_target, new_sites_with_base};
use crate::lex::{self, block_comment_end, strip};
use crate::py::{self, char_before, is_space, read_text, write_text};
use crate::tables::load_crate_rows;
use crate::{re, re_at};
use std::collections::BTreeMap;

pub const COMMENTS: &str = "scripts/ratchets/comments.tsv";
pub const KEYS: [&str; 8] = ["rs", "rs-doc", "js", "mjs", "ts", "py", "sh", "html"];
const UNCOUNTED: [&str; 4] = ["fixtures", "corpus", "vendor", "node_modules"];
const FIX: &str = "LangSpan blocks comments (ADR 0064): say it in code instead: a clearer name, a type that makes the wrong state unrepresentable, a test that pins the behavior, or a check whose failure says what to do. Allowed: // SAFETY:, // layer: markers, license headers and tool directives with a reason.";
const AFTER_MARK: &str = "(,=:[!&|?{};+-*%<>~^";
const AFTER_WORD: [&str; 11] = [
    "return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "yield", "await",
];

pub(crate) type Spans = Vec<(usize, usize)>;

pub fn extension(path: &str) -> &str {
    let base = path.rsplit('/').next().unwrap_or(path);
    let Some(dot) = base.rfind('.') else {
        return "";
    };
    if base[..dot].bytes().any(|c| c != b'.') {
        &base[dot..]
    } else {
        ""
    }
}

pub fn kind_of(ext: &str) -> Option<&'static str> {
    Some(match ext {
        ".rs" => "rs",
        ".js" | ".cjs" => "js",
        ".mjs" => "mjs",
        ".ts" | ".tsx" => "ts",
        ".py" => "py",
        ".sh" => "sh",
        ".html" => "html",
        _ => return None,
    })
}

fn line_end(src: &str, i: usize) -> usize {
    py::find_from(src, "\n", i).unwrap_or(src.len())
}

pub(crate) fn rust_comments(src: &str) -> Spans {
    let marked = strip(src, lex::MARK);
    let mb = marked.as_bytes();
    let (mut spans, mut i) = (Vec::new(), 0);
    while let Some(p) = mb[i.min(mb.len())..]
        .iter()
        .position(|&c| c == lex::COMMENT_MARK)
    {
        let at = i + p;
        let j = if src[at..].starts_with("/*") {
            block_comment_end(src.as_bytes(), at)
        } else {
            line_end(src, at)
        };
        spans.push((at, j));
        i = j;
    }
    spans
}

fn starts_regex(src: &str, i: usize) -> bool {
    let mut k = i;
    while let Some(c) = char_before(src, k).filter(|c| is_space(*c)) {
        k -= c.len_utf8();
    }
    let Some(prev) = char_before(src, k) else {
        return true;
    };
    if AFTER_MARK.contains(prev) {
        return true;
    }
    let mut start = k;
    while let Some(c) =
        char_before(src, start).filter(|c| py::is_alnum(*c) || *c == '_' || *c == '$')
    {
        start -= c.len_utf8();
    }
    AFTER_WORD.contains(&&src[start..k])
}

fn regex_end(src: &[u8], i: usize) -> usize {
    let (mut j, mut in_class) = (i + 1, false);
    while j < src.len() && src[j] != b'\n' {
        match src[j] {
            b'\\' => j += 1,
            b'[' | b']' => in_class = src[j] == b'[',
            b'/' if !in_class => return j + 1,
            _ => {}
        }
        j += 1;
    }
    i + 1
}

fn js_comments(src: &str) -> Spans {
    let b = src.as_bytes();
    let (mut spans, mut i, n) = (Vec::new(), 0, b.len());
    while i < n {
        let c = b[i];
        if c == b'\\' {
            i += 2;
        } else if b[i..].starts_with(b"//") {
            let end = line_end(src, i);
            spans.push((i, end));
            i = end;
        } else if b[i..].starts_with(b"/*") {
            let end = py::find_from(src, "*/", i + 2).map_or(n, |j| j + 2);
            spans.push((i, end));
            i = end;
        } else if matches!(c, b'\'' | b'"' | b'`') {
            let mut j = i + 1;
            while j < n && b[j] != c {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            i = j + 1;
        } else if c == b'/' && starts_regex(src, i) {
            i = regex_end(b, i);
        } else {
            i += 1;
        }
    }
    spans
}

fn py_comments(src: &str) -> Spans {
    let b = src.as_bytes();
    let (mut spans, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let c = b[i];
        if c == b'#' {
            let end = line_end(src, i);
            spans.push((i, end));
            i = end;
        } else if matches!(c, b'\'' | b'"') {
            let long = b[i..].starts_with(&[c; 3]);
            let close = if long { &[c; 3][..] } else { &[c][..] };
            i += close.len();
            while i < b.len() && !b[i..].starts_with(close) && (long || b[i] != b'\n') {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += close.len();
        } else {
            i += 1;
        }
    }
    spans
}

fn html_comments(src: &str) -> Spans {
    let script = re!(r"(?is)<script(?:[\s/][^>]*)?>(.*?)(?:</script\s*>|\Z)");
    let mut out = Vec::new();
    for m in py::finds(script, src, 0) {
        let Some(body) = m.get(1) else {
            continue;
        };
        out.extend(
            js_comments(body.as_str())
                .into_iter()
                .map(|(a, z)| (body.start() + a, body.start() + z)),
        );
    }
    out
}

fn heredoc(src: &str, i: usize) -> Option<(bool, String, usize)> {
    if char_before(src, i) == Some('<') || src.as_bytes().get(i + 2) == Some(&b'<') {
        return None;
    }
    let m = re_at!(r#"<<(-?)\s*(['"]?)([A-Za-z_]\w*)"#).captures(&src[i..])?;
    let mut end = i + m.get(0).map_or(0, |x| x.end());
    let quote = &m[2];
    if !quote.is_empty() {
        if !src[end..].starts_with(quote) {
            return None;
        }
        end += 1;
    }
    Some((&m[1] == "-", m[3].to_string(), end))
}

fn sh_comments(src: &str) -> Spans {
    let b = src.as_bytes();
    let (mut spans, mut heredocs, mut i, n): (Spans, Vec<(bool, String)>, usize, usize) =
        (Vec::new(), Vec::new(), 0, b.len());
    while i < n {
        let c = b[i];
        if c == b'\n' && !heredocs.is_empty() {
            i += 1;
            for (tabs, word) in heredocs.drain(..) {
                while i < n {
                    let j = line_end(src, i);
                    let line = &src[i..j];
                    i = j + 1;
                    let body = if tabs {
                        line.trim_start_matches('\t')
                    } else {
                        line
                    };
                    if body == word {
                        break;
                    }
                }
            }
        } else if c == b'\\' {
            i += 2;
        } else if c == b'\'' {
            i = py::find_from(src, "'", i + 1).map_or(n, |j| j + 1);
        } else if c == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            i = j + 1;
        } else if c == b'#' && (i == 0 || b" \t\n;|&()".contains(&b[i - 1])) {
            let end = line_end(src, i);
            spans.push((i, end));
            i = end;
        } else if let Some((tabs, word, end)) = heredoc(src, i).filter(|_| c == b'<') {
            heredocs.push((tabs, word));
            i = end;
        } else {
            i += 1;
        }
    }
    spans
}

fn rust_kind(text: &str) -> &'static str {
    let doc = ((text.starts_with("///") || text.starts_with("//!")) && !text.starts_with("////"))
        || ((text.starts_with("/**") || text.starts_with("/*!"))
            && !text.starts_with("/***")
            && !text.starts_with("/**/"));
    if doc { "rs-doc" } else { "rs" }
}

pub fn comment_lines(path: &str, src: &str) -> Vec<(usize, &'static str)> {
    let kind = kind_of(extension(path)).unwrap_or("js");
    let spans = match kind {
        "rs" => rust_comments(src),
        "py" => py_comments(src),
        "sh" => sh_comments(src),
        "html" => html_comments(src),
        _ => js_comments(src),
    };
    let allowed = re_at!(
        r"(?://|#|/\*)\s*(?:SPDX-License-Identifier:|layer:\s*\S+\s*\z|INVARIANT:\s*\S|eslint-disable(?:-next-line|-line)?\s.*?\s--\s*\S|shellcheck\s+disable=\S+\s+#?\s*\S|noqa:\s*[A-Z]+\d+(?:\s*,\s*[A-Z]+\d+)*\s+\S|type:\s*ignore\[[^\]]+\])"
    );
    let mut counted: BTreeMap<usize, &'static str> = BTreeMap::new();
    let mut safety: Option<usize> = None;
    for (start, end) in spans {
        let end = end.min(src.len());
        let text = &src[start..end];
        let first = py::count_nl(src, start) + 1;
        let line_start = src[..start].rfind('\n').map_or(0, |p| p + 1);
        let whole_line = py::strip(&src[line_start..start]).is_empty();
        let continues = safety == Some(first.wrapping_sub(1))
            && whole_line
            && text.starts_with("//")
            && rust_kind(text) == "rs";
        safety = (re_at!(r"(?://|/\*)\s*SAFETY:").is_match(text) || continues).then_some(first);
        if safety.is_some() || (start == 0 && text.starts_with("#!")) || allowed.is_match(text) {
            continue;
        }
        let what = if kind == "rs" { rust_kind(text) } else { kind };
        for line in first..=first + text.matches('\n').count() {
            counted.entry(line).or_insert(what);
        }
    }
    counted.into_iter().collect()
}

fn counted_sources(root: &str) -> Result<Vec<String>, String> {
    let Some(listed) = git(root, &["ls-files", "-z"]) else {
        return Err(format!(
            "{COMMENTS}: the comment ratchet lists tracked files with `git ls-files`, and {root} isn't a Git work tree"
        ));
    };
    let mut paths: Vec<&str> = listed.split('\0').filter(|p| !p.is_empty()).collect();
    paths.sort_unstable();
    Ok(paths
        .into_iter()
        .filter(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            kind_of(extension(path)).is_some()
                && !parts[..parts.len() - 1]
                    .iter()
                    .any(|p| UNCOUNTED.contains(p))
                && !path.starts_with("docs/evidence/")
                && py::join(root, path).is_file()
        })
        .map(str::to_string)
        .collect())
}

pub type Census = BTreeMap<&'static str, BTreeMap<String, Vec<usize>>>;

pub fn census(root: &str) -> Result<Census, String> {
    let mut census: Census = KEYS.iter().map(|k| (*k, BTreeMap::new())).collect();
    for path in counted_sources(root)? {
        let text = read_text(&py::join(root, &path))?;
        for (line, kind) in comment_lines(&path, &text) {
            census
                .entry(kind)
                .or_default()
                .entry(path.clone())
                .or_default()
                .push(line);
        }
    }
    Ok(census)
}

pub fn check(root: &str) -> Outcome {
    if !py::join(root, COMMENTS).exists() {
        return Ok((Vec::new(), Vec::new()));
    }
    let caps = load_crate_rows(root, COMMENTS)?;
    let census = census(root)?;
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for kind in KEYS {
        let files = &census[kind];
        let cap = caps.get(kind).copied().unwrap_or(0);
        let actual = files.values().map(Vec::len).sum::<usize>() as i64;
        if actual > cap {
            let (new, has_base) = new_sites_with_base(root, files);
            let place = if new.is_empty() {
                let has_parent =
                    git(root, &["rev-parse", "--verify", "-q", "HEAD~1^{commit}"]).is_some();
                let is_shallow = git(root, &["rev-parse", "--is-shallow-repository"])
                    .is_some_and(|s| py::strip(&s) == "true");
                let (remote, onto) = land_target(root);
                let (why, rerun) = if has_parent {
                    let why = if has_base {
                        "no added comment lines found against HEAD or the base comparison"
                            .to_string()
                    } else {
                        format!(
                            "no base comparison available (set LANGSPAN_GATE_BASE, configure an upstream branch, or fetch {remote}/{onto})"
                        )
                    };
                    (
                        why,
                        "rerun with `LANGSPAN_GATE_BASE=HEAD~1 cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check`"
                            .to_string(),
                    )
                } else if is_shallow {
                    let why = if has_base {
                        "shallow checkout has no parent commit and no added comment lines found against HEAD or the base comparison"
                            .to_string()
                    } else {
                        format!(
                            "shallow checkout has no parent commit or base comparison (fetch history or {remote}/{onto})"
                        )
                    };
                    (
                        why,
                        format!(
                            "fetch history and rerun with `git fetch --deepen=1 && LANGSPAN_GATE_BASE=HEAD~1 cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check` (or `git fetch {remote} {onto} && LANGSPAN_GATE_BASE=FETCH_HEAD cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check`)"
                        ),
                    )
                } else {
                    let why = if has_base {
                        "no parent commit and no added comment lines found against HEAD or the base comparison"
                            .to_string()
                    } else {
                        format!(
                            "no parent commit or base comparison available (set LANGSPAN_GATE_BASE or fetch {remote}/{onto})"
                        )
                    };
                    (
                        why,
                        format!(
                            "fetch a base commit and rerun with `git fetch {remote} {onto} && LANGSPAN_GATE_BASE=FETCH_HEAD cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --check`"
                        ),
                    )
                };
                format!("; cannot identify added lines: {why}; {rerun}")
            } else {
                format!(
                    " in {}",
                    new.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
                )
            };
            failures.push(format!(
                "comments: {kind}: {actual} comment lines, cap {cap}; {} new comment lines{place}. {FIX}",
                actual - cap
            ));
        } else if actual < cap {
            improvements.push(format!(
                "comments: {kind}: {actual} comment lines, cap {cap}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {COMMENTS}`"
            ));
        }
    }
    Ok((failures, improvements))
}

pub fn tighten(root: &str) -> Result<(), String> {
    let counts: BTreeMap<&str, i64> = census(root)?
        .into_iter()
        .map(|(k, files)| (k, files.values().map(Vec::len).sum::<usize>() as i64))
        .collect();
    let full = py::join(root, COMMENTS);
    let caps = load_crate_rows(root, COMMENTS)?;
    let text = read_text(&full)?;
    let mut rows = Vec::new();
    for row in text.split('\n') {
        let kind = row.split('\t').next().unwrap_or("");
        if py::strip(row).is_empty() || row.starts_with('#') {
            rows.push(row.to_string());
            continue;
        }
        let cap = caps.get(kind).ok_or_else(|| py::repr(kind))?;
        rows.push(format!(
            "{kind}\t{}",
            cap.min(counts.get(kind).unwrap_or(&0))
        ));
    }
    write_text(&full, &rows.join("\n"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn python_comments_end_strings_first_and_count_every_other_mark() {
        let src = "x = 1#a\ns = '#' + \"\\\"#\" # b\nd = \"\"\"it's\n# no\n\"\"\"\nr = '#\n# c\n";
        let lines: Vec<usize> = super::comment_lines("a.py", src)
            .into_iter()
            .map(|(line, _)| line)
            .collect();
        assert_eq!(lines, [1, 2, 7]);
    }
}
