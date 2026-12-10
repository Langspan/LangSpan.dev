use super::common::{Outcome, PatternRule, pattern_check, pattern_uses, regex_starts};
use crate::lex::{block_end, matching_brace};
use crate::py::{self, char_before, finds, finds_where, is_word};
use crate::py::{Caps as Captures, Re as Regex};
use crate::source::Source;
use crate::ws::Workspace;
use crate::{re, re_at};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Span = Option<(usize, usize)>;
type PathT = Vec<String>;
type Block = (Span, BTreeMap<String, PathT>, BTreeMap<String, PathT>);

const WRITERS: [&str; 7] = [
    "to_string",
    "to_string_pretty",
    "to_vec",
    "to_vec_pretty",
    "to_value",
    "to_writer",
    "to_writer_pretty",
];
const HANDLE: &str = r"(?:(?:std\s*::\s*)?io\s*::\s*)?stderr\s*\(\s*\)(?:\s*\.\s*lock\s*\(\s*\))?";
const FIX: &str = "Log a JSON record with crate::text::log_line::log_json (write_json_line for a given writer), which writes the record and its newline in one write, so no reader sees a torn line (#1382)";

fn is_value_path(p: &[String]) -> bool {
    p == ["serde_json", "Value"] || p == ["serde_json", "value", "Value"]
}

fn is_module_path(p: &[String]) -> bool {
    p == ["serde_json"] || p == ["serde_json", "value"]
}

fn split_path(text: &str) -> PathT {
    re!(r"\s*::\s*").split(text).map(str::to_string).collect()
}

fn start(c: &Captures) -> usize {
    c.get(0).map_or(0, |m| m.start())
}

fn end(c: &Captures) -> usize {
    c.get(0).map_or(0, |m| m.end())
}

fn not_after(text: &str, at: usize, extra: &[char]) -> bool {
    !char_before(text, at).is_some_and(|c| is_word(c) || extra.contains(&c))
}

fn use_bindings(text: &str, i: usize, prefix: &[String]) -> (Vec<(PathT, String)>, usize) {
    let mut i = i + re_at!(r"\s*").find(&text[i..]).map_or(0, |m| m.end());
    if text[i..].starts_with('{') {
        let mut out = Vec::new();
        i += 1;
        while i < text.len() && !text[i..].starts_with('}') {
            let (sub, j) = use_bindings(text, i, prefix);
            out.extend(sub);
            let from = j.max(py::next_char(text, i)).min(text.len());
            i = from + re_at!(r"[\s,]*").find(&text[from..]).map_or(0, |m| m.end());
        }
        return (out, i + 1);
    }
    if text[i..].starts_with('*') {
        return (vec![(prefix.to_vec(), "*".to_string())], i + 1);
    }
    let Some(m) = re_at!(r"(\w+)\s*").captures(&text[i..]) else {
        return (Vec::new(), i);
    };
    let after = i + end(&m);
    let mut path = prefix.to_vec();
    path.push(m[1].to_string());
    if text[after..].starts_with("::") {
        return use_bindings(text, after + 2, &path);
    }
    match re_at!(r"as\s+(\w+)\s*").captures(&text[after..]) {
        Some(r) => (vec![(path, r[1].to_string())], after + end(&r)),
        None => (vec![(path, m[1].to_string())], after),
    }
}

fn brace_spans(s: &str) -> Vec<(usize, usize)> {
    let (mut spans, mut stack) = (Vec::new(), Vec::new());
    for (i, c) in s.bytes().enumerate() {
        if c == b'{' {
            stack.push(i);
        } else if c == b'}'
            && let Some(open) = stack.pop()
        {
            spans.push((open, i));
        }
    }
    spans
}

