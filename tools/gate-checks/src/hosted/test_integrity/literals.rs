use super::engine::TEST_PATH;
use super::git::{self, Fail, R};
use super::model::{Func, Hit};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use tree_sitter::Parser;

#[derive(Clone, Debug, PartialEq)]
pub struct LiteralUpdate {
    change: Change,
    pub base_asserts: usize,
    pub head_asserts: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Change {
    Literals(Vec<(String, String)>),
    AddedKeys(Vec<String>),
}

pub(super) fn assertion_counts(funcs: &[Func]) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for f in funcs.iter().filter(|f| f.on) {
        *counts.entry(f.file.as_str()).or_default() += f.asserts.len();
    }
    counts
}

fn value(token: &str) -> Option<String> {
    let quote = token.find('"')?;
    let prefix = &token[..quote];
    let tail = &token[quote + 1..];
    if let Some((_, hashes)) = prefix.split_once('r') {
        return tail
            .strip_suffix(hashes)?
            .strip_suffix('"')
            .map(str::to_owned);
    }
    let cooked = tail.strip_suffix('"')?.replace("\r\n", "\n");
    let mut chars = cooked.chars().peekable();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        let escaped = match chars.next()? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            c @ ('\\' | '"' | '\'') => c,
            'x' => {
                out.push((chars.next()?.to_digit(16)? * 16 + chars.next()?.to_digit(16)?) as u8);
                continue;
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut hex = String::new();
                loop {
                    match chars.next()? {
                        '}' => break,
                        '_' => (),
                        c => hex.push(c),
                    }
                }
                char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
            }
            '\n' => {
                while chars
                    .next_if(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
                    .is_some()
                {}
                continue;
            }
            _ => return None,
        };
        out.extend_from_slice(escaped.encode_utf8(&mut [0; 4]).as_bytes());
    }
    String::from_utf8(out).ok()
}

fn parser() -> Option<Parser> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .ok()?;
    Some(parser)
}

fn visit_strings(
    parser: &mut Parser,
    src: &str,
    mut visit: impl FnMut(tree_sitter::Node),
) -> Option<()> {
    let tree = parser.parse(src, None)?;
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if node.kind().ends_with("string_literal") {
            visit(node);
        } else if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Some(());
            }
        }
    }
}

fn shape(parser: &mut Parser, hit: &Hit) -> Option<(Vec<String>, Vec<String>)> {
    let source = format!("m!{{{}}}", hit.text);
    let mut gaps = Vec::new();
    let mut values = Vec::new();
    let mut end = 0;
    visit_strings(parser, &source, |node| {
        gaps.push(source[end..node.start_byte()].to_owned());
        values.push(value(&source[node.byte_range()]));
        end = node.end_byte();
    })?;
    gaps.push(source[end..].to_owned());
    Some((gaps, values.into_iter().collect::<Option<_>>()?))
}

fn word_count(value: &str) -> usize {
    value
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .count()
}

fn exact_argument(gaps: &[String], index: usize) -> bool {
    let Some(first) = gaps[0]
        .strip_prefix("m!{assert_eq ( ")
        .or_else(|| gaps[0].strip_prefix("m!{prop_assert_eq ( "))
    else {
        return false;
    };
    let before = &gaps[index];
    let after = &gaps[index + 1];
    if !(before.ends_with("( ") || before.ends_with(", "))
        || !(after.starts_with(" )") || after.starts_with(" ,"))
    {
        return false;
    }
    let mut depth = 0;
    for token in std::iter::once(first)
        .chain(gaps[1..=index].iter().map(String::as_str))
        .flat_map(str::split_ascii_whitespace)
    {
        match token {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth -= 1,
            _ => {}
        }
    }
    depth == 0
}

