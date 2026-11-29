//! Swift (`.swift`, roadmap D6): definitions, the export rule, signatures,
//! imports, call sites and parameter counts.
//!
//! A `func` at the top of a file is a function; a `func`, `init` or
//! `subscript` in a type, an `extension` or a `protocol` is a method; a
//! `func` inside another function is local and not a definition. A `class`,
//! `struct`, `enum`, `actor` and `typealias` are types and a `protocol` an
//! interface; an `extension` is not a type of its own, and its name is a
//! mention of the type it extends. A `let` at the top of a file and each
//! enum `case` are constants; any other property is not a definition.
//!
//! Swift's default access is `internal`, which the module's other files can
//! use, so a definition is exported unless it, or a type or extension around
//! it, is `private` or `fileprivate`. `import Module` names a module, not a
//! file, and is recorded without being resolved. An attribute (`@objc`) is
//! not part of a definition's signature or bytes; argument labels are.

use crate::calls::{Arity, Call};
use crate::{
    FileGraph, NAME_BYTES, Reference, SIGNATURE_BYTES, Symbol, SymbolKind, between, end_line, line,
    one_line, text,
};
use tree_sitter::Node;

/// Swift's imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    if kind == "import_declaration" {
        import(node, source, graph);
        // The imported names are still references, as in Java.
        return None;
    }
    // A name a definition below gives is not also a mention of it.
    if matches!(kind, "simple_identifier" | "type_identifier") {
        return names_definition(node).then_some(None);
    }
    let parent = node.parent().map_or("", |parent| parent.kind());
    let top = parent == "source_file";
    let member = matches!(parent, "class_body" | "enum_class_body" | "protocol_body");
    let symbol_kind = match kind {
        "function_declaration" if top => SymbolKind::Function,
        "function_declaration" | "protocol_function_declaration" if member => SymbolKind::Method,
        "init_declaration" | "subscript_declaration" if member => SymbolKind::Method,
        "class_declaration" if declared_as(node, "extension") => return None,
        "class_declaration" | "typealias_declaration" => SymbolKind::Type,
        "protocol_declaration" => SymbolKind::Interface,
        "enum_entry" => {
            enum_cases(node, source, graph);
            return Some(None);
        }
        "property_declaration" if top && declared_as(node, "let") => {
            let mut cursor = node.walk();
            let patterns: Vec<Node> = node
                .children_by_field_name("name", &mut cursor)
                .filter(|name| name.kind() == "pattern")
                .collect();
            for pattern in patterns {
                if let Some(name) = pattern.child_by_field_name("bound_identifier") {
                    push(graph, node, name, SymbolKind::Constant, source);
                }
            }
            return Some(None);
        }
        _ => return None,
    };
    let name = match kind {
        "init_declaration" => "init",
        "subscript_declaration" => "subscript",
        _ => {
            let Some(name) = node.child_by_field_name("name") else {
                return Some(None);
            };
            push(graph, node, name, symbol_kind, source);
            return Some(None);
        }
    };
    graph.symbols.push(symbol(node, name, symbol_kind, source));
    Some(None)
}

/// Record the definition `declaration` named by `name`, unless the name is
/// not a plain identifier or is too long to record.
fn push(graph: &mut FileGraph, declaration: Node, name: Node, kind: SymbolKind, source: &[u8]) {
    let name_text = text(name, source);
    if !matches!(name.kind(), "simple_identifier" | "type_identifier")
        || name_text.is_empty()
        || name_text.len() > NAME_BYTES
    {
        return;
    }
    graph
        .symbols
        .push(symbol(declaration, name_text, kind, source));
}

fn symbol(declaration: Node, name: &str, kind: SymbolKind, source: &[u8]) -> Symbol {
    let start = first_part(declaration);
    let body = body(declaration);
    Symbol {
        name: name.to_owned(),
        kind,
        line: line(start),
        end_line: end_line(declaration),
        signature: between(
            source,
            start.start_byte(),
            body.map_or(declaration.end_byte(), |body| body.start_byte()),
        ),
        exported: exported(declaration, source),
        bytes: start.start_byte()..declaration.end_byte(),
        block: matches!(kind, SymbolKind::Function | SymbolKind::Method)
            .then_some(body)
            .flatten()
            .filter(|body| body.kind() != "=")
            .map(|body| body.byte_range()),
        block_digest: None,
    }
}

