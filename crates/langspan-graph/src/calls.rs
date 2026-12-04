//! Call sites and parameter counts, for the write-time break alert (ADR 0029).
//!
//! Both are facts about text, not about what a call reaches: a call of `f`
//! is a call of every definition named `f`. A count that cannot be stated
//! exactly (a spread argument, a signature cut at its bound, two definitions
//! of one name) is `None`, and callers say nothing about it.

use crate::{
    FileGraph, Language, MAX_SOURCE_BYTES, NAME_BYTES, Reference, SIGNATURE_BYTES, Symbol,
    SymbolKind, end_line, has_child_kind, line, one_line, text,
};
use tree_sitter::{Node, Parser};

/// Calls returned for one file at most; the rest are not reported.
pub const MAX_CALLS: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// The called name as written, without any path or receiver.
    pub name: String,
    /// One-based line of the name.
    pub line: u32,
    /// One-based lines the whole call spans, from its callee to its closing
    /// parenthesis: a write to any of them may change the call.
    pub lines: (u32, u32),
    /// Arguments as written. `None` when a spread or splat makes the count
    /// unknowable from the text.
    pub args: Option<u32>,
    /// Written after a receiver or a module, as in `a.f(x)` (not `a::f`).
    pub member: bool,
}

/// How many arguments a function takes, from its signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arity {
    /// Parameters without a default, not variadic, not the receiver.
    pub min: u32,
    /// All parameters but the receiver; `None` when one is variadic.
    pub max: Option<u32>,
    /// The first parameter is an explicit receiver (Rust `self`, Python
    /// `self` or `cls`), passed by `a.f(...)` and written out by `T::f(a, ...)`.
    /// Whether a call fits is decided in `langspan_core::Arity::fits`.
    pub receiver: bool,
}

impl Arity {
    pub(crate) fn zero() -> Self {
        Self {
            min: 0,
            max: Some(0),
            receiver: false,
        }
    }

    pub(crate) fn add(&mut self, required: bool) {
        if required {
            self.min += 1;
        }
        self.max = self.max.map(|max| max + 1);
    }
}

pub(crate) fn valid_name<'a>(node: Node, source: &'a [u8]) -> Option<&'a str> {
    let name = text(node, source);
    (!name.is_empty() && name.len() <= NAME_BYTES).then_some(name)
}

pub(crate) fn child_of_kinds<'a>(node: Node<'a>, kinds: &[&str]) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|child| kinds.contains(&child.kind()))
}

pub(crate) fn named_child_of_kinds<'a>(node: Node<'a>, kinds: &[&str]) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .find(|child| kinds.contains(&child.kind()))
}

pub(crate) fn last_named_child(node: Node) -> Option<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).last()
}

pub(crate) fn has_child_text(node: Node, kind: &str, words: &[&str], source: &[u8]) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| child.kind() == kind && words.contains(&text(child, source)))
}

pub(crate) fn is_field_child(parent: Node, field: &str, target: Node) -> bool {
    let mut cursor = parent.walk();
    parent
        .children_by_field_name(field, &mut cursor)
        .any(|child| child.id() == target.id())
}

pub(crate) fn plain_string<'a>(node: Node, source: &'a [u8]) -> Option<&'a str> {
    let part = (node.kind() == "string" && node.named_child_count() == 1)
        .then(|| node.named_child(0))??;
    (part.kind() == "string_content").then(|| text(part, source))
}

/// The declaration's first part after leading metadata (`skip`) and comments.
pub(crate) fn first_non_meta<'a>(declaration: Node<'a>, skip: &str) -> Node<'a> {
    let mut cursor = declaration.walk();
    for child in declaration.children(&mut cursor) {
        if child.kind() != "modifiers" {
            return child;
        }
        let mut inner = child.walk();
        if let Some(first) = child
            .children(&mut inner)
            .find(|m| m.kind() != skip && !m.kind().contains("comment"))
        {
            return first;
        }
    }
    declaration
}

/// Whether `declaration`, or one of its nearest 16 enclosing `containers`,
/// satisfies `hidden`.
pub(crate) fn enclosing_hidden(
    declaration: Node,
    containers: &[&str],
    hidden: impl Fn(Node) -> bool,
) -> bool {
    hidden(declaration)
        || std::iter::successors(declaration.parent(), Node::parent)
            .take(16)
            .any(|parent| containers.contains(&parent.kind()) && hidden(parent))
}