fn innermost(spans: &[(usize, usize)], positions: &[usize]) -> HashMap<usize, Span> {
    let mut spans = spans.to_vec();
    spans.sort_unstable();
    let mut sorted: Vec<usize> = positions.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let (mut out, mut stack, mut k): (HashMap<usize, Span>, Vec<(usize, usize)>, usize) =
        (HashMap::new(), Vec::new(), 0);
    for pos in sorted {
        while k < spans.len() && spans[k].0 < pos {
            while stack.last().is_some_and(|s| s.1 < spans[k].0) {
                stack.pop();
            }
            stack.push(spans[k]);
            k += 1;
        }
        while stack.last().is_some_and(|s| s.1 < pos) {
            stack.pop();
        }
        out.insert(pos, stack.last().copied());
    }
    out
}

struct UseScopes {
    blocks: Vec<Block>,
    bound: BTreeSet<String>,
    writers: Vec<(String, Regex)>,
    modules: Vec<(String, Regex)>,
}

impl UseScopes {
    fn new(s: &str) -> UseScopes {
        let uses: Vec<usize> = finds(re!(r"\buse\s+"), s, 0).iter().map(end).collect();
        let around = innermost(&brace_spans(s), &uses);
        let mut blocks: Vec<Block> = Vec::new();
        for at in uses {
            let key = around.get(&at).copied().flatten();
            let index = match blocks.iter().position(|b| b.0 == key) {
                Some(i) => i,
                None => {
                    blocks.push((key, BTreeMap::new(), BTreeMap::new()));
                    blocks.len() - 1
                }
            };
            for (mut path, local) in use_bindings(s, at, &[]).0 {
                if path.last().is_some_and(|p| p == "self") {
                    path.pop();
                }
                let block = &mut blocks[index];
                if local == "*" && path == ["serde_json"] {
                    for w in WRITERS.iter().chain(&["Value"]) {
                        block
                            .2
                            .insert(w.to_string(), vec!["serde_json".to_string(), w.to_string()]);
                    }
                } else if !["*", "self", "_"].contains(&local.as_str()) {
                    block.1.insert(local, path);
                }
            }
        }
        let mut bound = BTreeSet::new();
        let (mut writers, mut modules) = (BTreeSet::new(), BTreeSet::new());
        for (_, names, globs) in &blocks {
            for (n, p) in names.iter().chain(globs.iter()) {
                bound.insert(n.clone());
                if p.first().is_some_and(|f| f == "serde_json")
                    && p.last().is_some_and(|l| WRITERS.contains(&l.as_str()))
                {
                    writers.insert(n.clone());
                }
            }
            for (n, p) in names {
                if is_module_path(p) {
                    modules.insert(n.clone());
                }
            }
        }
        let writers = writers.into_iter().map(|w| {
            let re = py::compile(&format!(r"{w}\s*\("));
            (w, re)
        });
        let modules = modules.into_iter().map(|n| {
            let re = py::compile(&format!(r"{n}\s*::\s*((?:\w+\s*::\s*)*\w+)(\s*\()?"));
            (n, re)
        });
        UseScopes {
            blocks,
            bound,
            writers: writers.collect(),
            modules: modules.collect(),
        }
    }

    fn resolve(&self, name: &str, pos: usize) -> Option<PathT> {
        if !self.bound.contains(name) {
            return None;
        }
        let (mut found, mut depth) = (None, -2i64);
        for (block, names, globs) in &self.blocks {
            let (s, e) = block.map_or((-1i64, i64::MAX), |b| (b.0 as i64, b.1 as i64));
            let p = pos as i64;
            if s < p && p < e && s > depth && (names.contains_key(name) || globs.contains_key(name))
            {
                found = names
                    .get(name)
                    .filter(|v| !v.is_empty())
                    .or_else(|| globs.get(name))
                    .cloned();
                depth = s;
            }
        }
        found
    }

    fn through_modules(&self, text: &str, pos: usize) -> Vec<(PathT, bool)> {
        let mut out = Vec::new();
        for (name, re) in &self.modules {
            for m in finds_where(re, text, 0, |c| not_after(text, start(c), &['.', ':'])) {
                if let Some(module) = self.resolve(name, pos)
                    && is_module_path(&module)
                {
                    let mut full = module.clone();
                    full.extend(split_path(&m[1]));
                    out.push((full, m.get(2).is_some()));
                }
            }
        }
        out
    }
}

