//! PHP (`.php`, roadmap D6): definitions, the export rule, signatures and
//! imports. Call sites are in `calls.rs`.
//!
//! A function, class, interface, trait, enum and global constant is reachable
//! from every file, so it is exported. A method or class constant is exported
//! unless it is `private`; `protected` stays exported because a subclass in
//! another file reaches it. A property is not a definition, as in Ruby and
//! Java, and a `define('NAME', ...)` constant is not seen. `use` imports a
//! namespace, not a file, so it is recorded but never resolved; `require` and
//! `include` of a literal path, or of `__DIR__ . '/path'`, name a file.

use crate::calls::Arity;
use crate::{
    FileGraph, NAME_BYTES, Reference, SIGNATURE_BYTES, Symbol, SymbolKind, between, end_line, line,
    one_line, text,
};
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
        "variable_name" => return Some(node.named_child(0).map(|name| name.id())),
        // Not a symbol, as a Java package is not: its name is not a mention
        // of a type of the same name.
        "namespace_definition" => {
            return Some(node.child_by_field_name("name").map(|name| name.id()));
        }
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
    // A constant's name is its first child; every other definition has a
    // `name` field.
    let name = if kind == "const_element" {
        node.named_child(0)?
    } else {
        node.child_by_field_name("name")?
    };
    let name_text = text(name, source);
    if name_text.is_empty() || name_text.len() > NAME_BYTES {
        return Some(Some(name.id()));
    }
    // A class constant's `private` is on the declaration around its elements.
    let whole = match (kind, node.parent()) {
        ("const_element", Some(declaration)) => declaration,
        _ => node,
    };
    let start = first_part(whole);
    graph.symbols.push(Symbol {
        name: name_text.to_owned(),
        kind: symbol_kind,
        line: line(start),
        end_line: end_line(whole),
        signature: signature(node, whole, source),
        exported: exported(whole, source),
        bytes: start.start_byte()..whole.end_byte(),
        block: matches!(symbol_kind, SymbolKind::Function | SymbolKind::Method)
            .then(|| node.child_by_field_name("body"))
            .flatten()
            .map(|body| body.byte_range()),
        block_digest: None,
    });
    Some(Some(name.id()))
}

/// The declaration's first node that is not an attribute (`#[Route]`), so a
/// changed attribute is not a changed interface.
fn first_part(declaration: Node) -> Node {
    let mut cursor = declaration.walk();
    declaration
        .children(&mut cursor)
        .find(|child| child.kind() != "attribute_list")
        .unwrap_or(declaration)
}

/// The declaration up to its body: through its parameters, return type,
/// parent and interfaces. A constant is its name.
fn signature(node: Node, whole: Node, source: &[u8]) -> String {
    if node.kind() == "const_element" {
        return text(node.named_child(0).unwrap_or(node), source).to_owned();
    }
    let start = first_part(whole).start_byte();
    let end = node
        .child_by_field_name("body")
        .map_or(node.end_byte(), |body| body.start_byte());
    between(source, start, end)
}

/// Whether other files can reach a definition: unless a `private` modifier
/// is among its own.
fn exported(declaration: Node, source: &[u8]) -> bool {
    let mut cursor = declaration.walk();
    !declaration
        .children(&mut cursor)
        .any(|child| child.kind() == "visibility_modifier" && text(child, source) == "private")
}

/// `use Shop\Cart;`, `use Shop\{A, B};` and `use function Shop\f;`: each
/// name, with a group's prefix.
fn use_declaration(declaration: Node, source: &[u8], graph: &mut FileGraph) {
    let mut cursor = declaration.walk();
    let mut prefix = "";
    for child in declaration.named_children(&mut cursor) {
        match child.kind() {
            "namespace_name" => prefix = text(child, source),
            "namespace_use_clause" => push_use(child, prefix, source, graph),
            "namespace_use_group" => {
                let mut inner = child.walk();
                for clause in child.named_children(&mut inner) {
                    if clause.kind() == "namespace_use_clause" {
                        push_use(clause, prefix, source, graph);
                    }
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
    graph.imports.push(Reference {
        name: one_line(&full, SIGNATURE_BYTES),
        line: line(clause),
    });
}

/// `require 'a.php'` and `require __DIR__ . '/a.php'`, kept as `./a.php` so
/// the importer's directory is known. Any other expression is computed and
/// not read.
fn include(expression: Node, source: &[u8], graph: &mut FileGraph) {
    let Some(path) = expression.named_child(0) else {
        return;
    };
    let (literal, from_dir) = match path.kind() {
        "string" => (path, false),
        "binary_expression"
            if path
                .child_by_field_name("left")
                .is_some_and(|left| text(left, source) == "__DIR__")
                && path
                    .child_by_field_name("operator")
                    .is_some_and(|operator| text(operator, source) == ".") =>
        {
            let Some(right) = path.child_by_field_name("right") else {
                return;
            };
            (right, true)
        }
        _ => return,
    };
    let mut parts = literal.walk();
    let mut content = literal.named_children(&mut parts);
    let (Some(part), None) = (content.next(), content.next()) else {
        return;
    };
    if literal.kind() != "string" || part.kind() != "string_content" {
        return;
    }
    let written = text(part, source);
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
    graph.imports.push(Reference {
        name: one_line(&name, SIGNATURE_BYTES),
        line: line(expression),
    });
}

/// The parameters of a function or method. A variadic parameter takes any
/// number more; every other is required unless it has a default.
pub(crate) fn arity(function: Node) -> Option<Arity> {
    let mut arity = Arity {
        min: 0,
        max: Some(0),
        receiver: false,
    };
    let list = function.child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    for parameter in list.named_children(&mut cursor) {
        let kind = parameter.kind();
        if kind.contains("comment") || kind == "attribute_list" {
            continue;
        }
        match kind {
            "simple_parameter" | "property_promotion_parameter" => {
                if parameter.child_by_field_name("default_value").is_none() {
                    arity.min += 1;
                }
                arity.max = arity.max.map(|max| max + 1);
            }
            "variadic_parameter" => arity.max = None,
            _ => return None,
        }
    }
    Some(arity)
}