pub(crate) fn push_import(graph: &mut FileGraph, target: &str, node: Node) {
    graph.imports.push(Reference {
        name: one_line(target, SIGNATURE_BYTES),
        line: line(node),
    });
}

pub(crate) fn make_symbol(
    name: &str,
    kind: SymbolKind,
    start: Node,
    whole: Node,
    signature: String,
    exported: bool,
    block: Option<Node>,
) -> Symbol {
    Symbol {
        name: name.to_owned(),
        kind,
        line: line(start),
        end_line: end_line(whole),
        signature,
        exported,
        bytes: start.start_byte()..whole.end_byte(),
        block: block
            .filter(|_| matches!(kind, SymbolKind::Function | SymbolKind::Method))
            .map(|body| body.byte_range()),
        block_digest: None,
    }
}

pub(crate) fn make_call(
    name: Node,
    node: Node,
    end: Node,
    args: Option<u32>,
    member: bool,
    source: &[u8],
) -> Option<Call> {
    Some(Call {
        name: valid_name(name, source)?.to_owned(),
        line: line(name),
        lines: (line(node), end_line(end)),
        args,
        member,
    })
}

/// The call sites in `source`, in order of position. Fails only when
/// nothing can be said: the input is too large or the parser cannot be
/// prepared. A file with syntax errors yields the calls that parsed.
pub fn calls(language: Language, source: &[u8]) -> Result<Vec<Call>, String> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(format!("source exceeds {MAX_SOURCE_BYTES} bytes"));
    }
    let mut parser = parser(language)?;
    let tree = parser
        .parse(source, None)
        .ok_or("the parser returned no tree")?;
    let mut found = Vec::new();
    // An explicit stack: nesting depth is attacker-controlled.
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if language == Language::Rust && node.kind() == "macro_invocation" {
            assertion_calls(&mut parser, node, source, &mut found);
        } else if let Some(call) = call_site(language, node, source) {
            found.push(call);
        }
        if found.len() >= MAX_CALLS {
            break;
        }
        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    Ok(found)
}

// Rust's grammar leaves macro inputs as arbitrary tokens. Only reparse the
// comparison/predicate operands of conventional assertion spellings as Rust
// expressions. A call here describes written syntax, never macro resolution.
fn assertion_calls(parser: &mut Parser, node: Node, source: &[u8], found: &mut Vec<Call>) {
    let Some(name) = node.child_by_field_name("macro") else {
        return;
    };
    let name = text(name, source).trim_start_matches("::");
    let name = name
        .strip_prefix("std::")
        .or_else(|| name.strip_prefix("core::"))
        .unwrap_or(name);
    let operands = match name {
        "assert" | "debug_assert" => 1,
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        _ => return,
    };
    let Some(tokens) = named_child_of_kinds(node, &["token_tree"]) else {
        return;
    };
    let bytes = &source[tokens.byte_range()];
    if bytes.len() < 2 {
        return;
    }
    // Use an array expression to separate top-level operands, preserving line
    // offsets even for comments, nested tuples and generic argument lists.
    let input = [
        b"const _: () = [".as_slice(),
        &bytes[1..bytes.len() - 1],
        b"];",
    ]
    .concat();
    let Some(tree) = parser.parse(&input, None) else {
        return;
    };
    if tree.root_node().has_error() {
        return;
    }
    let Some(array) = tree
        .root_node()
        .named_child(0)
        .and_then(|c| c.child_by_field_name("value"))
    else {
        return;
    };
    let mut cursor = array.walk();
    let mut stack: Vec<_> = array
        .named_children(&mut cursor)
        .filter(|child| !child.is_extra())
        .take(operands)
        .collect();
    if stack.len() != operands {
        return;
    }
    stack.reverse();
    let offset = line(tokens) - 1;
    while let Some(expr) = stack.pop() {
        if let Some(mut call) = call_site(Language::Rust, expr, &input) {
            call.line += offset;
            call.lines = (call.lines.0 + offset, call.lines.1 + offset);
            found.push(call);
            if found.len() == MAX_CALLS {
                break;
            }
        }
        let mut cursor = expr.walk();
        let children: Vec<_> = expr.named_children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
}

fn parser(language: Language) -> Result<Parser, String> {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar())
        .map_err(|error| format!("cannot load the {} grammar: {error}", language.name()))?;
    Ok(parser)
}