struct Site<'a> {
    s: &'a str,
    raw: &'a str,
    uses: UseScopes,
    scope: HashMap<usize, Span>,
    values: HashMap<Span, BTreeSet<String>>,
    fields: BTreeSet<String>,
}

impl Site<'_> {
    fn serde_writer(&self, name: &str, pos: usize) -> bool {
        self.uses.resolve(name, pos).is_some_and(|p| {
            p.first().is_some_and(|f| f == "serde_json")
                && p.last().is_some_and(|l| WRITERS.contains(&l.as_str()))
        })
    }

    fn serde_value(&self, type_path: &str, pos: usize) -> bool {
        let path = split_path(type_path);
        is_value_path(&path)
            || (path.len() == 1
                && self
                    .uses
                    .resolve(&path[0], pos)
                    .is_some_and(|p| is_value_path(&p)))
            || self
                .uses
                .through_modules(type_path, pos)
                .iter()
                .any(|(p, _)| is_value_path(p))
    }

    fn reaches_serde_json(&self, text: &str, pos: usize) -> bool {
        let called = |re: &Regex| {
            !finds_where(re, text, 0, |c| not_after(text, start(c), &['.', ':'])).is_empty()
        };
        self.uses
            .writers
            .iter()
            .any(|(w, re)| called(re) && self.serde_writer(w, pos))
            || self
                .uses
                .through_modules(text, pos)
                .iter()
                .any(|(p, called)| {
                    is_value_path(p)
                        || (*called && p.last().is_some_and(|l| WRITERS.contains(&l.as_str())))
                })
    }

    fn holds_json(&self, from: usize, to: usize, pos: usize) -> bool {
        let args = self.s.get(from..to).unwrap_or("");
        let text = self.raw.get(from..to).unwrap_or("");
        let empty = BTreeSet::new();
        let known = self
            .scope
            .get(&pos)
            .and_then(|sc| self.values.get(sc))
            .unwrap_or(&empty);
        json_value().is_match(args)
            || re!(r#"\{\{\s*\\?"level\\?"\s*:"#).is_match(text)
            || self.reaches_serde_json(args, pos)
            || known
                .iter()
                .any(|v| py::compile(&format!(r"\b{}\b", regex::escape(v))).is_match(args))
            || finds(re!(r"\{(\w+)[:}]"), text, 0)
                .iter()
                .any(|c| known.contains(&c[1]))
            || self
                .fields
                .iter()
                .any(|f| py::compile(&format!(r"\.\s*{}\b", regex::escape(f))).is_match(args))
    }
}

fn json_value() -> &'static Regex {
    re!(
        r"\bjson\s*!|\bserde_json\s*::\s*(?:json\s*!|to_(?:string|vec|writer)(?:_pretty)?\b|to_value\b|Value\b|Map\b)"
    )
}

fn typed_at(
    re: &Regex,
    hay: &py::Hay,
    from: usize,
    anchored: bool,
) -> Option<(usize, usize, String, String)> {
    let s = hay.text();
    let ahead = |e: usize| !re_at!(r"\s*(?:::|[(!])").is_match(&s[e..]);
    let mut at = from;
    while at <= s.len() {
        let c = re.captures_in(hay, at)?;
        let (st, en) = (start(&c), end(&c));
        if anchored && st != from {
            return None;
        }
        if ahead(en) {
            return Some((st, en, c[1].to_string(), c[3].to_string()));
        }
        if let Some(m) = c.get(2)
            && ahead(m.start() + 3)
        {
            return Some((st, m.start() + 3, c[1].to_string(), "mut".to_string()));
        }
        if anchored {
            return None;
        }
        at = py::next_char(s, st);
    }
    None
}