fn inserted_keys(old: &str, head: &str, object: tree_sitter::Node) -> Option<Vec<String>> {
    let mut cursor = object.walk();
    let children: Vec<_> = object.children(&mut cursor).collect();
    let [_, body @ .., _] = children.as_slice() else {
        return None;
    };
    let entries: Vec<_> = body.split(|n| n.kind() == ",").collect();
    let extra = head.len().checked_sub(old.len())?;
    for start in 0..entries.len() {
        let mut keys = Vec::new();
        for (end, entry) in entries.iter().enumerate().skip(start) {
            let [key, colon, values @ ..] = *entry else {
                break;
            };
            if !matches!(key.kind(), "string_literal" | "raw_string_literal")
                || colon.kind() != ":"
                || values.is_empty()
            {
                break;
            }
            let Some(key) = value(&head[key.byte_range()]) else {
                break;
            };
            keys.push(key);
            let first = entries[start][0].start_byte();
            let last = values.last()?.end_byte();
            let range = if start > 0 {
                entries[start - 1].last()?.end_byte()..last
            } else if end + 1 < entries.len() {
                first..entries[end + 1].first()?.start_byte()
            } else {
                break;
            };
            if range.len() > extra {
                break;
            }
            if range.len() == extra
                && old.starts_with(&head[..range.start])
                && old.ends_with(&head[range.end..])
            {
                return Some(keys);
            }
        }
    }
    None
}

fn object_extension(parser: &mut Parser, old: &Hit, head: &Hit) -> Option<Vec<String>> {
    let (name, _) = old.text.split_once(' ')?;
    if !matches!(name, "assert_eq" | "prop_assert_eq") || head.text.len() <= old.text.len() {
        return None;
    }
    let old = format!("m!{{{}}}", old.text);
    let head = format!("m!{{{}}}", head.text);
    let tree = parser.parse(&head, None)?;
    if tree.root_node().has_error() {
        return None;
    }
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if node.kind() == "token_tree"
            && head[node.byte_range()].starts_with('{')
            && head[..node.start_byte()].ends_with(" json ! ( ")
            && let Some(keys) = inserted_keys(&old, &head, node)
        {
            return Some(keys);
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return None;
            }
        }
    }
}

pub(super) fn pair_update(
    old: &Hit,
    heads: &mut Vec<&Hit>,
    base_asserts: usize,
    head_asserts: usize,
) -> Option<LiteralUpdate> {
    let mut parser = parser()?;
    let old_shape = old
        .text
        .contains('"')
        .then(|| shape(&mut parser, old))
        .flatten();
    let (index, change) = heads.iter().enumerate().find_map(|(index, head)| {
        if !old.guards.iter().all(|g| head.guards.contains(g))
            || !head.guards.iter().all(|g| old.guards.contains(g))
        {
            return None;
        }
        if let Some((mask, values)) = &old_shape
            && let Some((other, replacements)) = shape(&mut parser, head)
            && *mask == other
        {
            let mut changes = Vec::new();
            for (k, (old, new)) in values.iter().zip(replacements).enumerate() {
                if *old == new {
                    continue;
                }
                if word_count(&new) < word_count(old) && !exact_argument(mask, k) {
                    return None;
                }
                changes.push((old.clone(), new));
            }
            return (!changes.is_empty()).then_some((index, Change::Literals(changes)));
        }
        object_extension(&mut parser, old, head).map(|keys| (index, Change::AddedKeys(keys)))
    })?;
    heads.remove(index);
    Some(LiteralUpdate {
        change,
        base_asserts,
        head_asserts,
    })
}

fn fragments(value: &str, out: &mut HashSet<String>) {
    let mut text = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '{' | '}') && chars.next_if_eq(&c).is_some() {
            text.push(c);
        } else if c == '{' && chars.clone().any(|c| c == '}') {
            if !text.is_empty() {
                out.insert(std::mem::take(&mut text));
            }
            chars.by_ref().find(|&c| c == '}');
        } else {
            text.push(c);
        }
    }
    if !text.is_empty() {
        out.insert(text);
    }
}

fn produced(value: &str, fragments: &HashSet<String>) -> bool {
    if value.trim().is_empty() {
        return false;
    }
    let mut reachable = vec![false; value.len() + 1];
    for f in fragments {
        for (i, c) in f.char_indices() {
            if f[i..]
                .strip_prefix(value)
                .is_some_and(|tail| !tail.contains(char::is_alphanumeric))
            {
                return true;
            }
            if value.starts_with(&f[i..]) {
                reachable[f.len() - i] = true;
            }
            if c.is_alphanumeric() {
                break;
            }
        }
    }
    let digits = value.bytes().take_while(u8::is_ascii_digit).count();
    for (i, c) in value.char_indices() {
        if reachable[i] && c.is_ascii_digit() {
            reachable[i + 1] = true;
        }
        if !reachable[i] && i > digits {
            continue;
        }
        let rest = &value[i..];
        for f in fragments {
            if f.strip_prefix(rest)
                .is_some_and(|tail| !tail.contains(char::is_alphanumeric))
            {
                return true;
            }
            if rest.starts_with(f) {
                reachable[i + f.len()] = true;
            }
        }
    }
    reachable[value.len()]
}