/// `case red, green` and `case blue(Int)`: one constant per name, whose
/// signature is that name and what follows it up to the next comma (its
/// associated values or raw value).
fn enum_cases(entry: Node, source: &[u8], graph: &mut FileGraph) {
    let mut cursor = entry.walk();
    let parts: Vec<Node> = entry.children(&mut cursor).collect();
    for (index, name) in parts.iter().enumerate() {
        if name.kind() != "simple_identifier" {
            continue;
        }
        let name_text = text(*name, source);
        if name_text.is_empty() || name_text.len() > NAME_BYTES {
            continue;
        }
        let end = parts
            .iter()
            .skip(index + 1)
            .find(|part| part.kind() == ",")
            .map_or(entry.end_byte(), |comma| comma.start_byte());
        graph.symbols.push(Symbol {
            name: name_text.to_owned(),
            kind: SymbolKind::Constant,
            line: line(*name),
            end_line: end_line(*name),
            signature: one_line(
                String::from_utf8_lossy(source.get(name.start_byte()..end).unwrap_or(&[])).trim(),
                SIGNATURE_BYTES,
            ),
            exported: exported(entry, source),
            bytes: name.start_byte()..end.max(name.start_byte()),
            block: None,
            block_digest: None,
        });
    }
}

/// Whether `name` is the name a definition gives: a function's, a type's or
/// protocol's, an enum case's or a top-level constant's. A local function's
/// name is one too: it is not a mention of anything else.
fn names_definition(name: Node) -> bool {
    let Some(parent) = name.parent() else {
        return false;
    };
    match parent.kind() {
        "enum_entry" => true,
        "function_declaration"
        | "protocol_function_declaration"
        | "class_declaration"
        | "protocol_declaration"
        | "typealias_declaration" => parent
            .child_by_field_name("name")
            .is_some_and(|first| first.id() == name.id()),
        "pattern" => parent.parent().is_some_and(|property| {
            property.kind() == "property_declaration"
                && property
                    .parent()
                    .is_some_and(|file| file.kind() == "source_file")
                && declared_as(property, "let")
        }),
        _ => false,
    }
}

/// Whether `declaration` is introduced by `keyword`: `extension`, `let`.
fn declared_as(declaration: Node, keyword: &str) -> bool {
    let mut cursor = declaration.walk();
    declaration.children(&mut cursor).any(|child| {
        child.kind() == keyword
            || (child.kind() == "value_binding_pattern"
                && child
                    .child_by_field_name("mutability")
                    .is_some_and(|word| word.kind() == keyword))
    })
}

/// Enclosing declarations looked at for a `private` or `fileprivate` one. A
/// member nested deeper is judged by the nearest ones only: the depth is the
/// source's to choose, and each step up costs a walk from the root.
const ENCLOSING: usize = 16;

/// Whether the module's other files can reach a definition: unless it, or a
/// type, extension or protocol around it, is `private` or `fileprivate`.
/// `private(set)` hides a setter only.
fn exported(declaration: Node, source: &[u8]) -> bool {
    let hidden = |node: Node| {
        let mut cursor = node.walk();
        let Some(modifiers) = node
            .children(&mut cursor)
            .find(|child| child.kind() == "modifiers")
        else {
            return false;
        };
        let mut inner = modifiers.walk();
        modifiers.named_children(&mut inner).any(|modifier| {
            modifier.kind() == "visibility_modifier"
                && matches!(text(modifier, source), "private" | "fileprivate")
        })
    };
    if hidden(declaration) {
        return false;
    }
    let mut current = declaration;
    for _ in 0..ENCLOSING {
        let Some(parent) = current.parent() else {
            break;
        };
        if matches!(parent.kind(), "class_declaration" | "protocol_declaration") && hidden(parent) {
            return false;
        }
        current = parent;
    }
    true
}

/// The declaration's first part that is not an attribute (`@objc`), so a
/// changed attribute is not a changed interface.
fn first_part(declaration: Node) -> Node {
    let mut cursor = declaration.walk();
    for child in declaration.children(&mut cursor) {
        if child.kind() != "modifiers" {
            return child;
        }
        let mut inner = child.walk();
        let first = child.children(&mut inner).find(|modifier| {
            modifier.kind() != "attribute" && !modifier.kind().contains("comment")
        });
        if let Some(first) = first {
            return first;
        }
    }
    declaration
}