const TYPED: &str = r"\b(\w+)\s*:\s*&?\s*(?:'\w+\s+)?(mut\s+)?((?:\w+\s*::\s*)*\w+)\b";

fn all_typed(s: &str) -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    let mut at = 0;
    let hay = py::Hay::new(s);
    while let Some((st, en, name, path)) = typed_at(re!(TYPED), &hay, at, false) {
        out.push((st, name, path));
        at = if en > st { en } else { py::next_char(s, st) };
    }
    out
}

fn statement_end(s: &[u8], i: usize) -> usize {
    let mut depth: i64 = 0;
    for (j, &c) in s.iter().enumerate().skip(i) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth < 0 {
                    return j;
                }
            }
            b';' if depth == 0 => return j,
            _ => {}
        }
    }
    s.len()
}

fn close_paren(s: &[u8], i: usize) -> usize {
    let mut depth: i64 = 0;
    for (j, &c) in s.iter().enumerate().skip(i) {
        depth += match c {
            b'(' => 1,
            b')' => -1,
            _ => 0,
        };
        if depth == 0 {
            return j;
        }
    }
    s.len()
}

fn first_argument(s: &str) -> &str {
    let mut depth: i64 = 0;
    for (j, c) in s.bytes().enumerate() {
        depth += match c {
            b'(' | b'[' | b'{' => 1,
            b')' | b']' | b'}' => -1,
            _ => 0,
        };
        if c == b',' && depth == 0 {
            return &s[..j];
        }
    }
    s
}

fn back_chars(s: &str, at: usize, n: usize) -> usize {
    s[..at]
        .char_indices()
        .rev()
        .nth(n.saturating_sub(1))
        .map_or(0, |p| p.0)
}

pub fn sites(source: &Source) -> Vec<usize> {
    let (s, raw) = (source.text.as_str(), source.raw.as_str());
    let b = s.as_bytes();
    let calls = finds(
        re!(
            r"\b(eprint(?:ln)?|write(?:ln)?)\s*!\s*\(|\b(Write)\s*::\s*write(?:_all|_fmt)?\s*\(|\.\s*write(?:_all|_fmt)?\s*\("
        ),
        s,
        0,
    );
    if calls.is_empty() || (!s.contains("stderr") && !re!(r"\beprint(?:ln)?\s*!").is_match(s)) {
        return Vec::new();
    }
    let uses = UseScopes::new(s);
    let mut fns = Vec::new();
    for m in finds(re!(r"\bfn\s+\w+"), s, 0) {
        if let Some(body) = block_end(b, end(&m))
            && b[body] == b'{'
        {
            fns.push((start(&m), matching_brace(b, body)));
        }
    }
    let typed = all_typed(s);
    let let_re = re!(r"\blet\s+(?:mut\s+)?(\w+)\s*(?::([^=;]*))?=");
    let lets = finds_where(let_re, s, 0, |c| !s[end(c)..].starts_with('='));
    let positions: Vec<usize> = typed
        .iter()
        .map(|t| t.0)
        .chain(lets.iter().map(start))
        .chain(calls.iter().map(start))
        .collect();
    let scope = innermost(&fns, &positions);
    let mut site = Site {
        s,
        raw,
        uses,
        scope,
        values: HashMap::new(),
        fields: BTreeSet::new(),
    };
    for (at, name, path) in &typed {
        if site.serde_value(path, *at) {
            match site.scope.get(at).copied().flatten() {
                None => {
                    site.fields.insert(name.clone());
                }
                Some(span) => {
                    site.values
                        .entry(Some(span))
                        .or_default()
                        .insert(name.clone());
                }
            }
        }
    }
    let mut handles = BTreeSet::new();
    for m in &lets {
        let pos = start(m);
        if let Some(note) = m.get(2) {
            let text = format!("{}:{}", &m[1], note.as_str());
            if let Some(found) = typed_at(re!(TYPED), &py::Hay::new(&text), 0, true)
                && site.serde_value(&found.3, pos)
            {
                continue;
            }
        }
        let from = end(m);
        let init = &s[from..statement_end(b, from)];
        let key = site.scope.get(&pos).copied().flatten();
        site.values.entry(key).or_default();
        let known = site.values.get(&key).cloned().unwrap_or_default();
        let chain = re!(r"^\s*&?\s*(\w+)(?:\s*\.\s*(?:to_string|to_owned|clone)\s*\(\s*\))*\s*$")
            .captures(init);
        if py::compile(&format!(r"^\s*{HANDLE}\s*$")).is_match(init) {
            handles.insert(m[1].to_string());
        } else if json_value().is_match(init)
            || site.reaches_serde_json(init, pos)
            || chain.is_some_and(|c| known.contains(&c[1]))
            || (re_at!(r"\s*format\s*!\s*\(").is_match(init)
                && site.holds_json(from, from + init.len(), pos))
        {
            site.values.entry(key).or_default().insert(m[1].to_string());
        }
    }
    let handle = if handles.is_empty() {
        HANDLE.to_string()
    } else {
        format!(
            r"{HANDLE}|\b(?:{})\b",
            handles.into_iter().collect::<Vec<_>>().join("|")
        )
    };
    let first_re = py::compile(&format!(r"^\s*(?:&\s*mut\s+)?(?:{handle})\s*$"));
    let tail_re = py::compile(&format!(r"(?:{handle})\s*\z"));
    let mut out = Vec::new();
    for m in &calls {
        let open = end(m) - 1;
        let close = close_paren(b, open);
        let pos = start(m);
        let found = match (m.get(1).map(|g| g.as_str()), m.get(2)) {
            (Some("eprint" | "eprintln"), _) => site.holds_json(open + 1, close, pos),
            (Some(_), _) | (None, Some(_)) => {
                let first = first_argument(s.get(open + 1..close).unwrap_or(""));
                first_re.is_match(first) && site.holds_json(open + 1 + first.len(), close, pos)
            }
            (None, None) => {
                let window = &s[back_chars(s, pos, 200)..pos];
                tail_re.is_match(window) && site.holds_json(open + 1, close, pos)
            }
        };
        if found {
            out.push(pos);
        }
    }
    out
}

