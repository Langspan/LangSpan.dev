//! Swift (`.swift`, roadmap D6): definitions, the export rule, signatures,
//! imports, call sites and parameter counts.

use crate::calls::{
    Arity, Call, child_of_kinds, enclosing_hidden, first_non_meta, has_child_text, is_field_child,
    make_call, make_symbol, named_child_of_kinds, push_import, valid_name,
};
use crate::{
    FileGraph, SIGNATURE_BYTES, Symbol, SymbolKind, between, end_line, has_child_kind, line,
    one_line, text,
};
use tree_sitter::Node;

/// Swift's imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    if kind == "import_declaration" {
        if let Some(path) = named_child_of_kinds(node, &["identifier"]) {
            push_import(graph, text(path, source), node);
        }
        return None;
    }
    if matches!(kind, "simple_identifier" | "type_identifier") {
        return names_definition(node).then_some(None);
    }
    let parent = node.parent().map_or("", |p| p.kind());
    let top = parent == "source_file";
    let member = matches!(parent, "class_body" | "enum_class_body" | "protocol_body");
    let symbol_kind = match kind {
        "function_declaration" if top => SymbolKind::Function,
        "function_declaration"
        | "protocol_function_declaration"
        | "init_declaration"
        | "subscript_declaration"
            if member =>
        {
            SymbolKind::Method
        }
        "class_declaration" if declared_as(node, "extension") => return None,
        "class_declaration" | "typealias_declaration" => SymbolKind::Type,
        "protocol_declaration" => SymbolKind::Interface,
        "enum_entry" => {
            enum_cases(node, source, graph);
            return Some(None);
        }
        "property_declaration" if top && declared_as(node, "let") => {
            let mut cursor = node.walk();
            for pattern in node
                .children_by_field_name("name", &mut cursor)
                .filter(|n| n.kind() == "pattern")
            {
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
            if let Some(name) = node.child_by_field_name("name") {
                push(graph, node, name, symbol_kind, source);
            }
            return Some(None);
        }
    };
    graph.symbols.push(symbol(node, name, symbol_kind, source));
    Some(None)
}

fn push(graph: &mut FileGraph, declaration: Node, name: Node, kind: SymbolKind, source: &[u8]) {
    if matches!(name.kind(), "simple_identifier" | "type_identifier")
        && let Some(name_text) = valid_name(name, source)
    {
        graph
            .symbols
            .push(symbol(declaration, name_text, kind, source));
    }
}

fn symbol(declaration: Node, name: &str, kind: SymbolKind, source: &[u8]) -> Symbol {
    let start = first_non_meta(declaration, "attribute");
    let body = (declaration.kind() != "typealias_declaration")
        .then(|| {
            declaration
                .child_by_field_name("body")
                .or_else(|| child_of_kinds(declaration, &["computed_property", "="]))
        })
        .flatten();
    make_symbol(
        name,
        kind,
        start,
        declaration,
        between(
            source,
            start.start_byte(),
            body.map_or(declaration.end_byte(), |b| b.start_byte()),
        ),
        exported(declaration, source),
        body.filter(|b| b.kind() != "="),
    )
}

/// `case red, green` and `case blue(Int)`: one constant per name up to the next comma.
fn enum_cases(entry: Node, source: &[u8], graph: &mut FileGraph) {
    let mut cursor = entry.walk();
    let parts: Vec<Node> = entry.children(&mut cursor).collect();
    let exported = exported(entry, source);
    for (index, name) in parts.iter().enumerate() {
        if name.kind() != "simple_identifier" {
            continue;
        }
        let Some(name_text) = valid_name(*name, source) else {
            continue;
        };
        let end = parts
            .iter()
            .skip(index + 1)
            .find(|p| p.kind() == ",")
            .map_or(entry.end_byte(), |c| c.start_byte());
        graph.symbols.push(Symbol {
            name: name_text.to_owned(),
            kind: SymbolKind::Constant,
            line: line(*name),
            end_line: end_line(*name),
            signature: one_line(
                String::from_utf8_lossy(source.get(name.start_byte()..end).unwrap_or(&[])).trim(),
                SIGNATURE_BYTES,
            ),
            exported,
            public: exported,
            bytes: name.start_byte()..end.max(name.start_byte()),
            block: None,
            block_digest: None,
        });
    }
}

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
        "pattern" => parent.parent().is_some_and(|prop| {
            prop.kind() == "property_declaration"
                && prop.parent().is_some_and(|f| f.kind() == "source_file")
                && declared_as(prop, "let")
        }),
        _ => false,
    }
}

fn declared_as(declaration: Node, keyword: &str) -> bool {
    let mut cursor = declaration.walk();
    declaration.children(&mut cursor).any(|c| {
        c.kind() == keyword
            || (c.kind() == "value_binding_pattern"
                && c.child_by_field_name("mutability")
                    .is_some_and(|w| w.kind() == keyword))
    })
}

fn exported(declaration: Node, source: &[u8]) -> bool {
    !enclosing_hidden(
        declaration,
        &["class_declaration", "protocol_declaration"],
        |node| {
            child_of_kinds(node, &["modifiers"]).is_some_and(|mods| {
                has_child_text(
                    mods,
                    "visibility_modifier",
                    &["private", "fileprivate"],
                    source,
                )
            })
        },
    )
}

/// A Swift call (`f(x)`, `a.f(x)`, `a?.f(x)`, `T(x)`, trailing closures).
/// Subscripts (`items[0]`) and computed callees are left out.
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
    if name.kind() != "simple_identifier" {
        return None;
    }
    let suffix = named_child_of_kinds(node, &["call_suffix"])?;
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
                    .filter(|a| a.kind() == "value_argument")
                    .count();
                count += u32::try_from(given).unwrap_or(u32::MAX);
            }
            "lambda_literal" => count += 1,
            _ => {}
        }
    }
    make_call(name, node, node, Some(count), member, source)
}

/// The parameters of a function, `init` or `subscript`. Defaults make one
/// optional and `T...` takes any number.
pub(crate) fn arity(function: Node) -> Option<Arity> {
    let mut arity = Arity::zero();
    let (mut inside, mut required) = (false, false);
    let mut cursor = function.walk();
    for child in function.children(&mut cursor) {
        match child.kind() {
            "(" if !inside => inside = true,
            ")" if inside => return Some(arity),
            _ if !inside => {}
            "," => {}
            k if k.contains("comment") => {}
            "parameter" if has_child_kind(child, "...") => {
                arity.max = None;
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
            }
            _ if is_field_child(function, "default_value", child) => {}
            _ => return None,
        }
    }
    None
}