/// What follows a declaration's signature: a function's or type's body, a
/// subscript's accessors, a constant's value. A `typealias` has none: the
/// aliased type is its interface.
fn body(declaration: Node) -> Option<Node> {
    if declaration.kind() == "typealias_declaration" {
        return None;
    }
    if let Some(body) = declaration.child_by_field_name("body") {
        return Some(body);
    }
    let mut cursor = declaration.walk();
    declaration
        .children(&mut cursor)
        .find(|child| matches!(child.kind(), "computed_property" | "="))
}

/// `import Foundation` and `import struct Shop.Cart`: the imported path.
fn import(node: Node, source: &[u8], graph: &mut FileGraph) {
    let mut cursor = node.walk();
    let Some(path) = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == "identifier")
    else {
        return;
    };
    graph.imports.push(Reference {
        name: one_line(text(path, source), SIGNATURE_BYTES),
        line: line(node),
    });
}

/// A Swift call: `f(x)`, `a.f(x)`, `a?.f(x)`, a type's initializer `T(x)`,
/// and a call with trailing closures, `f(x) { ... }`, `f { ... }` or
/// `f { ... } done: { ... }`, each closure one more argument. A subscript
/// (`items[0]`) is not a call, and a call of a computed callee names
/// nothing and is left out.
pub(crate) fn call_site(node: Node, source: &[u8]) -> Option<Call> {
    if node.kind() != "call_expression" {
        return None;
    }
    let callee = node.named_child(0)?;
    let (name, member) = match callee.kind() {
        "simple_identifier" => (callee, false),
        "navigation_expression" => (
            callee
                .child_by_field_name("suffix")?
                .child_by_field_name("suffix")?,
            true,
        ),
        _ => return None,
    };
    let name_text = text(name, source);
    if name.kind() != "simple_identifier" || name_text.is_empty() || name_text.len() > NAME_BYTES {
        return None;
    }
    let mut cursor = node.walk();
    let suffix = node
        .named_children(&mut cursor)
        .find(|part| part.kind() == "call_suffix")?;
    let mut count = 0u32;
    let mut inner = suffix.walk();
    for part in suffix.named_children(&mut inner) {
        match part.kind() {
            "value_arguments" => {
                if part.child(0).is_some_and(|open| open.kind() == "[") {
                    return None;
                }
                let mut arguments = part.walk();
                let given = part
                    .named_children(&mut arguments)
                    .filter(|argument| argument.kind() == "value_argument")
                    .count();
                count += u32::try_from(given).unwrap_or(u32::MAX);
            }
            "lambda_literal" => count += 1,
            _ => {}
        }
    }
    Some(Call {
        name: name_text.to_owned(),
        line: line(name),
        lines: (line(node), end_line(node)),
        args: Some(count),
        member,
    })
}

/// The parameters of a function, `init` or `subscript`. A default
/// (`= value`, which follows its parameter) makes one optional, and a
/// variadic `T...` takes any number.
pub(crate) fn arity(function: Node) -> Option<Arity> {
    let mut arity = Arity {
        min: 0,
        max: Some(0),
        receiver: false,
    };
    let mut cursor = function.walk();
    let mut inside = false;
    // Whether the last parameter counted in `min` can take a default.
    let mut required = false;
    for child in function.children(&mut cursor) {
        match child.kind() {
            "(" if !inside => inside = true,
            ")" if inside => return Some(arity),
            _ if !inside => {}
            "," => {}
            kind if kind.contains("comment") => {}
            "parameter" if has_child(child, "...") => {
                arity.max = None;
                required = false;
            }
            "parameter" => {
                arity.min += 1;
                arity.max = arity.max.map(|max| max + 1);
                required = true;
            }
            "=" => {
                if required {
                    arity.min = arity.min.saturating_sub(1);
                }
                required = false;
            }
            // The default's value, after its `=`.
            _ if child_is_default(function, child) => {}
            // Anything else: the count would be a guess.
            _ => return None,
        }
    }
    None
}

fn has_child(node: Node, kind: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor).any(|child| child.kind() == kind)
}

fn child_is_default(function: Node, child: Node) -> bool {
    let mut cursor = function.walk();
    function
        .children_by_field_name("default_value", &mut cursor)
        .any(|value| value.id() == child.id())
}