pub fn check(ws: &Workspace) -> Outcome {
    let first = PatternRule {
        owners: &["src/text/log_line.rs"],
        table: None,
        label: "eprintln! or stderr write of a JSON value",
        fix: FIX,
    };
    let second = PatternRule {
        owners: &[],
        table: None,
        label: "raw eprintln! in a file that logs JSON",
        fix: "This file logs JSON through crate::text::log_line, so its other stderr lines go there too: log_json for a record, log_text for a person's line, and in the binary the log_line wrapper of text::write_log_line (#1382)",
    };
    let mut failures = pattern_check(
        &ws.root,
        &pattern_uses(ws.iter(), &sites, first.owners),
        &first,
    )?
    .0;
    let logger = re!(r"(?:log_json|write_json_line|write_log_line|log_line)\s*\(");
    let logs_json = |s: &Source| {
        !finds_where(logger, &s.text, 0, |c| {
            let at = start(c);
            not_after(&s.text, at, &['.']) && !s.text[..at].ends_with("fn ")
        })
        .is_empty()
    };
    let loggers = ws.iter().filter(|(_, s)| logs_json(s));
    let macro_uses = pattern_uses(
        loggers,
        &regex_starts(re!(r"\beprint(?:ln)?\s*!")),
        second.owners,
    );
    failures.extend(pattern_check(&ws.root, &macro_uses, &second)?.0);
    Ok((failures, Vec::new()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn typed_bindings_view_the_source_once() {
        let (few, many) = crate::py::scans_grow(|n| {
            let src = "fn f(a: &str, b: Vec<e\u{301}>, c: io::Stderr) {}\n".repeat(n);
            super::all_typed(&src).len()
        });
        assert_eq!(few, many);
    }
}
