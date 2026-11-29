//! Ruby (`.rb`, roadmap D6): definitions, the export rule, signatures and
//! imports. Call sites are in `calls.rs`.
//!
//! Ruby decides visibility while the program runs. Only what the text shows
//! is read: a bare `private`, `protected` or `public` in a class body changes
//! the methods after it, `private def f` and `private :f` name one, and
//! `private_constant :X` hides a constant. A method defined with
//! `define_method`, or made private by a call whose arguments are computed, is
//! not seen, so it stays exported.

use crate::calls::Arity;
use crate::{
    FileGraph, NAME_BYTES, Reference, SIGNATURE_BYTES, Symbol, SymbolKind, between, end_line, line,
    one_line, text,
};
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
        "class" => (
            SymbolKind::Type,
            class_name(node.child_by_field_name("name")?),
        ),
        "module" => (
            SymbolKind::Module,
            class_name(node.child_by_field_name("name")?),
        ),
        "method" if in_type => (SymbolKind::Method, node.child_by_field_name("name")?),
        "method" => (SymbolKind::Function, node.child_by_field_name("name")?),
        "singleton_method" => (SymbolKind::Method, node.child_by_field_name("name")?),
        "assignment" => {
            let left = node.child_by_field_name("left")?;
            if left.kind() != "constant" {
                return None;
            }
            (SymbolKind::Constant, left)
        }
        _ => return None,
    };
    let name_text = text(name, source);
    if name_text.is_empty() || name_text.len() > NAME_BYTES {
        return Some(Some(name.id()));
    }
    graph.symbols.push(Symbol {
        name: name_text.to_owned(),
        kind: symbol_kind,
        line: line(node),
        end_line: end_line(node),
        signature: signature(node, name, source),
        exported: exported(node, symbol_kind, name_text, source),
        bytes: node.start_byte()..node.end_byte(),
        block: matches!(symbol_kind, SymbolKind::Function | SymbolKind::Method)
            .then(|| node.child_by_field_name("body"))
            .flatten()
            .map(|body| body.byte_range()),
        block_digest: None,
    });
    // A `Shop::Orders` name is a path whose last part is the definition: the
    // path's other part still mentions `Shop`.
    Some((name.id() == node.child_by_field_name("name")?.id()).then(|| name.id()))
}

/// A class or module name: the last part of `Shop::Orders`.
fn class_name(name: Node) -> Node {
    match name.kind() {
        "scope_resolution" => name.child_by_field_name("name").unwrap_or(name),
        _ => name,
    }
}

/// `require "json"` and `require_relative "cart"`, with a plain string as
/// the only argument. The relative form keeps a `./` so the importer's
/// directory is known; a `require` names a file on the load path, which is
/// not read.
fn import(call: Node, source: &[u8], graph: &mut FileGraph) {
    if call.child_by_field_name("receiver").is_some() {
        return;
    }
    let Some(method) = call.child_by_field_name("method") else {
        return;
    };
    let relative = match text(method, source) {
        "require" => false,
        "require_relative" => true,
        _ => return,
    };
    let Some(arguments) = call.child_by_field_name("arguments") else {
        return;
    };
    let mut cursor = arguments.walk();
    let Some(path) = arguments.named_children(&mut cursor).next() else {
        return;
    };
    let mut parts = path.walk();
    let mut content = path.named_children(&mut parts);
    let (Some(part), None) = (content.next(), content.next()) else {
        return;
    };
    if path.kind() != "string" || part.kind() != "string_content" {
        return;
    }
    let written = text(part, source);
    let name = if relative && !written.starts_with('.') {
        format!("./{written}")
    } else {
        written.to_owned()
    };
    graph.imports.push(Reference {
        name: one_line(&name, SIGNATURE_BYTES),
        line: line(call),
    });
}

/// The declaration up to its body: through its name, parameters and
/// superclass.
fn signature(node: Node, name: Node, source: &[u8]) -> String {
    if node.kind() == "assignment" {
        return text(name, source).to_owned();
    }
    // The last of its own parts, not the body's start: a body may open with
    // a comment, and an endless `def f(x) = x` has no keyword before it.
    let end = ["name", "parameters", "superclass"]
        .into_iter()
        .filter_map(|field| node.child_by_field_name(field))
        .map(|part| part.end_byte())
        .max()
        .unwrap_or(node.end_byte());
    between(source, node.start_byte(), end)
}

/// Whether other files can reach a definition. Types, modules and constants
/// are, unless `private_constant` names them; a method is, unless a bare
/// `private` or `protected` precedes it in its body, it is the argument of
/// `private def`, or a `private :name` call names it.
fn exported(node: Node, kind: SymbolKind, name: &str, source: &[u8]) -> bool {
    let hides: &[&str] = match kind {
        SymbolKind::Method | SymbolKind::Function => {
            &["private", "protected", "private_class_method"]
        }
        _ => &["private_constant"],
    };
    if let Some(wrapper) = node
        .parent()
        .filter(|parent| parent.kind() == "argument_list")
        && let Some(call) = wrapper.parent()
        && call
            .child_by_field_name("method")
            .is_some_and(|method| hides.contains(&text(method, source)))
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
            // A `private :name` after the definition still counts: keep going.
            continue;
        }
        match sibling.kind() {
            // A bare visibility keyword changes the methods after it only.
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
    kind != SymbolKind::Method && kind != SymbolKind::Function || !private
}

/// A call such as `private :place, :cancel` that lists `name` as a symbol.
fn names(call: Node, hides: &[&str], name: &str, source: &[u8]) -> bool {
    let is_hider = call.child_by_field_name("receiver").is_none()
        && call
            .child_by_field_name("method")
            .is_some_and(|method| hides.contains(&text(method, source)));
    let Some(arguments) = call.child_by_field_name("arguments").filter(|_| is_hider) else {
        return false;
    };
    let mut cursor = arguments.walk();
    arguments.named_children(&mut cursor).any(|argument| {
        matches!(argument.kind(), "simple_symbol" | "string")
            && text(argument, source).trim_matches([':', '"', '\'']) == name
    })
}

/// The parameters of a `def`. Keyword parameters make the count depend on
/// how a call spells its hash, so a method taking them has no count.
pub(crate) fn arity(function: Node) -> Option<Arity> {
    let mut arity = Arity {
        min: 0,
        max: Some(0),
        receiver: false,
    };
    let Some(list) = function.child_by_field_name("parameters") else {
        return Some(arity);
    };
    let mut cursor = list.walk();
    for parameter in list.named_children(&mut cursor) {
        let kind = parameter.kind();
        if kind.contains("comment") || kind == "block_parameter" {
            continue;
        }
        match kind {
            "identifier" | "destructured_parameter" => {
                arity.min += 1;
                arity.max = arity.max.map(|max| max + 1);
            }
            "optional_parameter" => arity.max = arity.max.map(|max| max + 1),
            "splat_parameter" | "hash_splat_parameter" | "forward_parameter" => arity.max = None,
            // `keyword_parameter`, `hash_splat_nil` and anything else.
            _ => return None,
        }
    }
    Some(arity)
}