pub(crate) fn parse(language: Language, source: &[u8]) -> Result<tree_sitter::Tree, String> {
    parser(language)?
        .parse(source, None)
        .ok_or_else(|| "the parser returned no tree".into())
}

/// Extract `(callee_name, member, arguments, span_end)` for non-Kotlin/Swift calls.
fn call_parts(language: Language, node: Node) -> Option<(Node, bool, Node, Node)> {
    match language {
        Language::Java => {
            let (name, member) = match node.kind() {
                "method_invocation" => (
                    node.child_by_field_name("name")?,
                    node.child_by_field_name("object").is_some(),
                ),
                "object_creation_expression" => {
                    let mut named = node.child_by_field_name("type")?;
                    loop {
                        named = match named.kind() {
                            "generic_type" => named.named_child(0)?,
                            "scoped_type_identifier" => last_named_child(named)?,
                            "type_identifier" => break,
                            _ => return None,
                        };
                    }
                    (named, false)
                }
                _ => return None,
            };
            let arguments = node.child_by_field_name("arguments")?;
            Some((name, member, arguments, arguments))
        }
        Language::CSharp => {
            fn simple(n: Node) -> Option<Node> {
                match n.kind() {
                    "identifier" => Some(n),
                    "generic_name" => n.named_child(0),
                    _ => None,
                }
            }
            let (name, member) = match node.kind() {
                "invocation_expression" => {
                    let func = node.child_by_field_name("function")?;
                    match func.kind() {
                        "member_access_expression" => {
                            (simple(func.child_by_field_name("name")?)?, true)
                        }
                        "conditional_access_expression" => {
                            let b = named_child_of_kinds(func, &["member_binding_expression"])?;
                            (simple(b.child_by_field_name("name")?)?, true)
                        }
                        _ => (simple(func)?, false),
                    }
                }
                "object_creation_expression" => {
                    let mut named = node.child_by_field_name("type")?;
                    while named.kind() == "qualified_name" {
                        named = named.child_by_field_name("name")?;
                    }
                    (simple(named)?, false)
                }
                _ => return None,
            };
            let arguments = node.child_by_field_name("arguments")?;
            Some((name, member, arguments, arguments))
        }
        Language::Ruby => {
            if node.kind() != "call" {
                return None;
            }
            Some((
                node.child_by_field_name("method")?,
                node.child_by_field_name("receiver").is_some(),
                node.child_by_field_name("arguments")?,
                node,
            ))
        }
        Language::Php => {
            fn simple(n: Node) -> Option<Node> {
                match n.kind() {
                    "name" => Some(n),
                    "qualified_name" => last_named_child(n),
                    _ => None,
                }
            }
            let (name, member) = match node.kind() {
                "function_call_expression" => {
                    (simple(node.child_by_field_name("function")?)?, false)
                }
                "member_call_expression"
                | "nullsafe_member_call_expression"
                | "scoped_call_expression" => (node.child_by_field_name("name")?, true),
                "object_creation_expression" => (
                    simple(named_child_of_kinds(node, &["name", "qualified_name"])?)?,
                    false,
                ),
                _ => return None,
            };
            let arguments = node
                .child_by_field_name("arguments")
                .or_else(|| named_child_of_kinds(node, &["arguments"]))?;
            Some((name, member, arguments, arguments))
        }
        _ => {
            let expected = if language == Language::Python {
                "call"
            } else {
                "call_expression"
            };
            if node.kind() != expected {
                return None;
            }
            let mut function = node.child_by_field_name("function")?;
            // `g::<u8>()` in Rust wraps the callee.
            if function.kind() == "generic_function" {
                function = function.child_by_field_name("function")?;
            }
            // C++ `ns::f(x)` and `f<int>(x)` name the last part.
            while matches!(
                function.kind(),
                "qualified_identifier" | "template_function"
            ) {
                function = function.child_by_field_name("name")?;
            }
            let (name, member) = match function.kind() {
                "identifier" => (function, false),
                "scoped_identifier" => (function.child_by_field_name("name")?, false),
                "field_expression" | "selector_expression" => {
                    (function.child_by_field_name("field")?, true)
                }
                "attribute" => (function.child_by_field_name("attribute")?, true),
                "member_expression" => (function.child_by_field_name("property")?, true),
                _ => return None,
            };
            Some((name, member, node.child_by_field_name("arguments")?, node))
        }
    }
}