fn added_lines(since: &str) -> R<HashMap<String, Vec<Range<usize>>>> {
    let patch = git::git(&[
        "diff",
        "--raw",
        "-z",
        "-p",
        "-U0",
        "--inter-hunk-context=0",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-relative",
        since,
        "--",
        ":/",
    ])?;
    let mut ranges = HashMap::<String, Vec<Range<usize>>>::new();
    if patch.is_empty() {
        return Ok(ranges);
    }
    let invalid = || Fail::Failed("incomplete git patch".into());
    let (raw, diff) = patch.split_once("\0\0").ok_or_else(invalid)?;
    let mut fields = raw.split('\0');
    let mut file = "";
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            let status = fields
                .next()
                .and_then(|s| s.split_whitespace().last())
                .ok_or_else(invalid)?;
            file = fields.next().ok_or_else(invalid)?;
            if status.starts_with(['R', 'C']) {
                file = fields.next().ok_or_else(invalid)?;
            }
        } else if line.starts_with("@@ ") {
            let range = line
                .split_whitespace()
                .nth(2)
                .and_then(|s| s.strip_prefix('+'))
                .ok_or_else(invalid)?;
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            let start: usize = start.parse().map_err(|_| invalid())?;
            let count: usize = count.parse().map_err(|_| invalid())?;
            if count > 0 {
                let row = start.checked_sub(1).ok_or_else(invalid)?;
                ranges
                    .entry(file.to_owned())
                    .or_default()
                    .push(row..row + count);
            }
        }
    }
    if fields.next().is_some() {
        return Err(invalid());
    }
    Ok(ranges)
}

pub(super) struct Production {
    sources: Vec<String>,
    fragments: HashSet<String>,
}

impl Production {
    pub(super) fn load<'a>(
        since: &str,
        root: &Path,
        files: impl Iterator<Item = &'a String>,
    ) -> R<Self> {
        let added = added_lines(since)?;
        let mut sources = Vec::new();
        let mut pieces = HashSet::new();
        let failed = || Fail::Failed("could not parse production strings".into());
        let mut parser = parser().ok_or_else(failed)?;
        for path in files.filter(|p| p.ends_with(".rs") && !TEST_PATH.is_match(p)) {
            let whole = match std::fs::read_to_string(root.join(path)) {
                Ok(source) => source,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Fail::Failed(e.to_string())),
            };
            let mut source = whole.clone();
            if let Some(at) = source.find("#[cfg(test)]") {
                source.truncate(source[..at].rfind('\n').map_or(0, |i| i + 1));
            }
            if let Some(rows) = added.get(path) {
                visit_strings(&mut parser, &source, |node| {
                    let start = node.start_position().row;
                    let end = node.end_position().row;
                    if rows.iter().any(|r| r.contains(&start) && r.contains(&end))
                        && let Some(value) = value(&source[node.byte_range()])
                    {
                        fragments(&value, &mut pieces);
                    }
                })
                .ok_or_else(failed)?;
            }
            sources.push(whole);
        }
        Ok(Self {
            sources,
            fragments: pieces,
        })
    }

    pub(super) fn reason(&self, update: &LiteralUpdate) -> Option<String> {
        let changes = match &update.change {
            Change::AddedKeys(keys) => {
                return keys
                    .iter()
                    .all(|key| self.fragments.contains(key))
                    .then(|| {
                        format!(
                            "the expected object gains keys production now emits ({})",
                            keys.join(", ")
                        )
                    });
            }
            Change::Literals(changes) => changes,
        };
        let mut pairs = Vec::new();
        let short = |s: &str| s.chars().take(60).collect::<String>();
        for (old, new) in changes {
            if self.sources.iter().any(|s| s.contains(old)) || !produced(new, &self.fragments) {
                return None;
            }
            pairs.push(format!("{} -> {}", short(old), short(new)));
        }
        Some(format!(
            "the expected text tracks production strings this change rewrote ({})",
            pairs.join(", ")
        ))
    }
}
