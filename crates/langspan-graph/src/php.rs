//! PHP (`.php`, roadmap D6): definitions, the export rule, signatures and
//! imports. Call sites are in `calls.rs`.

use crate::calls::{Arity, has_child_text, make_symbol, plain_string, push_import, valid_name};
use crate::{FileGraph, SymbolKind, between, text};
use tree_sitter::Node;

/// PHP's imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    match kind {
        "namespace_use_declaration" => {
            use_declaration(node, source, graph);
            return None;
        }
        "require_expression"
        | "require_once_expression"
        | "include_expression"
        | "include_once_expression" => {
            include(node, source, graph);
            return None;
        }
        // `$place` names a variable, not a mention of a method `place`.
        "variable_name" => return Some(node.named_child(0).map(|n| n.id())),
        "namespace_definition" => return Some(node.child_by_field_name("name").map(|n| n.id())),
        _ => {}
    }
    let symbol_kind = match kind {
        "function_definition" => SymbolKind::Function,
        "method_declaration" => SymbolKind::Method,
        "class_declaration" | "trait_declaration" | "enum_declaration" => SymbolKind::Type,
        "interface_declaration" => SymbolKind::Interface,
        "const_element" | "enum_case" => SymbolKind::Constant,
        _ => return None,
    };
    let name = if kind == "const_element" {
        node.named_child(0)?
    } else {
        node.child_by_field_name("name")?
    };
    let Some(name_text) = valid_name(name, source) else {
        return Some(Some(name.id()));
    };
    // A class constant's `private` is on the declaration around its elements.
    let whole = match (kind, node.parent()) {
        ("const_element", Some(decl)) => decl,
        _ => node,
    };
    let mut cursor = whole.walk();
    let start = whole
        .children(&mut cursor)
        .find(|c| c.kind() != "attribute_list")
        .unwrap_or(whole);
    let body = node.child_by_field_name("body");
    let sig = if kind == "const_element" {
        name_text.to_owned()
    } else {
        between(
            source,
            start.start_byte(),
            body.map_or(node.end_byte(), |b| b.start_byte()),
        )
    };
    let exported = !has_child_text(whole, "visibility_modifier", &["private"], source);
    graph.symbols.push(make_symbol(
        name_text,
        symbol_kind,
        start,
        whole,
        sig,
        exported,
        body,
    ));
    Some(Some(name.id()))
}

fn use_declaration(declaration: Node, source: &[u8], graph: &mut FileGraph) {
    let mut cursor = declaration.walk();
    let mut prefix = "";
    for child in declaration.named_children(&mut cursor) {
        match child.kind() {
            "namespace_name" => prefix = text(child, source),
            "namespace_use_clause" => push_use(child, prefix, source, graph),
            "namespace_use_group" => {
                let mut inner = child.walk();
                for clause in child
                    .named_children(&mut inner)
                    .filter(|c| c.kind() == "namespace_use_clause")
                {
                    push_use(clause, prefix, source, graph);
                }
            }
            _ => {}
        }
    }
}

fn push_use(clause: Node, prefix: &str, source: &[u8], graph: &mut FileGraph) {
    let Some(name) = clause.named_child(0) else {
        return;
    };
    let written = text(name, source);
    let full = if prefix.is_empty() {
        written.to_owned()
    } else {
        format!("{prefix}\\{written}")
    };
    push_import(graph, &full, clause);
}

/// `require 'a.php'` and `require __DIR__ . '/a.php'`, kept as `./a.php` so
/// the importer's directory is known.
fn include(expression: Node, source: &[u8], graph: &mut FileGraph) {
    let Some(path) = expression.named_child(0) else {
        return;
    };
    let (literal, from_dir) = match path.kind() {
        "string" => (path, false),
        "binary_expression"
            if path
                .child_by_field_name("left")
                .is_some_and(|l| text(l, source) == "__DIR__")
                && path
                    .child_by_field_name("operator")
                    .is_some_and(|o| text(o, source) == ".") =>
        {
            let Some(right) = path.child_by_field_name("right") else {
                return;
            };
            (right, true)
        }
        _ => return,
    };
    let Some(written) = plain_string(literal, source) else {
        return;
    };
    let relative = if from_dir {
        written.trim_start_matches('/')
    } else {
        written
    };
    let name = if relative.starts_with('.') {
        relative.to_owned()
    } else {
        format!("./{relative}")
    };
    push_import(graph, &name, expression);
}

pub(crate) fn arity(function: Node) -> Option<Arity> {
    let mut arity = Arity::zero();
    let list = function.child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    for parameter in list.named_children(&mut cursor) {
        match parameter.kind() {
            k if k.contains("comment") || k == "attribute_list" => {}
            "simple_parameter" | "property_promotion_parameter" => {
                arity.add(parameter.child_by_field_name("default_value").is_none());
            }
            "variadic_parameter" => arity.max = None,
            _ => return None,
        }
    }
    Some(arity)
}