fn call_site(language: Language, node: Node, source: &[u8]) -> Option<Call> {
    match language {
        Language::Kotlin => return crate::kotlin::call_site(node, source),
        Language::Swift => return crate::swift::call_site(node, source),
        _ => {}
    }
    let (name, member, arguments, end) = call_parts(language, node)?;
    let args = match arguments.kind() {
        // Python `f(x for x in y)`: one argument without its own parentheses.
        "generator_expression" => Some(1),
        "arguments" | "argument_list" => count_arguments(language, arguments, source),
        _ => return None,
    };
    make_call(name, node, end, args, member, source)
}

fn count_arguments(language: Language, arguments: Node, source: &[u8]) -> Option<u32> {
    let mut hash = false;
    let mut cursor = arguments.walk();
    arguments
        .named_children(&mut cursor)
        .try_fold(0u32, |n, arg| match arg.kind() {
            k if k.contains("comment") || matches!(k, "attribute_item" | "block_argument") => {
                Some(n)
            }
            "spread_element"
            | "list_splat"
            | "dictionary_splat"
            | "variadic_argument"
            | "parameter_pack_expansion"
            | "splat_argument"
            | "hash_splat_argument"
            | "variadic_unpacking" => None,
            "argument" if language == Language::Php && text(arg, source).starts_with("...") => None,
            // Ruby keyword pairs count as the single options hash they make.
            "pair" if language == Language::Ruby => {
                Some(n + u32::from(!std::mem::replace(&mut hash, true)))
            }
            _ => Some(n + 1),
        })
}

/// The parameter count of a function signature as the index stores it (the
/// declaration up to its body, on one line). `None` when the text is not
/// exactly one function's declaration: a signature cut at its bound, two
/// definitions joined, or a type, constant or module.
pub fn arity(language: Language, signature: &str) -> Option<Arity> {
    if signature.is_empty() || signature.ends_with('…') || signature.len() > 4 * 1024 {
        return None;
    }
    let wraps: &[(&str, &str)] = match language {
        Language::Rust | Language::Go | Language::C | Language::CHeader => &[("", " {}")],
        Language::Python => &[("", ":\n    pass\n")],
        Language::Ruby => &[("", "\nend\n")],
        Language::Cpp | Language::CppHeader => &[("", " {}"), ("class L { ", " {} };")],
        Language::Php => &[("<?php ", " {}"), ("<?php class L { ", " {} }")],
        Language::TypeScript | Language::Tsx => {
            &[("", " {}"), ("", " => {}"), ("class L { ", " {} }")]
        }
        Language::Java | Language::CSharp => &[("class L { ", " {} }")],
        Language::Kotlin | Language::Swift => &[("", " {}"), ("class L {\n", " {}\n}")],
    };
    wraps.iter().find_map(|(pre, suf)| {
        declared_arity(language, format!("{pre}{signature}{suf}").as_bytes())
    })
}

