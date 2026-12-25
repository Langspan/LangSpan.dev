use super::common::git;
use crate::lex::{self, block_comment_end, strip};
use crate::py::{self, char_before, read_text};
use crate::ratchets::Counts;
use crate::re_at;
use std::collections::BTreeMap;

const UNCOUNTED: [&str; 4] = ["fixtures", "corpus", "vendor", "node_modules"];
pub const FIX: &str = "LangSpan blocks comments (ADR 0064): say it in code instead: a clearer name, a type that makes the wrong state unrepresentable, a test that pins the behavior, or a check whose failure says what to do. Allowed: // SAFETY:, // layer: markers, license headers and tool directives with a reason";
fn line_end(src: &str, i: usize) -> usize {
    py::find_from(src, "\n", i).unwrap_or(src.len())
}

type Spans = Vec<(usize, usize)>;

fn rust_comments(src: &str) -> Spans {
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

fn comment_lines(path: &str, src: &str) -> Vec<(usize, &'static str)> {
    let rust = path.ends_with(".rs");
    let spans = if rust {
        rust_comments(src)
    } else {
        sh_comments(src)
    };
    let allowed = re_at!(
        r"(?://|#|/\*)\s*(?:SPDX-License-Identifier:|layer:\s*\S+\s*\z|INVARIANT:\s*\S|shellcheck\s+disable=\S+\s+#?\s*\S)"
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
        let what = if rust { rust_kind(text) } else { "sh" };
        for line in first..=first + text.matches('\n').count() {
            counted.entry(line).or_insert(what);
        }
    }
    counted.into_iter().collect()
}

pub(super) fn counted_sources(root: &str) -> Result<Vec<String>, String> {
    let Some(listed) = git(root, &["ls-files", "-co", "--exclude-standard", "-z"]) else {
        return Err(format!(
            "the comment ratchet lists files with `git ls-files`, and {root} isn't a Git work tree"
        ));
    };
    let mut paths: Vec<&str> = listed.split('\0').filter(|p| !p.is_empty()).collect();
    paths.sort_unstable();
    paths.dedup();
    Ok(paths
        .into_iter()
        .filter(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            (path.ends_with(".rs") || path.ends_with(".sh"))
                && !parts[..parts.len() - 1]
                    .iter()
                    .any(|p| UNCOUNTED.contains(p))
                && !path.starts_with("docs/evidence/")
                && py::join(root, path).is_file()
        })
        .map(str::to_string)
        .collect())
}

pub fn count(root: &str, counts: &mut Counts) -> Result<(), String> {
    for path in counted_sources(root)? {
        let found = comment_lines(&path, &read_text(&py::join(root, &path))?);
        for kind in ["rs", "rs-doc", "sh"] {
            let of_kind = found.iter().filter(|line| line.1 == kind);
            let lines: Vec<usize> = of_kind.map(|line| line.0).collect();
            counts.add("comment", kind, &path, &lines);
        }
    }
    Ok(())
}
