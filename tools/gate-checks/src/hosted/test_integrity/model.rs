use super::git::{self, Fail, R};
use super::json::{self, J};
use crate::py;
use regex::Regex;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tree_sitter::{Node, ParseOptions, Parser, Tree};

pub type Guard = Vec<String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub text: String,
    pub line: String,
    pub guards: Vec<Guard>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    pub file: String,
    pub module: String,
    pub name: String,
    pub test: bool,
    pub cfgs: Vec<String>,
    pub method: bool,
    pub receiver: bool,
    pub params: Vec<Option<String>>,
    pub on: bool,
    pub ignore: Option<String>,
    pub panic: Option<(String, String)>,
    pub asserts: Vec<Hit>,
    pub calls: Vec<Hit>,
    pub body: String,
    pub line: String,
}

#[derive(Clone, Debug)]
pub struct ModDecl {
    rel: Vec<String>,
    name: String,
    path: Option<String>,
    cfgs: Vec<String>,
    alternates: Vec<(String, String)>,
}

pub const ASSERT_MACROS: [&str; 7] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_matches",
    "prop_assert",
    "prop_assert_eq",
    "prop_assert_ne",
];
const TEST_ATTRS: [&str; 4] = ["test", "tokio::test", "rstest", "test_case"];
const KNOWN_CFG: [&str; 26] = [
    "test",
    "unix",
    "windows",
    "debug_assertions",
    "miri",
    "loom",
    "fuzzing",
    "doc",
    "doctest",
    "target_os",
    "target_family",
    "target_arch",
    "target_env",
    "target_vendor",
    "target_endian",
    "target_pointer_width",
    "target_has_atomic",
    "panic",
    "feature",
    "coverage",
    "coverage_nightly",
    "kani",
    "proc_macro",
    "overflow_checks",
    "clippy",
    "docsrs",
];
const EAGER_EXTRA: [&str; 16] = [
    "vec",
    "format",
    "format_args",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "matches",
    "dbg",
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "proptest",
];
const DIVERGING_MACROS: [&str; 4] = ["panic", "todo", "unimplemented", "unreachable"];
const TWO_OPERANDS: [&str; 5] = [
    "assert_eq",
    "assert_ne",
    "prop_assert_eq",
    "prop_assert_ne",
    "assert_matches",
];
const INVOKERS: [&str; 33] = [
    "for_each",
    "try_for_each",
    "fold",
    "try_fold",
    "any",
    "all",
    "find",
    "find_map",
    "position",
    "rposition",
    "retain",
    "retain_mut",
    "sort_by",
    "sort_by_key",
    "sort_unstable_by",
    "sort_unstable_by_key",
    "max_by",
    "max_by_key",
    "min_by",
    "min_by_key",
    "reduce",
    "partition",
    "unwrap_or_else",
    "map_or_else",
    "map_or",
    "or_else",
    "and_then",
    "get_or_insert_with",
    "or_insert_with",
    "or_insert_with_key",
    "spawn",
    "scope",
    "catch_unwind",
];
const LAZY: [&str; 12] = [
    "map",
    "filter",
    "filter_map",
    "flat_map",
    "inspect",
    "take_while",
    "skip_while",
    "map_while",
    "scan",
    "from_fn",
    "repeat_with",
    "successors",
];
const CONSUMERS: [&str; 24] = [
    "collect",
    "count",
    "sum",
    "product",
    "last",
    "nth",
    "for_each",
    "try_for_each",
    "fold",
    "try_fold",
    "any",
    "all",
    "find",
    "find_map",
    "position",
    "max",
    "min",
    "max_by",
    "min_by",
    "max_by_key",
    "min_by_key",
    "reduce",
    "partition",
    "unzip",
];
const DEAD_CONDITIONS: [&str; 2] = ["false", "!true"];

fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("{e}"))
}

static EXIT_CALL: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"^(?:(?:(?:::)?std::)?(?:process::exit|panic::(?:panic_any|resume_unwind)))$")
});
static CRATE_ROOT: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"^(?:src/(?:lib|main)\.rs|build\.rs|src/bin/[^/]+\.rs|src/bin/[^/]+/main\.rs",
        r"|(?:tests|benches|examples)/[^/]+\.rs|(?:tests|benches|examples)/[^/]+/main\.rs)$"
    ))
});
static MOD_WORD: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"(?-u:\b)mod(?-u:\b)").unwrap_or_else(|e| panic!("{e}"))
});

pub fn is_assert(name: &str) -> bool {
    ASSERT_MACROS.contains(&name)
}

pub fn is_eager(name: &str) -> bool {
    is_assert(name) || EAGER_EXTRA.contains(&name)
}

pub fn no_space(s: &str) -> String {
    s.chars().filter(|c| !py::is_space(*c)).collect()
}

fn mid(s: &str) -> String {
    let mut chars = s.chars();
    chars.next();
    chars.next_back();
    chars.as_str().to_string()
}

fn with(guards: &[Guard], extra: &[Guard]) -> Vec<Guard> {
    let mut out = guards.to_vec();
    out.extend_from_slice(extra);
    out
}

fn guard(parts: &[&str]) -> Guard {
    parts.iter().map(|s| (*s).to_string()).collect()
}

pub fn cfg_value(expr: &str, known: &HashSet<String>, strict: bool, test: bool) -> Option<bool> {
    let tokens: Vec<String> = py::finds(
        crate::re!(r#"\s*(?:[A-Za-z_][A-Za-z0-9_]*|"(?:[^"\\]|\\.)*"|[(),=])"#),
        expr,
        0,
    )
    .iter()
    .map(|m| py::strip(&m[0]).to_string())
    .collect();
    let mut pos = 0;
    predicate(&tokens, &mut pos, known, strict, test)
        .ok()
        .flatten()
}

fn predicate(
    tokens: &[String],
    pos: &mut usize,
    known: &HashSet<String>,
    strict: bool,
    test: bool,
) -> Result<Option<bool>, ()> {
    let name = tokens.get(*pos).ok_or(())?.as_str();
    *pos += 1;
    if tokens.get(*pos).map(String::as_str) == Some("(") {
        *pos += 1;
        let mut values = Vec::new();
        while tokens.get(*pos).ok_or(())? != ")" {
            values.push(predicate(tokens, pos, known, strict, test)?);
            if tokens.get(*pos).ok_or(())? == "," {
                *pos += 1;
            }
        }
        *pos += 1;
        return Ok(match name {
            "any" if values.contains(&Some(true)) => Some(true),
            "any" if values.iter().all(|v| *v == Some(false)) => Some(false),
            "all" if values.contains(&Some(false)) => Some(false),
            "all" if values.iter().all(|v| *v == Some(true)) => Some(true),
            "not" if values.len() == 1 => values[0].map(|v| !v),
            _ => None,
        });
    }
    if tokens.get(*pos).map(String::as_str) == Some("=") {
        *pos += 2;
    } else if name == "test" && test {
        return Ok(Some(true));
    }
    Ok(if known.contains(name) || !strict {
        None
    } else {
        Some(false)
    })
}

#[derive(Clone)]
pub struct Side {
    pub strict: bool,
    pub known: HashSet<String>,
}

impl Side {
    pub fn new(strict: bool) -> Side {
        Side {
            strict,
            known: KNOWN_CFG.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    pub fn state(&self, cfgs: &[String], test: bool) -> Option<bool> {
        let values: Vec<Option<bool>> = cfgs
            .iter()
            .map(|c| cfg_value(c, &self.known, self.strict, test))
            .collect();
        if values.contains(&Some(false)) {
            Some(false)
        } else if values.iter().all(|v| *v == Some(true)) {
            Some(true)
        } else {
            None
        }
    }
}

struct Src<'a> {
    b: &'a [u8],
    exits: OnceCell<HashSet<String>>,
}

type Attr<'t> = (String, String, Node<'t>);

fn kids<'t>(n: Node<'t>) -> Vec<Node<'t>> {
    let mut c = n.walk();
    n.children(&mut c).collect()
}

