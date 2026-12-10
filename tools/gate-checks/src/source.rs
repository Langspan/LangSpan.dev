use crate::lex::{self, Keep, block_end, matching_brace, strip};
use crate::py::{self, char_before, finds, is_space, is_word};
use crate::{re, re_at};
use std::cell::OnceCell;
use std::collections::HashSet;

pub struct Source {
    pub api_text: String,
    pub stripped: String,
    n_lines: usize,
    pub test_modules: Vec<String>,
    pub test_module_dirs: Vec<String>,
    pub test_path_attrs: Vec<(Vec<String>, String)>,
    pub excluded: HashSet<usize>,
    pub starts: Vec<usize>,
    nl: Vec<usize>,
    pub text: String,
    pub raw: String,
    marked: String,
    indexing: OnceCell<(usize, usize)>,
}

const NOT_OPERAND: [&str; 11] = [
    "break", "const", "for", "if", "in", "let", "match", "mut", "return", "where", "while",
];

pub fn inline_scopes(text: &str) -> Vec<(usize, usize, String)> {
    let b = text.as_bytes();
    finds(re!(r"\bmod\s+(\w+)\s*\{"), text, 0)
        .iter()
        .map(|m| {
            let open = m[0].len() + m.get(0).map_or(0, |x| x.start()) - 1;
            (open, matching_brace(b, open), m[1].to_string())
        })
        .collect()
}

fn production(lines: &[&str], excluded: &HashSet<usize>) -> String {
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| if excluded.contains(&i) { "" } else { l })
        .collect();
    kept.join("\n")
}

fn split_lines(s: &str, pop: bool) -> Vec<&str> {
    let mut lines: Vec<&str> = s.split('\n').collect();
    if pop && s.ends_with('\n') {
        lines.pop();
    }
    lines
}

impl Source {
    pub fn new(text: &str) -> Source {
        let api_text = strip(
            text,
            Keep {
                git: true,
                ..lex::PLAIN
            },
        );
        let stripped = api_text.replace('\x02', " ");
        let lines = split_lines(&stripped, text.ends_with('\n'));
        let mut starts = vec![0];
        for line in &lines {
            starts.push(starts[starts.len() - 1] + line.len() + 1);
        }
        let nl = stripped
            .bytes()
            .enumerate()
            .filter(|p| p.1 == b'\n')
            .map(|p| p.0)
            .collect();
        let mut src = Source {
            n_lines: lines.len(),
            api_text: String::new(),
            stripped: String::new(),
            test_modules: Vec::new(),
            test_module_dirs: Vec::new(),
            test_path_attrs: Vec::new(),
            excluded: HashSet::new(),
            starts,
            nl,
            text: String::new(),
            raw: String::new(),
            marked: String::new(),
            indexing: OnceCell::new(),
        };
        src.find_tests(&stripped, text);
        src.text = production(&lines, &src.excluded);
        src.raw = production(&split_lines(text, false), &src.excluded);
        let marked = strip(text, lex::MARK);
        src.marked = production(&split_lines(&marked, false), &src.excluded);
        src.api_text = api_text;
        src.stripped = stripped;
        src
    }

