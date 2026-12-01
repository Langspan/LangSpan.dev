//! Kotlin (`.kt`, `.kts`, roadmap D6): definitions, the export rule,
//! signatures, imports, call sites and parameter counts.

use crate::calls::{
    Arity, Call, child_of_kinds, enclosing_hidden, first_non_meta, last_named_child, make_call,
    make_symbol, named_child_of_kinds, push_import, valid_name,
};
use crate::{FileGraph, SymbolKind, between, text};
use tree_sitter::Node;

/// Kotlin's imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    match kind {
        "import" => {
            if let Some(path) = named_child_of_kinds(node, &["qualified_identifier"]) {
                let mut written = text(path, source).to_owned();
                if has_keyword(node, "*") {
                    written.push_str(".*");
                }
                push_import(graph, &written, node);
            }
            return None;
        }
        "package_header" => {
            return Some(named_child_of_kinds(node, &["qualified_identifier"]).map(|n| n.id()));
        }
        _ => {}
    }
    let parent = node.parent().map_or("", |p| p.kind());
    let top = parent == "source_file";
    let member = matches!(parent, "class_body" | "enum_class_body");
    let (symbol_kind, name) = match kind {
        "function_declaration" if top => (SymbolKind::Function, node.child_by_field_name("name")?),
        "function_declaration" if member => (SymbolKind::Method, node.child_by_field_name("name")?),
        // A local function: its name is not a mention of anything else.
        "function_declaration" => return Some(node.child_by_field_name("name").map(|n| n.id())),
        "class_declaration" if has_keyword(node, "interface") => {
            (SymbolKind::Interface, node.child_by_field_name("name")?)
        }
        "class_declaration" | "object_declaration" => {
            (SymbolKind::Type, node.child_by_field_name("name")?)
        }
        "type_alias" => (SymbolKind::Type, node.child_by_field_name("type")?),
        "enum_entry" => (SymbolKind::Constant, node.named_child(0)?),
        "property_declaration"
            if has_keyword(node, "val")
                && (top || (member && modifiers(node, source).contains(&"const"))) =>
        {
            let decl = named_child_of_kinds(node, &["variable_declaration"])?;
            (SymbolKind::Constant, decl.named_child(0)?)
        }
        _ => return None,
    };
    if name.kind() != "identifier" {
        return Some(Some(name.id()));
    }
    let Some(name_text) = valid_name(name, source) else {
        return Some(Some(name.id()));
    };
    let start = first_non_meta(node, "annotation");
    let body = (kind != "type_alias")
        .then(|| {
            child_of_kinds(
                node,
                &[
                    "function_body",
                    "class_body",
                    "enum_class_body",
                    "=",
                    "property_delegate",
                ],
            )
        })
        .flatten();
    let exported = !enclosing_hidden(
        node,
        &[
            "class_declaration",
            "object_declaration",
            "companion_object",
        ],
        |n| {
            modifiers(n, source)
                .iter()
                .any(|m| matches!(*m, "private" | "internal"))
        },
    );
    graph.symbols.push(make_symbol(
        name_text,
        symbol_kind,
        start,
        node,
        between(
            source,
            start.start_byte(),
            body.map_or(node.end_byte(), |b| b.start_byte()),
        ),
        exported,
        body,
    ));
    Some(Some(name.id()))
}

fn has_keyword(node: Node, keyword: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| !child.is_named() && child.kind() == keyword)
}

fn modifiers<'a>(declaration: Node, source: &'a [u8]) -> Vec<&'a str> {
    let Some(list) = child_of_kinds(declaration, &["modifiers"]) else {
        return Vec::new();
    };
    let mut inner = list.walk();
    list.named_children(&mut inner)
        .filter(|m| m.kind() != "annotation")
        .map(|m| text(m, source))
        .collect()
}

/// A Kotlin call (`f(x)`, `a.f(x)`, `a?.f(x)`, `T(x)`, trailing lambdas).
/// A spread argument (`*items`) makes the count unknown.
pub(crate) fn call_site(node: Node, source: &[u8]) -> Option<Call> {
    if node.kind() != "call_expression" {
        return None;
    }
    let callee = node.named_child(0)?;
    let (name, member) = match callee.kind() {
        "identifier" => (callee, false),
        "navigation_expression" => (last_named_child(callee)?, true),
        // `f(x) { ... }`: the inner call is the one reported.
        _ => return None,
    };
    if name.kind() != "identifier" {
        return None;
    }
    let mut args = Some(0u32);
    let mut end = node;
    let mut cursor = node.walk();
    for part in node.named_children(&mut cursor) {
        match part.kind() {
            "value_arguments" => {
                let mut inner = part.walk();
                for arg in part
                    .named_children(&mut inner)
                    .filter(|a| a.kind() == "value_argument")
                {
                    if arg
                        .named_child(0)
                        .is_some_and(|v| v.kind() == "spread_expression")
                    {
                        args = None;
                    } else {
                        args = args.map(|n| n + 1);
                    }
                }
            }
            "annotated_lambda" => args = args.map(|n| n + 1),
            _ => {}
        }
    }
    // `f(x) { ... }` parses as a call of the call `f(x)`.
    if let Some(outer) = node.parent()
        && outer.kind() == "call_expression"
        && outer.named_child(0).is_some_and(|f| f.id() == node.id())
    {
        let mut cursor = outer.walk();
        let lambdas = outer
            .named_children(&mut cursor)
            .filter(|p| p.kind() == "annotated_lambda")
            .count();
        args = args.map(|n| n + u32::try_from(lambdas).unwrap_or(u32::MAX));
        end = outer;
    }
    make_call(name, node, end, args, member, source)
}

/// The parameters of a function: defaults make one optional and `vararg`
/// takes any number.
pub(crate) fn arity(function: Node, source: &[u8]) -> Option<Arity> {
    let mut arity = Arity::zero();
    let list = child_of_kinds(function, &["function_value_parameters"])?;
    let (mut vararg, mut required, mut default) = (false, false, false);
    let mut inner = list.walk();
    for child in list.children(&mut inner) {
        match child.kind() {
            "," => default = false,
            _ if default => {}
            "(" | ")" => {}
            k if k.contains("comment") => {}
            "parameter_modifiers" => {
                vararg |= text(child, source)
                    .split_whitespace()
                    .any(|w| w == "vararg");
            }
            "parameter" if vararg => {
                arity.max = None;
                vararg = false;
                required = false;
            }
            "parameter" => {
                arity.add(true);
                required = true;
            }
            "=" => {
                if required {
                    arity.min = arity.min.saturating_sub(1);
                }
                required = false;
                default = true;
            }
            _ => return None,
        }
    }
    Some(arity)
}