fn named<'t>(n: Node<'t>) -> Vec<Node<'t>> {
    let mut c = n.walk();
    n.named_children(&mut c).collect()
}

fn field<'t>(n: Node<'t>, name: &str) -> Option<Node<'t>> {
    n.child_by_field_name(name)
}

fn nodes<'t>(node: Node<'t>, kind: &str) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(cur) = stack.pop() {
        if cur.kind() == kind {
            out.push(cur);
        }
        stack.extend(
            kids(cur)
                .into_iter()
                .filter(|c| c.kind() != "function_item"),
        );
    }
    out
}

fn ancestors<'t>(node: Node<'t>, top: Node<'t>) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut cur = node.parent();
    while let Some(c) = cur {
        if c == top {
            break;
        }
        out.push(c);
        cur = c.parent();
    }
    out
}

fn inside_closure(node: Node) -> bool {
    nodes(node, "return_expression").into_iter().all(|r| {
        ancestors(r, node)
            .iter()
            .any(|p| p.kind() == "closure_expression")
    })
}

impl Src<'_> {
    fn text(&self, n: Node) -> String {
        let end = n.end_byte().min(self.b.len());
        let start = n.start_byte().min(end);
        String::from_utf8_lossy(&self.b[start..end]).into_owned()
    }

    fn line(&self, n: Node) -> String {
        let at = n.start_byte().min(self.b.len());
        let start = self.b[..at]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |i| i + 1);
        let end = self.b[at..]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(self.b.len(), |i| i + at);
        let text = String::from_utf8_lossy(&self.b[start..end]);
        py::strip(&text).chars().take(80).collect()
    }

    fn attr(&self, item: Node) -> (String, String) {
        let Some(attr) = named(item).into_iter().find(|c| c.kind() == "attribute") else {
            return (String::new(), String::new());
        };
        let Some(first) = named(attr).into_iter().next() else {
            return (String::new(), String::new());
        };
        let args = field(attr, "arguments").map_or_else(String::new, |a| self.text(a));
        (self.text(first), args)
    }

    fn attrs<'t>(&self, node: Node<'t>) -> Vec<Attr<'t>> {
        leading_attrs(node)
            .into_iter()
            .map(|a| {
                let (name, args) = self.attr(a);
                (name, args, a)
            })
            .collect()
    }

    fn macro_name(&self, node: Node) -> String {
        field(node, "macro").map_or_else(String::new, |m| {
            let text = self.text(m);
            text.rsplit("::").next().unwrap_or("").to_string()
        })
    }

    fn inner_cfgs(&self, container: Node) -> Vec<String> {
        named(container)
            .into_iter()
            .filter(|c| c.kind() == "inner_attribute_item")
            .filter_map(|c| {
                let (name, args) = self.attr(c);
                (name == "cfg").then(|| mid(&args))
            })
            .collect()
    }

    fn norm(&self, node: Node) -> String {
        let mut tokens: Vec<String> = Vec::new();
        let mut stack = vec![node];
        while let Some(cur) = stack.pop() {
            let kind = cur.kind();
            if kind == "line_comment" || kind == "block_comment" {
                continue;
            }
            if cur.child_count() == 0 || kind.ends_with("string_literal") || kind == "char_literal"
            {
                tokens.push(self.text(cur));
            } else {
                stack.extend(kids(cur).into_iter().rev());
            }
        }
        let keep: Vec<&str> = tokens
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                !(*t == ","
                    && tokens
                        .get(i + 1)
                        .is_some_and(|n| n == ")" || n == "]" || n == "}"))
            })
            .map(|(_, t)| t.as_str())
            .collect();
        keep.join(" ")
    }

    fn exits(&self) -> &HashSet<String> {
        self.exits.get_or_init(|| {
            let text = String::from_utf8_lossy(self.b);
            let mut found = HashSet::new();
            let uses = py::finds(
                crate::re!(
                    r"\buse\s+(?:::)?std::(?:process|panic)::(?:\{([^}]*)\}|(\w+(?:\s+as\s+\w+)?)\s*;)"
                ),
                &text,
                0,
            );
            for caps in uses {
                let group = caps.get(1).map_or("", |m| m.as_str());
                let single = caps.get(2).map_or("", |m| m.as_str());
                let hay = if group.is_empty() { single } else { group };
                for m in py::finds(
                    crate::re!(r"\b(exit|panic_any|resume_unwind)(?:\s+as\s+(\w+))?\b"),
                    hay,
                    0,
                ) {
                    let alias = m.get(2).map_or("", |a| a.as_str());
                    let name = if alias.is_empty() { &m[1] } else { alias };
                    found.insert(name.to_string());
                }
            }
            found
        })
    }

    fn diverges(&self, statement: Node) -> bool {
        let mut node = Some(statement);
        if statement.kind() == "expression_statement" {
            node = named(statement).into_iter().next();
        } else if statement.kind() == "let_declaration" {
            node = field(statement, "value");
        }
        let Some(node) = node else {
            return false;
        };
        match node.kind() {
            "return_expression" => return true,
            "macro_invocation" => {
                return DIVERGING_MACROS.contains(&self.macro_name(node).as_str());
            }
            "block" => return named(node).into_iter().any(|c| self.diverges(c)),
            "if_expression" => {
                let then = field(node, "consequence");
                let alt = field(node, "alternative");
                let cond = field(node, "condition");
                let branch = alt.and_then(|a| named(a).into_iter().next());
                return then.is_some_and(|t| self.diverges(t))
                    && ((cond.is_some_and(|c| py::strip(&self.text(c)) == "true")
                        && alt.is_none())
                        || branch.is_some_and(|b| self.diverges(b)));
            }
            _ => {}
        }
        let callee = if node.kind() == "call_expression" {
            field(node, "function")
        } else {
            None
        };
        let written = callee.map_or_else(String::new, |c| no_space(&self.text(c)));
        !written.is_empty() && (EXIT_CALL.is_match(&written) || self.exits().contains(&written))
    }

    fn param_name(&self, param: Node) -> Option<String> {
        let mut pattern = field(param, "pattern");
        if let Some(p) = pattern
            && p.kind() == "mut_pattern"
            && let Some(first) = named(p).into_iter().next()
        {
            pattern = Some(first);
        }
        pattern
            .filter(|p| p.kind() == "identifier")
            .map(|p| self.text(p))
    }

    fn free_function<'t>(&self, callee: Option<Node<'t>>) -> Option<Node<'t>> {
        let mut callee = callee;
        if let Some(c) = callee
            && c.kind() == "generic_function"
        {
            callee = field(c, "function");
        }
        if let Some(c) = callee
            && c.kind() == "scoped_identifier"
            && !crate::re!(r"(^|::)[A-Z<]").is_match(&self.text(c))
        {
            callee = field(c, "name");
        }
        callee.filter(|c| c.kind() == "identifier")
    }

    fn closure_guard(&self, closure: Node, invoked: &HashSet<String>) -> Vec<Guard> {
        let mut closure = closure;
        let mut parent = closure.parent();
        while let Some(p) = parent
            && p.kind() == "parenthesized_expression"
        {
            closure = p;
            parent = p.parent();
        }
        let Some(parent) = parent else {
            return vec![guard(&["closure", ""])];
        };
        if parent.kind() == "call_expression" && field(parent, "function") == Some(closure) {
            return Vec::new();
        }
        if parent.kind() == "let_declaration"
            && let Some(pattern) = field(parent, "pattern")
            && pattern.kind() == "identifier"
            && invoked.contains(&self.text(pattern))
        {
            return Vec::new();
        }
        if parent.kind() == "arguments"
            && let Some(call) = parent.parent()
        {
            let runs = self.runs(call);
            if runs.is_empty() {
                return vec![vec!["closure".into(), self.callee_name(call)]];
            }
            let mut g = vec!["runs".to_string()];
            g.extend(runs);
            return vec![g];
        }
        vec![guard(&["closure", ""])]
    }

    fn callee_name(&self, call: Node) -> String {
        let mut callee = field(call, "function");
        if let Some(c) = callee
            && c.kind() == "generic_function"
        {
            callee = field(c, "function");
        }
        let Some(callee) = callee else {
            return String::new();
        };
        if callee.kind() == "field_expression" {
            return field(callee, "field").map_or_else(String::new, |f| self.text(f));
        }
        let text = self.text(callee);
        py::strip(text.rsplit("::").next().unwrap_or("")).to_string()
    }

    fn signature(&self, call: Node) -> String {
        let mut callee = field(call, "function");
        if let Some(c) = callee
            && c.kind() == "generic_function"
        {
            callee = field(c, "function");
        }
        let count = field(call, "arguments").map_or(0, |a| named(a).len());
        let dot = if callee.is_some_and(|c| c.kind() == "field_expression") {
            "."
        } else {
            ""
        };
        format!("{dot}{}/{count}", self.callee_name(call))
    }

    fn runs(&self, call: Node) -> Vec<String> {
        if call.kind() != "call_expression" {
            return Vec::new();
        }
        let name = self.callee_name(call);
        if INVOKERS.contains(&name.as_str()) {
            return vec![self.signature(call)];
        }
        if !LAZY.contains(&name.as_str()) {
            return Vec::new();
        }
        let mut node = call;
        loop {
            let Some(parent) = node.parent() else {
                return Vec::new();
            };
            match parent.kind() {
                "field_expression" => {
                    let mut up = parent.parent();
                    if let Some(u) = up
                        && u.kind() == "generic_function"
                    {
                        up = u.parent();
                    }
                    let Some(up) = up.filter(|u| u.kind() == "call_expression") else {
                        return Vec::new();
                    };
                    if CONSUMERS.contains(&self.callee_name(up).as_str()) {
                        return vec![self.signature(call), self.signature(up)];
                    }
                    node = up;
                }
                "for_expression" => {
                    return if field(parent, "value") == Some(node) {
                        vec![self.signature(call), "for".into()]
                    } else {
                        Vec::new()
                    };
                }
                "arguments" if parent.parent().is_some() => {
                    let outer = parent.parent().unwrap_or(parent);
                    let consumer = self.callee_name(outer);
                    return if CONSUMERS.contains(&consumer.as_str()) || consumer == "extend" {
                        vec![self.signature(call), self.signature(outer)]
                    } else {
                        Vec::new()
                    };
                }
                _ => return Vec::new(),
            }
        }
    }

    fn early_return(&self, statement: Node) -> Vec<Guard> {
        let node = if statement.kind() == "expression_statement" {
            named(statement).into_iter().next().unwrap_or(statement)
        } else {
            statement
        };
        if node.kind() == "if_expression"
            && field(node, "alternative").is_none()
            && let (Some(then), Some(cond)) = (field(node, "consequence"), field(node, "condition"))
            && !nodes(then, "return_expression").is_empty()
            && !inside_closure(then)
        {
            return vec![vec!["unless".into(), self.norm(cond)]];
        }
        let span = &self.b
            [statement.start_byte().min(self.b.len())..statement.end_byte().min(self.b.len())];
        if span.windows(6).any(|w| w == b"return")
            && nodes(statement, "return")
                .into_iter()
                .any(|r| r.parent().is_some_and(|p| p.kind() == "token_tree"))
        {
            return vec![vec!["macro-return".into(), self.norm(statement)]];
        }
        if node.kind() == "let_declaration"
            && let Some(alt) = field(node, "alternative")
            && !nodes(alt, "return_expression").is_empty()
            && !inside_closure(alt)
        {
            let pattern = field(node, "pattern").map_or_else(String::new, |p| self.norm(p));
            let value = field(node, "value").map_or_else(String::new, |v| self.norm(v));
            return vec![vec!["let-else".into(), format!("{pattern} = {value}")]];
        }
        Vec::new()
    }

    fn whole_macro(&self, part: &[Node]) -> bool {
        let mut part = part;
        if part.first().is_some_and(|t| t.kind() == "&") {
            part = &part[1..];
        }
        while part.len() >= 2 && part[0].kind() == "identifier" && part[1].kind() == "::" {
            part = &part[2..];
        }
        part.len() == 3
            && part[0].kind() == "identifier"
            && part[1].kind() == "!"
            && part[2].kind() == "token_tree"
            && is_eager(&self.text(part[0]))
    }

    fn parts(&self, owner: &str, kids: &[Node]) -> Vec<Vec<Guard>> {
        let mut out = vec![Vec::new(); kids.len()];
        if !is_eager(owner) || kids.len() < 2 {
            return out;
        }
        let (mut segment, mut start) = (0, 1);
        for i in 1..kids.len() {
            if kids[i].kind() != "," && i != kids.len() - 1 {
                continue;
            }
            let part = &kids[start.min(i)..i];
            let operands = if TWO_OPERANDS.contains(&owner) { 2 } else { 1 };
            let g = if is_assert(owner) && segment >= operands {
                Some(guard(&["message", owner]))
            } else if self.whole_macro(part) || part.is_empty() {
                None
            } else {
                Some(guard(&["macro", owner]))
            };
            for slot in out.iter_mut().take(i).skip(start) {
                *slot = g.clone().into_iter().collect();
            }
            segment += 1;
            start = i + 1;
        }
        out
    }

    fn scan(&self, node: Node, side: &Side, bound: &[String]) -> R<(Vec<Hit>, Vec<Hit>)> {
        let mut found: Vec<Hit> = Vec::new();
        let mut calls: Vec<(Hit, bool)> = Vec::new();
        let invoked: HashSet<String> = nodes(node, "call_expression")
            .into_iter()
            .filter_map(|c| field(c, "function"))
            .filter(|f| f.kind() == "identifier")
            .map(|f| self.text(f))
            .collect();
        let params: HashSet<String> = bound.iter().cloned().collect();
        let mut bound: HashSet<String> = HashSet::new();
        let mut stack: Vec<(Node, Vec<Guard>)> = vec![(node, Vec::new())];
        while let Some((cur, guards)) = stack.pop() {
            git::tick()?;
            let kind = cur.kind();
            if matches!(
                kind,
                "line_comment" | "block_comment" | "char_literal" | "function_item"
            ) || kind.ends_with("string_literal")
            {
                continue;
            }
            let pattern = field(
                cur,
                if kind == "closure_expression" {
                    "parameters"
                } else {
                    "pattern"
                },
            );
            if let Some(p) = pattern {
                bound.extend(nodes(p, "identifier").into_iter().map(|n| self.text(n)));
            }
            if kind == "if_expression" {
                let cond = field(cur, "condition");
                let alt = field(cur, "alternative");
                let then = field(cur, "consequence");
                let (Some(cond), Some(then)) = (cond, then) else {
                    stack.extend(kids(cur).into_iter().map(|c| (c, guards.clone())));
                    continue;
                };
                let key = self.norm(cond);
                if !DEAD_CONDITIONS.contains(&no_space(&self.text(cond)).as_str()) {
                    stack.push((cond, guards.clone()));
                    stack.push((then, with(&guards, &[vec!["if".into(), key.clone()]])));
                }
                if let Some(alt) = alt {
                    stack.push((alt, with(&guards, &[vec!["else".into(), key]])));
                }
                continue;
            }
            let op = if kind == "binary_expression" {
                field(cur, "operator")
            } else {
                None
            };
            if let Some(op) = op
                && (op.kind() == "&&" || op.kind() == "||")
            {
                let left = field(cur, "left");
                let right = field(cur, "right");
                let key = left.map_or_else(String::new, |l| self.norm(l));
                if let Some(l) = left {
                    stack.push((l, guards.clone()));
                }
                if let Some(r) = right {
                    stack.push((r, with(&guards, &[vec![op.kind().into(), key]])));
                }
                continue;
            }
            if kind == "match_expression" {
                let value = field(cur, "value");
                let body = field(cur, "body");
                let key = value.map_or_else(String::new, |v| self.norm(v));
                for arm in body.map(named).unwrap_or_default() {
                    let pat = field(arm, "pattern").map_or_else(String::new, |p| self.norm(p));
                    stack.push((
                        arm,
                        with(&guards, &[vec!["match".into(), key.clone(), pat]]),
                    ));
                }
                if let Some(v) = value {
                    stack.push((v, guards.clone()));
                }
                continue;
            }
            if matches!(
                kind,
                "for_expression" | "while_expression" | "loop_expression"
            ) {
                let body = field(cur, "body");
                for c in named(cur) {
                    if Some(c) != body {
                        stack.push((c, guards.clone()));
                    }
                }
                if let Some(b) = body {
                    let head =
                        field(cur, "pattern").map_or_else(|| kind.to_string(), |p| self.norm(p));
                    stack.push((b, with(&guards, &[vec!["loop".into(), head]])));
                }
                continue;
            }
            if kind == "closure_expression" {
                if let Some(b) = field(cur, "body") {
                    stack.push((b, with(&guards, &self.closure_guard(cur, &invoked))));
                }
                continue;
            }
            if kind == "block" {
                let mut off = false;
                let mut extra: Vec<Guard> = Vec::new();
                for child in named(cur) {
                    if child.kind() == "attribute_item" {
                        let (name, args) = self.attr(child);
                        off = off
                            || (name == "cfg" && side.state(&[mid(&args)], false) == Some(false));
                        continue;
                    }
                    if !off {
                        stack.push((child, with(&guards, &extra)));
                    }
                    off = false;
                    if self.diverges(child) {
                        break;
                    }
                    extra.extend(self.early_return(child));
                }
                continue;
            }
            if kind == "call_expression"
                && let Some(callee) = self.free_function(field(cur, "function"))
            {
                calls.push((
                    Hit {
                        text: self.text(callee),
                        line: self.line(cur),
                        guards: guards.clone(),
                    },
                    false,
                ));
            }
            let runs = match cur.parent() {
                Some(p) if kind == "arguments" => self.runs(p),
                _ => Vec::new(),
            };
            if !runs.is_empty() {
                let mut g = vec!["runs".to_string()];
                g.extend(runs);
                for c in named(cur) {
                    if let Some(n) = self.free_function(Some(c)) {
                        calls.push((
                            Hit {
                                text: self.text(n),
                                line: self.line(c),
                                guards: with(&guards, std::slice::from_ref(&g)),
                            },
                            n == c,
                        ));
                    }
                }
            }
            if kind == "macro_invocation" {
                let name = self.macro_name(cur);
                let all = kids(cur);
                let tree = all.iter().find(|c| c.kind() == "token_tree");
                if is_assert(&name)
                    && let Some(tree) = tree
                {
                    found.push(Hit {
                        text: format!("{name} {}", self.norm(*tree)),
                        line: self.line(cur),
                        guards: with(&guards, &[guard(&["eager", &name])]),
                    });
                }
                let tag = if is_eager(&name) { "eager" } else { "macro" };
                for c in all {
                    stack.push((c, with(&guards, &[guard(&[tag, &name])])));
                }
                continue;
            }
            if kind == "token_tree" {
                let ks = kids(cur);
                let before = cur.prev_sibling();
                let owner = match cur.parent() {
                    Some(p) if p.kind() == "macro_invocation" => self.macro_name(p),
                    _ => match before {
                        Some(b)
                            if b.kind() == "!"
                                && b.prev_sibling().is_some_and(|x| x.kind() == "identifier") =>
                        {
                            b.prev_sibling().map_or_else(String::new, |x| self.text(x))
                        }
                        _ => String::new(),
                    },
                };
                let extra = self.parts(&owner, &ks);
                let mut inner: HashMap<usize, Vec<Guard>> = HashMap::new();
                for i in 0..ks.len().saturating_sub(2) {
                    if ks[i].kind() == "identifier"
                        && ks[i + 1].kind() == "!"
                        && ks[i + 2].kind() == "token_tree"
                    {
                        let name = self.text(ks[i]);
                        if is_assert(&name) {
                            let mut g = with(&guards, &extra[i]);
                            g.push(guard(&["eager", &name]));
                            found.push(Hit {
                                text: format!("{name} {}", self.norm(ks[i + 2])),
                                line: self.line(ks[i]),
                                guards: g,
                            });
                        }
                        let tag = if is_eager(&name) { "eager" } else { "macro" };
                        let mut g = with(&guards, &extra[i + 2]);
                        g.push(guard(&[tag, &name]));
                        inner.insert(i + 2, g);
                    }
                }
                for (i, c) in ks.into_iter().enumerate() {
                    let g = inner.remove(&i).unwrap_or_else(|| with(&guards, &extra[i]));
                    stack.push((c, g));
                }
                continue;
            }
            stack.extend(kids(cur).into_iter().map(|c| (c, guards.clone())));
        }
        let calls = calls
            .into_iter()
            .filter(|(c, bare)| !bare || !(bound.contains(&c.text) || params.contains(&c.text)))
            .map(|(c, _)| c)
            .collect();
        Ok((found, calls))
    }
}

