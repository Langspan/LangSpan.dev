//! Ruby (`.rb`, roadmap D6): definitions, the export rule, signatures and
//! imports. Call sites are in `calls.rs`.
//!
//! Only static visibility is read: bare `private`/`protected`/`public`,
//! `private def f`, `private :f` and `private_constant :X`.

use crate::calls::{Arity, make_symbol, plain_string, push_import, valid_name};
use crate::{FileGraph, SymbolKind, between, text};
use tree_sitter::Node;

/// Ruby's imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(
    node: Node,
    in_type: bool,
    source: &[u8],
    graph: &mut FileGraph,
) -> Option<Option<usize>> {
    let kind = node.kind();
    if kind == "call" {
        import(node, source, graph);
        return None;
    }
    let (symbol_kind, name) = match kind {
        "class" | "module" => {
            let raw = node.child_by_field_name("name")?;
            let name = match raw.kind() {
                "scope_resolution" => raw.child_by_field_name("name").unwrap_or(raw),
                _ => raw,
            };
            let sk = if kind == "class" {
                SymbolKind::Type
            } else {
                SymbolKind::Module
            };
            (sk, name)
        }
        "method" | "singleton_method" => (
            if kind == "singleton_method" || in_type {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            },
            node.child_by_field_name("name")?,
        ),
        "assignment" => {
            let left = node.child_by_field_name("left")?;
            if left.kind() != "constant" {
                return None;
            }
            (SymbolKind::Constant, left)
        }
        _ => return None,
    };
    let Some(name_text) = valid_name(name, source) else {
        return Some(Some(name.id()));
    };
    let sig = if kind == "assignment" {
        name_text.to_owned()
    } else {
        // Use the last declaration part rather than the body's start: a body
        // may open with a comment and endless `def f(x) = x` has no keyword.
        let end = ["name", "parameters", "superclass"]
            .into_iter()
            .filter_map(|f| node.child_by_field_name(f))
            .map(|p| p.end_byte())
            .max()
            .unwrap_or(node.end_byte());
        between(source, node.start_byte(), end)
    };
    graph.symbols.push(make_symbol(
        name_text,
        symbol_kind,
        node,
        node,
        sig,
        exported(node, symbol_kind, name_text, source),
        node.child_by_field_name("body"),
    ));
    // For `Shop::Orders`, only the last part is the definition; `Shop` stays a reference.
    Some((name.id() == node.child_by_field_name("name")?.id()).then_some(name.id()))
}

fn import(call: Node, source: &[u8], graph: &mut FileGraph) {
    if call.child_by_field_name("receiver").is_some() {
        return;
    }
    let relative = match call.child_by_field_name("method").map(|m| text(m, source)) {
        Some("require") => false,
        Some("require_relative") => true,
        _ => return,
    };
    let Some(written) = call
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(0))
        .and_then(|p| plain_string(p, source))
    else {
        return;
    };
    let name = if relative && !written.starts_with('.') {
        format!("./{written}")
    } else {
        written.to_owned()
    };
    push_import(graph, &name, call);
}

fn exported(node: Node, kind: SymbolKind, name: &str, source: &[u8]) -> bool {
    let hides: &[&str] = match kind {
        SymbolKind::Method | SymbolKind::Function => {
            &["private", "protected", "private_class_method"]
        }
        _ => &["private_constant"],
    };
    if let Some(call) = node
        .parent()
        .filter(|p| p.kind() == "argument_list")
        .and_then(|p| p.parent())
        && call
            .child_by_field_name("method")
            .is_some_and(|m| hides.contains(&text(m, source)))
    {
        return false;
    }
    let Some(body) = node.parent() else {
        return true;
    };
    let mut private = false;
    let mut cursor = body.walk();
    for sibling in body.named_children(&mut cursor) {
        if sibling.id() == node.id() {
            continue;
        }
        match sibling.kind() {
            "identifier" if sibling.start_byte() < node.start_byte() => {
                match text(sibling, source) {
                    "private" | "protected" => private = true,
                    "public" => private = false,
                    _ => {}
                }
            }
            "call" if names(sibling, hides, name, source) => return false,
            _ => {}
        }
    }
    !matches!(kind, SymbolKind::Method | SymbolKind::Function) || !private
}

fn names(call: Node, hides: &[&str], name: &str, source: &[u8]) -> bool {
    let is_hider = call.child_by_field_name("receiver").is_none()
        && call
            .child_by_field_name("method")
            .is_some_and(|m| hides.contains(&text(m, source)));
    let Some(arguments) = call.child_by_field_name("arguments").filter(|_| is_hider) else {
        return false;
    };
    let mut cursor = arguments.walk();
    arguments.named_children(&mut cursor).any(|arg| {
        matches!(arg.kind(), "simple_symbol" | "string")
            && text(arg, source).trim_matches([':', '"', '\'']) == name
    })
}

/// The parameters of a `def`. Keyword parameters make the count unknown.
pub(crate) fn arity(function: Node) -> Option<Arity> {
    let mut arity = Arity::zero();
    let Some(list) = function.child_by_field_name("parameters") else {
        return Some(arity);
    };
    let mut cursor = list.walk();
    for parameter in list.named_children(&mut cursor) {
        match parameter.kind() {
            k if k.contains("comment") || k == "block_parameter" => {}
            "identifier" | "destructured_parameter" => arity.add(true),
            "optional_parameter" => arity.add(false),
            "splat_parameter" | "hash_splat_parameter" | "forward_parameter" => arity.max = None,
            _ => return None,
        }
    }
    Some(arity)
}