    fn find_tests(&mut self, s: &str, text: &str) {
        let b = s.as_bytes();
        let mut scopes: Option<Vec<(usize, usize, String)>> = None;
        for attr in finds(
            re!(r"(?m)^[ \t]*#\[cfg\((?:test|all\(\s*test\b[^\]]*)\)\]"),
            s,
            0,
        ) {
            let attr = attr.get(0).map_or(0..0, |m| m.range());
            let at = attr.end
                + re_at!(r"(?:\s|#\[[^\]]*\])*")
                    .find(&s[attr.end..])
                    .map_or(0, |m| m.end());
            let item_re = re_at!(
                r"(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern)\s+)*(mod\s+(\w+)\s*;|mod|fn|impl|struct|enum|trait|const|static|type|use|\w+!)"
            );
            let Some(item) = item_re.captures(&s[at..]) else {
                continue;
            };
            let g1 = at + item.get(1).map_or(0, |m| m.start());
            let declared = item.get(2).map(|m| m.as_str().to_string());
            let module = re_at!(r"\bmod\s+(\w+)\s*\{")
                .captures(&s[g1..])
                .map(|m| m[1].to_string());
            if declared.is_some() || module.is_some() {
                let scopes = scopes.get_or_insert_with(|| inline_scopes(s));
                let scope: Vec<String> = scopes
                    .iter()
                    .filter(|(start, end, _)| *start < at && at < *end)
                    .map(|x| x.2.clone())
                    .collect();
                let leaf = declared.clone().or(module).unwrap_or_default();
                let name = [scope.clone(), vec![leaf]].concat().join("/");
                let path = re!(r#"#\[path\s*=\s*"([^"]+)"\]"#)
                    .captures(text.get(attr.end..at).unwrap_or(""))
                    .map(|c| c[1].to_string());
                match (&declared, path) {
                    (Some(_), Some(path)) => self.test_path_attrs.push((scope, path)),
                    _ => {
                        self.test_module_dirs.push(name.clone());
                        if declared.is_some() {
                            self.test_modules.push(name);
                        }
                    }
                }
            }
            let end = if declared.is_some() {
                at + item.get(0).map_or(0, |m| m.end())
            } else {
                let Some(end) = block_end(b, at) else {
                    continue;
                };
                if b[end] == b'{' {
                    matching_brace(b, end)
                } else {
                    end
                }
            };
            let (first, last) = (self.line(attr.start), self.line(end));
            self.excluded.extend(first..=last);
        }
    }

    pub fn line(&self, offset: usize) -> usize {
        self.nl.partition_point(|&p| p < offset)
    }

    pub fn production_lines(&self) -> i64 {
        self.n_lines as i64 - self.excluded.len() as i64
    }

    pub fn production_of(&self, text: &str) -> String {
        production(&split_lines(text, false), &self.excluded)
    }

    pub fn functions(&self) -> std::collections::BTreeMap<String, i64> {
        let s = &self.stripped;
        let b = s.as_bytes();
        let mut out = std::collections::BTreeMap::new();
        let fn_re = re!(
            r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern)\s+)*fn\s+(\w+)"
        );
        for m in finds(fn_re, s, 0) {
            let whole = m.get(0).map_or(0..0, |x| x.range());
            let start = self.line(whole.start);
            if self.excluded.contains(&start) {
                continue;
            }
            let Some(body) = block_end(b, whole.end) else {
                continue;
            };
            if b[body] != b'{' {
                continue;
            }
            let length = self.line(matching_brace(b, body)) as i64 - start as i64 + 1;
            let entry = out.entry(m[1].to_string()).or_insert(0);
            *entry = (*entry).max(length);
        }
        out
    }

    pub fn pub_items(&self) -> usize {
        let pub_re = re_at!(
            r"\s*pub\s+(?:(?:const|async|unsafe|extern)\s+)*(?:fn|struct|enum|trait|type|const|static|mod|union)\b"
        );
        self.text
            .split('\n')
            .filter(|line| pub_re.is_match(line))
            .count()
    }

    pub fn pub_fields(&self, name: &str) -> Option<usize> {
        let s = &self.text;
        let b = s.as_bytes();
        for m in finds(
            re!(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?struct\s+(\w+)\b"),
            s,
            0,
        ) {
            let end = block_end(b, m.get(0).map_or(0, |x| x.end()));
            if &m[1] == name
                && let Some(end) = end
                && b[end] == b'{'
            {
                let close = matching_brace(b, end);
                let field = re!(r"(?m)^[ \t]*pub\s+(?:r#)?\w+\s*:");
                return Some(finds(field, &s[..close], end).len());
            }
        }
        None
    }

    pub fn indexing(&self) -> (usize, usize) {
        *self.indexing.get_or_init(|| index_counts(&self.marked))
    }

    pub fn string_errors(&self) -> usize {
        let s = &self.text;
        let b = s.as_bytes();
        let mut count = 0;
        for m in finds(re!(r"->\s*(?:\w+::)*Result\s*<"), s, 0) {
            let (mut depth, mut j, mut comma) = (0i64, m.get(0).map_or(0, |x| x.end()), None);
            while j < b.len() {
                if b[j..].starts_with(b"->") {
                    j += 2;
                    continue;
                }
                match b[j] {
                    b'<' | b'(' | b'[' => depth += 1,
                    b'>' | b')' | b']' => {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    }
                    b',' if depth == 0 => comma = Some(j),
                    _ => {}
                }
                j += 1;
            }
            if let Some(c) = comma
                && py::strip(s.get(c + 1..j).unwrap_or("")) == "String"
            {
                count += 1;
            }
        }
        count
    }

    pub fn str_ids(&self) -> usize {
        let s = &self.text;
        let b = s.as_bytes();
        let fn_re = re!(
            r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern)\s+)*fn\s+(\w+)"
        );
        let id = re!(r"(?:workspace_id|session_id)\s*:\s*&\s*(?:'\w+\s+)?str\b");
        let mut count = 0;
        let whole = py::Hay::new(s);
        for m in finds(fn_re, s, 0) {
            let Some(start) = py::find_from(s, "(", m.get(0).map_or(0, |x| x.end())) else {
                continue;
            };
            let (mut depth, mut j) = (0i64, start);
            while j < b.len() {
                depth += match b[j] {
                    b'(' => 1,
                    b')' => -1,
                    _ => 0,
                };
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            let hay = &s[..j];
            let hit = py::finds_in(id, &whole.slice(0..j), start, |c| {
                !char_before(hay, c.get(0).map_or(0, |x| x.start())).is_some_and(is_word)
            });
            if !hit.is_empty() {
                count += 1;
            }
        }
        count
    }

    pub fn suppression_lines(&self) -> Vec<usize> {
        suppression_offsets(&self.text)
            .iter()
            .map(|&off| py::count_nl(&self.text, off) + 1)
            .collect()
    }

    pub fn test_suppression_lines(&self) -> Vec<usize> {
        let s = &self.stripped;
        let mut out: Vec<usize> = suppression_offsets(s)
            .into_iter()
            .map(|off| self.line(off))
            .filter(|n| self.excluded.contains(n))
            .map(|n| n + 1)
            .collect();
        for m in finds(suppression_re(), s, 0) {
            if &m[1] == "cfg_attr" {
                let open = m.get(0).map_or(0, |x| x.end()) - 1;
                out.extend(
                    cfg_attr_offsets(s, open, true)
                        .into_iter()
                        .map(|o| self.line(o) + 1),
                );
            }
        }
        out.sort_unstable();
        out
    }

    pub fn count(&self, metric: &str) -> usize {
        match metric {
            "pub" => self.pub_items(),
            "index" => self.indexing().0,
            _ => self.indexing().1,
        }
    }
}

