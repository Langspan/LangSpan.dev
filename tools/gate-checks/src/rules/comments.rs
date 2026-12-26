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

fn config_comment(line: &str, toml: bool, quote: &mut Option<&'static str>) -> Option<usize> {
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if let Some(delimiter) = *quote {
            if c == '\\' && delimiter.starts_with('"') {
                chars.next();
            } else if line[i..].starts_with(delimiter) {
                for _ in 1..delimiter.len() {
                    chars.next();
                }
                if !toml && c == '\'' && chars.next_if(|&(_, ch)| ch == c).is_some() {
                    continue;
                }
                while delimiter.len() == 3
                    && chars
                        .next_if(|&(_, ch)| delimiter.starts_with(ch))
                        .is_some()
                {}
                *quote = None;
            }
        } else if c == '#' && (toml || i == 0 || line[..i].ends_with(char::is_whitespace)) {
            return Some(i);
        } else if matches!(c, '\'' | '"') && (toml || starts_yaml_value(&line[..i])) {
            let delimiter = if c == '"' { "\"\"\"" } else { "'''" };
            if toml && line[i..].starts_with(delimiter) {
                chars.next();
                chars.next();
                *quote = Some(delimiter);
            } else {
                *quote = Some(&delimiter[..1]);
            }
        }
    }
    None
}

fn starts_yaml_value(before: &str) -> bool {
    re_at!(
        r#"^\s*(?:-\s+)*(?:(?:"[^"]*"|'[^']*'|[^\s'"][^'"]*):\s+)?(?:[&!]\S*\s+)*(?:[\[{](?:.*[\[{,:])?\s*)?$"#
    )
    .is_match(before)
}

fn kept_yaml(path: &str, code: &str, text: &str) -> bool {
    if re_at!(r"#\s*zizmor: ignore\[[^\]]+\]\s+-\s+\S").is_match(text)
        || (re_at!(r"(?:(?:-\s+)?uses:\s+\S+@|ref:\s+)[0-9a-fA-F]{40}$").is_match(code)
            && re_at!(r"# v\d+\.\d+\.\d+$").is_match(text))
    {
        return true;
    }
    matches!(
        (path, code, text),
        (
            ".github/workflows/load.yml",
            "issues: write",
            "# create the flake label and open or comment on its issue"
        ) | (
            ".github/workflows/prune-landed-branches.yml",
            "contents: write",
            "# delete branch refs through the API"
        ) | (
            ".github/workflows/prune-landed-branches.yml",
            "pull-requests: read",
            "# skip a branch an open pull request uses"
        ) | (
            ".github/workflows/release.yml",
            "actions: write",
            "# read the check runs, rerun a cancelled one and dispatch macos-postmerge.yml"
        )
    )
}

fn config_lines(path: &str, src: &str, kind: &'static str) -> Vec<(usize, &'static str)> {
    let toml = kind == "toml";
    let mut found = Vec::new();
    let mut quote = None;
    let mut lines = src.lines().enumerate().peekable();
    while let Some((i, line)) = lines.next() {
        let at = config_comment(line, toml, &mut quote).unwrap_or(line.len());
        let code = line[..at].trim();
        let text = line[at..].trim_end();
        if !text.is_empty()
            && !text.starts_with("# SPDX-License-Identifier:")
            && (toml || !kept_yaml(path, code, text))
        {
            found.push((i + 1, kind));
        }
        if toml
            || quote.is_some()
            || !crate::re!(r"(?:^|:\s+|^-\s+)(?:[&!]\S*\s+)*[|>][-+1-9]*$").is_match(code)
        {
            continue;
        }
        let entry = line.trim_start_matches([' ', '-']);
        let parent = if entry.starts_with(['|', '>']) {
            line.len() - line.trim_start().len()
        } else {
            line.len() - entry.len()
        };
        let mut script = String::new();
        let mut indent = code
            .trim_end_matches(['-', '+'])
            .chars()
            .next_back()
            .and_then(|c| c.to_digit(10))
            .map(|n| parent + n as usize);
        while let Some(&(_, body)) = lines.peek() {
            if !body.trim().is_empty() {
                let spaces = body.len() - body.trim_start().len();
                if spaces <= parent || spaces < *indent.get_or_insert(spaces) {
                    break;
                }
                script.push_str(&body[indent.unwrap_or(0)..]);
            }
            script.push('\n');
            lines.next();
        }
        if code.trim_start_matches("- ").starts_with("run:") {
            found.extend(
                comment_lines("run.sh", &script)
                    .into_iter()
                    .map(|(n, _)| (i + 1 + n, kind)),
            );
        }
    }
    found
}

fn comment_lines(path: &str, src: &str) -> Vec<(usize, &'static str)> {
    if path.ends_with(".yml") || path.ends_with(".yaml") {
        return config_lines(path, src, "yaml");
    }
    if path.ends_with(".toml") {
        return config_lines(path, src, "toml");
    }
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
            [".rs", ".sh", ".yml", ".yaml", ".toml"]
                .iter()
                .any(|ext| path.ends_with(ext))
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
        for kind in ["rs", "rs-doc", "sh", "yaml", "toml"] {
            let of_kind = found.iter().filter(|line| line.1 == kind);
            let lines: Vec<usize> = of_kind.map(|line| line.0).collect();
            counts.add("comment", kind, &path, &lines);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_distinguishes_shell_and_literal_blocks() {
        let src = r##"name: it's fine # why
body: |
  # heading
- run: |
    echo '# data' # why
    cat <<'END'
    # data
    END
    # why
uses: a/b@0123456789012345678901234567890123456789 # v1.2.3
uses: a/b@main # v1.2.3
key: '# value' # zizmor: ignore[rule] - reason
key: value # zizmor: ignore[rule]
ref: 0123456789012345678901234567890123456789 # v1.2.3
"##;
        assert_eq!(
            comment_lines("ci.yml", src),
            [
                (1, "yaml"),
                (5, "yaml"),
                (9, "yaml"),
                (11, "yaml"),
                (13, "yaml")
            ]
        );
    }

    #[test]
    fn yaml_quotes_open_only_where_a_value_starts() {
        let src = r##"run: echo -- 'hello # why
key: a, 'b # why
val: &a "x # data"
tag: !!str "x # data" # why
flow: [a, 'b # data'] # why
"key": 'x # data'
"##;
        assert_eq!(
            comment_lines("ci.yml", src),
            [(1, "yaml"), (2, "yaml"), (4, "yaml"), (5, "yaml")]
        );
    }

    #[test]
    fn yaml_blocks_end_where_their_indentation_says() {
        let src =
            "body: |2\n    first\n  # data\n- body: |\n  # why\n  other: value\n- |\n # data\n";
        assert_eq!(comment_lines("ci.yml", src), [(5, "yaml")]);
    }

    #[test]
    fn toml_strings_may_end_in_quotes() {
        let src = "a = \"\"\"x \"y\"\"\"\"\nb = 1 # why\nc = '''x 'y''''\nd = 1 # why\n";
        assert_eq!(comment_lines("a.toml", src), [(2, "toml"), (4, "toml")]);
    }

    #[test]
    fn toml_keeps_literal_hashes() {
        let src = "a = '''\n# data\n'''# why\nb = \"# data\" # why\n# why\n";
        assert_eq!(
            comment_lines("a.toml", src),
            [(3, "toml"), (4, "toml"), (5, "toml")]
        );
    }
}