fn leading_attrs(node: Node) -> Vec<Node> {
    let mut out = Vec::new();
    let mut sib = node.prev_sibling();
    while let Some(s) = sib
        && matches!(
            s.kind(),
            "attribute_item" | "line_comment" | "block_comment"
        )
    {
        if s.kind() == "attribute_item" {
            out.push(s);
        }
        sib = s.prev_sibling();
    }
    out.reverse();
    out
}

fn attr_cfgs(attrs: &[Attr]) -> Vec<String> {
    attrs
        .iter()
        .filter(|(name, _, _)| name == "cfg")
        .map(|(_, args, _)| mid(args))
        .collect()
}

type Classified<'t> = (
    Option<Node<'t>>,
    Option<Node<'t>>,
    Option<(String, Node<'t>)>,
);

fn classify<'t>(attrs: &[Attr<'t>]) -> Classified<'t> {
    let (mut test, mut ignore, mut panic) = (None, None, None);
    for (name, args, node) in attrs {
        if name == "ignore" || (name == "cfg_attr" && crate::re!(r"\bignore\b").is_match(args)) {
            ignore = Some(*node);
        } else if name == "should_panic" {
            panic = Some((no_space(args), *node));
        } else if TEST_ATTRS.contains(&name.as_str()) || name.ends_with("::test") {
            test = Some(*node);
        }
    }
    (test, ignore, panic)
}

