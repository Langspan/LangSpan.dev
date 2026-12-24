//! PHP (`.php`, roadmap D6): definitions, the export rule and signatures.
//! Call sites are in `calls.rs`.

use crate::calls::{Arity, has_child_text, make_symbol, valid_name};
use crate::{FileGraph, SymbolKind, between};
use tree_sitter::Node;

/// PHP's definitions. `None` when `node` is none, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    match kind {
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