fn suppression_re() -> &'static crate::py::Re {
    re!(r"#\s*!?\s*\[\s*(allow|expect|cfg_attr)\s*\(")
}

fn cfg_attr_offsets(s: &str, open: usize, test_only: bool) -> Vec<usize> {
    let b = s.as_bytes();
    let (mut depth, mut items, mut start) = (0i64, Vec::new(), open + 1);
    for (j, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    items.push((start, j));
                    break;
                }
            }
            b',' if depth == 1 => {
                items.push((start, j));
                start = j + 1;
            }
            _ => {}
        }
    }
    if items.len() < 2 || (py::strip(&s[items[0].0..items[0].1]) == "test") != test_only {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &(a, z) in &items[1..] {
        let Some(m) = re_at!(r"\s*(allow|expect|cfg_attr)\s*\(").captures(&s[a..z]) else {
            continue;
        };
        if &m[1] == "cfg_attr" {
            out.extend(cfg_attr_offsets(
                s,
                a + m.get(0).map_or(0, |x| x.end()) - 1,
                false,
            ));
        } else {
            out.push(a + m.get(1).map_or(0, |x| x.start()));
        }
    }
    out
}

pub fn suppression_offsets(s: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for m in finds(suppression_re(), s, 0) {
        let whole = m.get(0).map_or(0..0, |x| x.range());
        if &m[1] == "cfg_attr" {
            out.extend(cfg_attr_offsets(s, whole.end - 1, false));
        } else {
            out.push(whole.start);
        }
    }
    out
}

fn before_gap(s: &str, mut k: usize) -> Option<usize> {
    loop {
        let c = char_before(s, k)?;
        if !(is_space(c) || c == '\x01') {
            return Some(k - c.len_utf8());
        }
        k -= c.len_utf8();
    }
}

fn is_attribute_end(s: &str, i: usize) -> bool {
    let b = s.as_bytes();
    let mut depth: i64 = 0;
    for j in (0..=i).rev() {
        depth += match b[j] {
            b']' => 1,
            b'[' => -1,
            _ => 0,
        };
        if depth == 0 {
            let Some(mut k) = before_gap(s, j) else {
                return false;
            };
            if b[k] == b'!' {
                let Some(k2) = before_gap(s, k) else {
                    return false;
                };
                k = k2;
            }
            return b[k] == b'#';
        }
    }
    false
}

fn index_counts(s: &str) -> (usize, usize) {
    let b = s.as_bytes();
    let (mut index, mut slice) = (0, 0);
    for m in finds(re!(r#"(\w+|[)\]?"])([\s\x01]*)\["#), s, 0) {
        let gap = &m[2];
        let at = m.get(0).map_or(0, |x| x.start());
        let word = &m[1];
        let not_operand = if word == "]" {
            is_attribute_end(s, at)
        } else if at > 0 && b[at - 1] == b'\'' {
            true
        } else {
            NOT_OPERAND.contains(&word) && !(at >= 2 && &b[at - 2..at] == b"r#")
        };
        if (!gap.is_empty() && !gap.contains('\x01')) || not_operand {
            continue;
        }
        let (mut depth, mut j) = (0i64, m.get(0).map_or(0, |x| x.end()));
        let mut sliced = false;
        while j < b.len() && (depth != 0 || b[j] != b']') {
            depth += match b[j] {
                b'(' | b'[' | b'{' => 1,
                b')' | b']' | b'}' => -1,
                _ => 0,
            };
            if depth == 0 && b[j..].starts_with(b"..") {
                slice += 1;
                sliced = true;
                break;
            }
            j += 1;
        }
        if !sliced {
            index += 1;
        }
    }
    (index, slice)
}

#[cfg(test)]
mod tests {
    #[test]
    fn str_ids_view_the_source_once() {
        let (few, many) = crate::py::scans_grow(|n| {
            let src = "fn f(session_id: &str, x: e\u{301}) {}\n".repeat(n);
            super::Source::new(&src).str_ids()
        });
        assert_eq!(few, many);
    }
}