pub fn py_join(parts: &[&str]) -> String {
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i == 0 || p.starts_with('/') {
            out = (*p).to_string();
        } else if out.is_empty() || out.ends_with('/') {
            out.push_str(p);
        } else {
            out.push('/');
            out.push_str(p);
        }
    }
    out
}

pub fn dirname(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => {
            let head = &path[..=i];
            let trimmed = head.trim_end_matches('/');
            if trimmed.is_empty() { head } else { trimmed }
        }
        None => "",
    }
}

pub struct Model {
    parser: Parser,
    mods: HashMap<String, Vec<ModDecl>>,
    fns: HashMap<String, Vec<Func>>,
    pub defs: HashMap<String, Vec<(String, Vec<String>)>>,
    used: HashSet<String>,
    dirty: bool,
    cache: Option<PathBuf>,
    version: String,
}

fn strings(v: &J) -> Option<Vec<String>> {
    let J::List(items) = v else {
        return None;
    };
    items
        .iter()
        .map(|i| match i {
            J::Str(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn decl_json(d: &ModDecl) -> J {
    let list = |v: &[String]| J::List(v.iter().map(J::str).collect());
    J::List(vec![
        list(&d.rel),
        J::str(&d.name),
        J::opt_str(d.path.as_deref()),
        list(&d.cfgs),
        J::List(
            d.alternates
                .iter()
                .map(|(a, b)| J::List(vec![J::str(a), J::str(b)]))
                .collect(),
        ),
    ])
}

fn decl_from(v: &J) -> Option<ModDecl> {
    let J::List(f) = v else {
        return None;
    };
    let [rel, J::Str(name), path, cfgs, J::List(alts)] = f.as_slice() else {
        return None;
    };
    let path = match path {
        J::Null => None,
        J::Str(p) => Some(p.clone()),
        _ => return None,
    };
    let alternates = alts
        .iter()
        .map(|a| match strings(a)?.as_slice() {
            [x, y] => Some((x.clone(), y.clone())),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ModDecl {
        rel: strings(rel)?,
        name: name.clone(),
        path,
        cfgs: strings(cfgs)?,
        alternates,
    })
}

fn version() -> String {
    use sha2::{Digest, Sha256};
    let exe = std::env::current_exe()
        .and_then(std::fs::read)
        .unwrap_or_default();
    let digest = Sha256::digest(&exe);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("test-integrity mods 1 {hex}")
}

fn read_cache(path: &Path, version: &str) -> Option<HashMap<String, Vec<ModDecl>>> {
    let text = std::fs::read_to_string(path).ok()?;
    let data = json::loads(&text).ok()?;
    if data.get("version") != Some(&J::str(version)) {
        return None;
    }
    let Some(J::Obj(mods)) = data.get("mods") else {
        return None;
    };
    mods.iter()
        .map(|(oid, decls)| {
            let J::List(decls) = decls else {
                return None;
            };
            let decls = decls.iter().map(decl_from).collect::<Option<Vec<_>>>()?;
            Some((oid.clone(), decls))
        })
        .collect()
}

struct Walk<'a, 'b> {
    src: &'a Src<'b>,
    path: &'a str,
    compiled: bool,
    side: &'a Side,
    out: Vec<Func>,
}

impl Walk<'_, '_> {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        name: String,
        module: &str,
        cfgs: &[String],
        attrs: &[Attr],
        body: Option<Node>,
        at: Node,
        method: bool,
    ) -> R<()> {
        let src = self.src;
        let (test, ignore, panic) = classify(attrs);
        let cfgs: Vec<String> = cfgs
            .iter()
            .cloned()
            .chain(attr_cfgs(attrs))
            .map(|c| no_space(&c))
            .collect();
        let params = if at.kind() == "function_item" {
            field(at, "parameters")
        } else {
            None
        };
        let bound: Vec<String> = params.map_or_else(Vec::new, |p| {
            nodes(p, "identifier")
                .into_iter()
                .map(|n| src.text(n))
                .collect()
        });
        let (asserts, calls) = match body {
            Some(b) => src.scan(b, self.side, &bound)?,
            None => (Vec::new(), Vec::new()),
        };
        let on = self.compiled && self.side.state(&cfgs, test.is_some()) != Some(false);
        self.out.push(Func {
            file: self.path.to_string(),
            module: module.to_string(),
            name,
            test: test.is_some(),
            cfgs,
            method,
            receiver: params.is_some_and(|p| named(p).iter().any(|c| c.kind() == "self_parameter")),
            params: params.map_or_else(Vec::new, |p| {
                named(p)
                    .into_iter()
                    .filter(|c| c.kind() == "parameter")
                    .map(|c| src.param_name(c))
                    .collect()
            }),
            on,
            ignore: ignore.map(|n| src.line(n)),
            panic: panic.map(|(args, n)| (args, src.line(n))),
            asserts,
            calls,
            body: body.map_or_else(String::new, |b| src.norm(b)),
            line: src.line(test.unwrap_or(at)),
        });
        Ok(())
    }

    fn walk(&mut self, container: Node, module: &str, cfgs: &[String], method: bool) -> R<()> {
        let src = self.src;
        let mut cfgs = cfgs.to_vec();
        cfgs.extend(src.inner_cfgs(container));
        let mut consts = Vec::new();
        for c in named(container) {
            git::tick()?;
            let body = field(c, "body");
            match c.kind() {
                "const_item" | "static_item" => consts.push(c),
                "mod_item" if body.is_some() => {
                    let name = field(c, "name").map_or_else(String::new, |n| src.text(n));
                    let mut inner = cfgs.clone();
                    inner.extend(attr_cfgs(&src.attrs(c)));
                    self.walk(
                        body.unwrap_or(c),
                        &format!("{module}::{name}"),
                        &inner,
                        false,
                    )?;
                }
                "impl_item" | "trait_item" if body.is_some() => {
                    let mut inner = cfgs.clone();
                    inner.extend(attr_cfgs(&src.attrs(c)));
                    self.walk(body.unwrap_or(c), module, &inner, true)?;
                }
                "function_item" => {
                    let name = field(c, "name").map_or_else(String::new, |n| src.text(n));
                    self.add(name, module, &cfgs, &src.attrs(c), body, c, method)?;
                }
                "macro_invocation" if src.macro_name(c) == "proptest" => {
                    self.proptest(c, module, &cfgs)?;
                }
                _ => {}
            }
        }
        for c in consts {
            self.add(
                "<const>".into(),
                module,
                &cfgs,
                &src.attrs(c),
                Some(c),
                c,
                false,
            )?;
        }
        Ok(())
    }

    fn proptest(&mut self, node: Node, module: &str, cfgs: &[String]) -> R<()> {
        let src = self.src;
        let tree = kids(node).into_iter().find(|c| c.kind() == "token_tree");
        let ks = tree.map(kids).unwrap_or_default();
        for i in 0..ks.len().saturating_sub(1) {
            let k = ks[i];
            if src.text(k) != "fn" || ks[i + 1].kind() != "identifier" {
                continue;
            }
            let mut attrs: Vec<Attr> = Vec::new();
            let mut j = i as isize - 1;
            while j >= 1
                && ks[j as usize].kind() == "token_tree"
                && src.text(ks[j as usize - 1]) == "#"
            {
                let inner_text = mid(&src.text(ks[j as usize]));
                let inner = py::strip(&inner_text);
                let name_len = inner
                    .find(|c: char| !(c.is_ascii_alphabetic() || c == '_' || c == ':'))
                    .unwrap_or(inner.len());
                let name = inner[..name_len].to_string();
                let args = py::strip(&inner[name_len..]).to_string();
                attrs.insert(0, (name, args, ks[j as usize - 1]));
                j -= 2;
            }
            let body = ks[i + 2..]
                .iter()
                .find(|x| x.kind() == "token_tree" && src.text(**x).starts_with('{'))
                .copied();
            let name = src.text(ks[i + 1]);
            self.add(name, module, cfgs, &attrs, body, k, false)?;
        }
        Ok(())
    }
}

impl Model {
    pub fn new() -> Model {
        let mut parser = Parser::new();
        let _ = parser.set_language(&tree_sitter_rust::LANGUAGE.into());
        Model {
            parser,
            mods: HashMap::new(),
            fns: HashMap::new(),
            defs: HashMap::new(),
            used: HashSet::new(),
            dirty: false,
            cache: None,
            version: String::new(),
        }
    }

    pub fn cached(path: PathBuf) -> Model {
        let mut model = Model::new();
        model.version = version();
        if let Some(mods) = read_cache(&path, &model.version) {
            model.mods = mods;
        }
        model.cache = Some(path);
        model
    }

    pub fn save(&mut self) {
        let Some(path) = self.cache.clone() else {
            return;
        };
        let prune = self.mods.len() > 4 * self.used.len() + 2000;
        if !prune && !self.dirty {
            return;
        }
        let mut keys: Vec<&String> = self
            .mods
            .keys()
            .filter(|k| !prune || self.used.contains(*k))
            .collect();
        keys.sort();
        let mods = keys
            .into_iter()
            .map(|k| {
                let decls = self.mods[k].iter().map(decl_json).collect();
                (k.clone(), J::List(decls))
            })
            .collect();
        let data = J::Obj(vec![
            ("version".into(), J::str(&self.version)),
            ("mods".into(), J::Obj(mods)),
        ]);
        let tmp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&tmp, json::dumps(&data)))
            .and_then(|()| std::fs::rename(&tmp, &path));
        if written.is_ok() {
            self.dirty = false;
        }
        if tmp.exists() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn parse(&mut self, src: &[u8]) -> R<Tree> {
        git::tick()?;
        let len = src.len();
        let mut progress = |_: &tree_sitter::ParseState| {
            if git::remaining() {
                std::ops::ControlFlow::Continue(())
            } else {
                std::ops::ControlFlow::Break(())
            }
        };
        let options = ParseOptions::new().progress_callback(&mut progress);
        let tree =
            self.parser
                .parse_with_options(&mut |i, _| &src[i.min(len)..], None, Some(options));
        self.parser.reset();
        match tree {
            Some(t) => Ok(t),
            None => {
                git::tick()?;
                Err(Fail::Failed(
                    "ValueError: the parser returned no tree".into(),
                ))
            }
        }
    }

    pub fn functions(
        &mut self,
        path: &str,
        src: &[u8],
        compiled: bool,
        side: &Side,
    ) -> R<Vec<Func>> {
        let tree = self.parse(src)?;
        let s = Src {
            b: src,
            exits: OnceCell::new(),
        };
        let mut w = Walk {
            src: &s,
            path,
            compiled,
            side,
            out: Vec::new(),
        };
        w.walk(tree.root_node(), "", &[], false)?;
        Ok(w.out)
    }

    fn mod_decls(&mut self, src: &[u8]) -> R<Vec<ModDecl>> {
        let tree = self.parse(src)?;
        let s = Src {
            b: src,
            exits: OnceCell::new(),
        };
        let mut out = Vec::new();
        let mut stack: Vec<(Node, Vec<String>, Vec<String>)> =
            vec![(tree.root_node(), Vec::new(), Vec::new())];
        while let Some((container, rel, cfgs)) = stack.pop() {
            git::tick()?;
            let mut cfgs = cfgs;
            cfgs.extend(s.inner_cfgs(container));
            for c in named(container) {
                if c.kind() == "macro_invocation" {
                    let words: Vec<String> = kids(c)
                        .last()
                        .map(|last| kids(*last).into_iter().map(|k| s.text(k)).collect())
                        .unwrap_or_default();
                    for i in 0..words.len().saturating_sub(2) {
                        if words[i] == "mod" && words[i + 2] == ";" {
                            out.push(ModDecl {
                                rel: rel.clone(),
                                name: words[i + 1].clone(),
                                path: None,
                                cfgs: cfgs.clone(),
                                alternates: Vec::new(),
                            });
                        }
                    }
                }
                if c.kind() != "mod_item" {
                    continue;
                }
                let attrs = s.attrs(c);
                let name = field(c, "name").map_or_else(String::new, |n| s.text(n));
                if let Some(body) = field(c, "body") {
                    let mut r = rel.clone();
                    r.push(name);
                    let mut inner = cfgs.clone();
                    inner.extend(attr_cfgs(&attrs));
                    stack.push((body, r, inner));
                    continue;
                }
                let path_arg = crate::re!(r#"\bpath\s*=\s*"([^"]+)""#);
                let path = attrs
                    .iter()
                    .find(|(a, _, _)| a == "path")
                    .and_then(|(_, _, n)| {
                        let text = s.text(*n);
                        let tail = text.split_once('=').map_or(text.as_str(), |p| p.1);
                        path_arg
                            .captures(&format!("path = {tail}"))
                            .map(|c| c[1].to_string())
                    });
                let mut alternates = Vec::new();
                for (a, args, _) in &attrs {
                    if a != "cfg_attr" {
                        continue;
                    }
                    if let Some(found) = path_arg.captures(args) {
                        let start = found.get(0).map_or(0, |m| m.start());
                        let head = args.get(1..start).unwrap_or("");
                        let predicate = py::strip_end(head).trim_end_matches(',').to_string();
                        alternates.push((predicate, found[1].to_string()));
                    }
                }
                let mut all = cfgs.clone();
                all.extend(attr_cfgs(&attrs));
                out.push(ModDecl {
                    rel: rel.clone(),
                    name,
                    path,
                    cfgs: all,
                    alternates,
                });
            }
        }
        Ok(out)
    }

    pub fn summaries(&mut self, rev: &str, paths: &[String]) -> R<Vec<Func>> {
        let mut out = Vec::new();
        for (path, oid, src) in git::blobs(rev, paths)? {
            if !self.fns.contains_key(&oid) {
                let rows = self.functions(&path, &src, true, &Side::new(false))?;
                self.fns.insert(oid.clone(), rows);
            }
            for f in self.fns.get(&oid).into_iter().flatten() {
                let mut f = f.clone();
                f.file.clone_from(&path);
                out.push(f);
            }
        }
        Ok(out)
    }

    pub fn compiled(
        &mut self,
        rev: &str,
        side: &mut Side,
    ) -> R<(HashSet<String>, HashSet<String>)> {
        let listing = git::git(&["ls-tree", "-r", "-z", rev])?;
        let mut order: Vec<String> = Vec::new();
        let mut oid: HashMap<String, String> = HashMap::new();
        for line in listing.split('\0') {
            if line.is_empty() {
                continue;
            }
            let Some((meta, path)) = line.split_once('\t') else {
                return Err(Fail::Failed(
                    "ValueError: not enough values to unpack (expected 2, got 1)".into(),
                ));
            };
            if path.ends_with(".rs") || path.ends_with("Cargo.toml") {
                let id = meta.split_whitespace().nth(2).unwrap_or("").to_string();
                if oid.insert(path.to_string(), id).is_none() {
                    order.push(path.to_string());
                }
            }
        }
        let manifests: Vec<String> = order
            .iter()
            .filter(|p| *p == "Cargo.toml" || p.ends_with("/Cargo.toml"))
            .cloned()
            .collect();
        let mut packages: Vec<String> = manifests.iter().map(|m| dirname(m).to_string()).collect();
        packages.push(String::new());
        packages.sort();
        packages.dedup();
        let mut roots: Vec<String> = Vec::new();
        for path in order.iter().filter(|p| p.ends_with(".rs")) {
            for pkg in &packages {
                let rel = if !pkg.is_empty() && path.starts_with(&format!("{pkg}/")) {
                    Some(&path[pkg.len() + 1..])
                } else if pkg.is_empty() {
                    Some(path.as_str())
                } else {
                    None
                };
                if rel.is_some_and(|r| CRATE_ROOT.is_match(r)) {
                    roots.push(path.clone());
                }
            }
        }
        let build_scripts: Vec<String> = order
            .iter()
            .filter(|p| *p == "build.rs" || p.ends_with("/build.rs"))
            .cloned()
            .collect();
        let mut wanted = manifests.clone();
        wanted.extend(build_scripts);
        for (name, _, body) in git::blobs(rev, &wanted)? {
            let text = String::from_utf8_lossy(&body);
            if name.ends_with("Cargo.toml") {
                for m in py::finds(crate::re!(r#"(?m)^\s*path\s*=\s*"([^"]+\.rs)""#), &text, 0) {
                    roots.push(crate::paths::normpath(&py_join(&[dirname(&name), &m[1]])));
                }
            }
            for m in py::finds(
                crate::re!(
                    r#"['"]cfg\(\s*([A-Za-z_][A-Za-z0-9_]*)|rustc-(?:check-)?cfg=(?:cfg\()?([A-Za-z_][A-Za-z0-9_]*)"#
                ),
                &text,
                0,
            ) {
                let a = m.get(1).map_or("", |x| x.as_str());
                let b = m.get(2).map_or("", |x| x.as_str());
                side.known
                    .insert(if a.is_empty() { b } else { a }.to_string());
            }
        }
        let missing: Vec<String> = order
            .iter()
            .filter(|p| p.ends_with(".rs") && !self.mods.contains_key(&oid[*p]))
            .cloned()
            .collect();
        for (path, _, body) in git::blobs(rev, &missing)? {
            let decls = if MOD_WORD.is_match(&body) {
                self.mod_decls(&body)?
            } else {
                Vec::new()
            };
            self.mods.insert(oid[&path].clone(), decls);
            self.dirty = true;
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut mod_rs: HashSet<String> = HashSet::new();
        let mut todo: Vec<(String, bool)> = roots.into_iter().map(|r| (r, true)).collect();
        while let Some((path, is_root)) = todo.pop() {
            if seen.contains(&path) || !oid.contains_key(&path) {
                continue;
            }
            seen.insert(path.clone());
            self.used.insert(oid[&path].clone());
            let folder = dirname(&path).to_string();
            let file = path.rsplit('/').next().unwrap_or(&path);
            let stem = &file[..file.len().saturating_sub(3)];
            let base = if is_root || stem == "mod" || mod_rs.contains(&path) {
                folder.clone()
            } else {
                py_join(&[&folder, stem])
            };
            let decls = self.mods.get(&oid[&path]).cloned().unwrap_or_default();
            for d in decls {
                if side.state(&d.cfgs, false) == Some(false) {
                    continue;
                }
                let mut parts: Vec<&str> = vec![&base];
                parts.extend(d.rel.iter().map(String::as_str));
                let inner = py_join(&parts);
                let mut targets: Vec<Option<String>> = vec![d.path.clone()];
                for (predicate, alternate) in &d.alternates {
                    match side.state(std::slice::from_ref(predicate), false) {
                        Some(true) => targets = vec![Some(alternate.clone())],
                        None => targets.push(Some(alternate.clone())),
                        Some(false) => {}
                    }
                }
                for target in targets {
                    let Some(target) = target else {
                        todo.push((py_join(&[&inner, &format!("{}.rs", d.name)]), false));
                        todo.push((py_join(&[&inner, &d.name, "mod.rs"]), false));
                        continue;
                    };
                    let from = if d.rel.is_empty() { &folder } else { &inner };
                    let target = crate::paths::normpath(&py_join(&[from, &target]));
                    mod_rs.insert(target.clone());
                    todo.push((target, false));
                }
            }
        }
        let all = order.into_iter().filter(|p| p.ends_with(".rs")).collect();
        Ok((seen, all))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cfg_values_follow_the_side() {
        let known: HashSet<String> = KNOWN_CFG.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(cfg_value("unix", &known, true, false), None);
        assert_eq!(cfg_value("nightly", &known, true, false), Some(false));
        assert_eq!(cfg_value("nightly", &known, false, false), None);
        assert_eq!(cfg_value("not(test)", &known, true, true), Some(false));
        assert_eq!(
            cfg_value("any(test,nightly)", &known, true, true),
            Some(true)
        );
        assert_eq!(cfg_value("all(", &known, true, true), None);
    }

    #[test]
    fn an_assertion_under_a_new_if_carries_its_guard() {
        let mut model = Model::new();
        let src = b"#[test]\nfn t() {\n    if x { assert!(a); }\n    assert_eq!(b, 1, \"m\");\n}\n";
        let fs = model
            .functions("tests/a.rs", src, true, &Side::new(true))
            .unwrap_or_default();
        assert_eq!(fs.len(), 1);
        let texts: Vec<(&str, usize)> = fs[0]
            .asserts
            .iter()
            .map(|h| (h.text.as_str(), h.guards.len()))
            .collect();
        assert_eq!(
            texts,
            vec![("assert_eq ( b , 1 , \"m\" )", 1), ("assert ( a )", 2)]
        );
        assert_eq!(
            fs[0].asserts[1].guards[0],
            vec!["if".to_string(), "x".into()]
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ti-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn decl() -> ModDecl {
        ModDecl {
            rel: vec!["inner".into()],
            name: "m".into(),
            path: Some("x.rs".into()),
            cfgs: vec!["unix".into()],
            alternates: vec![("windows".into(), "w.rs".into())],
        }
    }

    #[test]
    fn the_mod_cache_round_trips_and_an_interrupted_save_leaves_no_tmp() {
        let dir = scratch("cache");
        let path = dir.join("cache.json");
        let mut model = Model::cached(path.clone());
        model.mods.insert("abc".into(), vec![decl()]);
        model.dirty = true;
        model.save();
        let again = Model::cached(path.clone());
        assert_eq!(again.mods.len(), 1);
        assert_eq!(again.mods["abc"][0].alternates, decl().alternates);
        let before = std::fs::read(&path).unwrap_or_default();

        let blocked = dir.join("blocked.json");
        let _ = std::fs::create_dir_all(blocked.join("occupied"));
        let mut model = Model::cached(blocked.clone());
        model.mods.insert("def".into(), vec![decl()]);
        model.dirty = true;
        model.save();
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .map(|d| d.flatten().map(|e| e.file_name()).collect())
            .unwrap_or_default();
        assert!(
            leftovers
                .iter()
                .all(|n| !n.to_string_lossy().ends_with(".tmp")),
            "{leftovers:?}"
        );
        assert!(model.dirty);
        assert_eq!(std::fs::read(&path).unwrap_or_default(), before);

        let _ = std::fs::write(&path, "{\"version\": \"other\", \"mods\": {}}");
        assert!(Model::cached(path.clone()).mods.is_empty());
        let _ = std::fs::write(&path, "not json");
        assert!(Model::cached(path).mods.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_timed_out_parse_caches_nothing() {
        let dir = scratch("timeout");
        let path = dir.join("cache.json");
        let mut model = Model::cached(path.clone());
        let limit = git::Limit::start(0.001);
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(matches!(
            model.mod_decls(b"mod a;\n"),
            Err(Fail::Timeout(_))
        ));
        assert!(matches!(
            model.functions("src/lib.rs", b"fn f() {}\n", true, &Side::new(true)),
            Err(Fail::Timeout(_))
        ));
        drop(limit);
        assert!(model.mods.is_empty() && model.fns.is_empty());
        model.save();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