fn declared_arity(language: Language, source: &[u8]) -> Option<Arity> {
    let tree = parse(language, source).ok()?;
    if tree.root_node().has_error() {
        return None;
    }
    let mut functions = Vec::new();
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if is_function(language, node.kind()) {
            functions.push(node);
            // Nested functions are part of a body, and a stub has none.
            continue;
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    let [function] = *functions.as_slice() else {
        return None;
    };
    parameters(language, function, source)
}

fn is_function(language: Language, kind: &str) -> bool {
    match language {
        Language::Rust => kind == "function_item",
        Language::Python
        | Language::C
        | Language::CHeader
        | Language::Cpp
        | Language::CppHeader => kind == "function_definition",
        Language::TypeScript | Language::Tsx => matches!(
            kind,
            "function_declaration"
                | "generator_function_declaration"
                | "arrow_function"
                | "function_expression"
                | "function"
                | "method_definition"
        ),
        Language::Go => matches!(kind, "function_declaration" | "method_declaration"),
        Language::Java | Language::CSharp => {
            matches!(kind, "method_declaration" | "constructor_declaration")
        }
        Language::Ruby => matches!(kind, "method" | "singleton_method"),
        Language::Php => matches!(kind, "function_definition" | "method_declaration"),
        Language::Kotlin => kind == "function_declaration",
        Language::Swift => matches!(kind, "function_declaration" | "init_declaration"),
    }
}

/// A C# parameter list. `params T[] items` is not wrapped in a `parameter`
/// node: every node after `params` belongs to that last parameter.
fn csharp_parameters(list: Node, source: &[u8]) -> Option<Arity> {
    let mut arity = Arity::zero();
    let mut params = false;
    let mut cursor = list.walk();
    for child in list.children(&mut cursor) {
        match child.kind() {
            "(" | ")" | "," | "attribute_list" => {}
            k if k.contains("comment") => {}
            "params" => {
                params = true;
                arity.max = None;
            }
            _ if params => {}
            "parameter" => {
                // `this Cart cart` makes an extension method, callable with or
                // without an explicit first argument, so no count fits both.
                if has_child_text(child, "modifier", &["this"], source) {
                    return None;
                }
                arity.add(!has_child_kind(child, "="));
            }
            _ => return None,
        }
    }
    Some(arity)
}

fn parameters(language: Language, function: Node, source: &[u8]) -> Option<Arity> {
    match language {
        Language::C | Language::CHeader => return crate::c::arity(false, function, source),
        Language::Cpp | Language::CppHeader => return crate::c::arity(true, function, source),
        Language::Ruby => return crate::ruby::arity(function),
        Language::Php => return crate::php::arity(function),
        Language::Kotlin => return crate::kotlin::arity(function, source),
        Language::Swift => return crate::swift::arity(function),
        _ => {}
    }
    let mut arity = Arity::zero();
    // A TypeScript arrow function with one bare parameter: `x => ...`.
    if function.kind() == "arrow_function" && function.child_by_field_name("parameter").is_some() {
        arity.add(true);
        return Some(arity);
    }
    let list = function.child_by_field_name("parameters")?;
    if language == Language::CSharp {
        return csharp_parameters(list, source);
    }
    let mut cursor = list.walk();
    for (index, parameter) in list.named_children(&mut cursor).enumerate() {
        let kind = parameter.kind();
        if kind.contains("comment") || kind == "attribute_item" {
            continue;
        }
        match (language, kind) {
            (Language::Rust, "self_parameter") => arity.receiver = true,
            (Language::Rust, "parameter")
            | (Language::TypeScript | Language::Tsx, "identifier")
            | (Language::Java, "formal_parameter") => arity.add(true),
            (Language::Rust, "variadic_parameter")
            | (Language::Python, "list_splat_pattern" | "dictionary_splat_pattern")
            | (Language::TypeScript | Language::Tsx, "rest_pattern")
            | (Language::Go, "variadic_parameter_declaration")
            | (Language::Java, "spread_parameter") => arity.max = None,
            (Language::Python, "keyword_separator" | "positional_separator")
            | (Language::Java, "receiver_parameter") => {}
            (Language::Python, "identifier" | "typed_parameter") => {
                let first = parameter.named_child(0);
                if first.is_some_and(|n| {
                    matches!(n.kind(), "list_splat_pattern" | "dictionary_splat_pattern")
                }) {
                    arity.max = None;
                } else if index == 0
                    && matches!(text(first.unwrap_or(parameter), source), "self" | "cls")
                {
                    arity.receiver = true;
                } else {
                    arity.add(true);
                }
            }
            (Language::Python, "default_parameter" | "typed_default_parameter")
            | (Language::TypeScript | Language::Tsx, "optional_parameter" | "assignment_pattern") => {
                arity.add(false)
            }
            (Language::TypeScript | Language::Tsx, "required_parameter") => {
                match parameter.child_by_field_name("pattern").map(|p| p.kind()) {
                    Some("rest_pattern") => arity.max = None,
                    Some("this") => {}
                    _ => arity.add(parameter.child_by_field_name("value").is_none()),
                }
            }
            (Language::Go, "parameter_declaration") => {
                let mut names = parameter.walk();
                for _ in 0..parameter
                    .children_by_field_name("name", &mut names)
                    .count()
                    .max(1)
                {
                    arity.add(true);
                }
            }
            _ => return None,
        }
    }
    Some(arity)
}
