//! C# (`.cs`, roadmap D6): definitions, the export rule, signatures and
//! imports. Call sites and parameter counts are in `calls.rs`.

use crate::calls::{child_of_kinds, make_symbol, push_import, valid_name};
use crate::{FileGraph, SIGNATURE_BYTES, SymbolKind, between, has_child_kind, one_line, text};
use tree_sitter::Node;

/// C#'s imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    match kind {
        "using_directive" => {
            let mut cursor = node.walk();
            let target = node
                .named_children(&mut cursor)
                .filter(|child| !child.kind().contains("comment"))
                .last()?;
            push_import(graph, text(target, source), node);
            // The imported names are still references.
            return None;
        }
        // Not a symbol, as a Java package is not: its name is not a type mention.
        "namespace_declaration" | "file_scoped_namespace_declaration" => {
            return Some(node.child_by_field_name("name").map(|n| n.id()));
        }
        _ => {}
    }
    let symbol_kind = match kind {
        "variable_declarator" if constant(node, source) => SymbolKind::Constant,
        "class_declaration"
        | "struct_declaration"
        | "record_declaration"
        | "enum_declaration"
        | "delegate_declaration" => SymbolKind::Type,
        "interface_declaration" => SymbolKind::Interface,
        "method_declaration" | "constructor_declaration" | "property_declaration" => {
            SymbolKind::Method
        }
        "enum_member_declaration" => SymbolKind::Constant,
        _ => return None,
    };
    let name = node.child_by_field_name("name")?;
    let Some(name_text) = valid_name(name, source) else {
        return Some(Some(name.id()));
    };
    let whole = declaration(node);
    let start = start(whole);
    // A property has no body block here, so two properties pair by lines only.
    let block = matches!(kind, "method_declaration" | "constructor_declaration")
        .then(|| node.child_by_field_name("body"))
        .flatten();
    graph.symbols.push(make_symbol(
        name_text,
        symbol_kind,
        start,
        whole,
        signature(node, name_text, source),
        exported(node, source),
        block,
    ));
    Some(Some(name.id()))
}

/// The declaration a definition's modifiers belong to (for a constant, its field).
fn declaration(node: Node) -> Node {
    if node.kind() == "variable_declarator"
        && let Some(field) = node.parent().and_then(|d| d.parent())
    {
        return field;
    }
    node
}

fn modifiers<'a>(declaration: Node, source: &'a [u8]) -> Vec<&'a str> {
    let mut cursor = declaration.walk();
    declaration
        .children(&mut cursor)
        .filter(|child| child.kind() == "modifier")
        .map(|modifier| text(modifier, source))
        .collect()
}

/// A field declares constants when it is `const` or `static readonly`.
fn constant(declarator: Node, source: &[u8]) -> bool {
    let field = declaration(declarator);
    if field.kind() != "field_declaration" {
        return false;
    }
    let keywords = modifiers(field, source);
    keywords.contains(&"const") || (keywords.contains(&"static") && keywords.contains(&"readonly"))
}

/// What another assembly can reach: `public`, `protected` and
/// `protected internal`, plus enum members and non-private/non-internal
/// interface members. Explicit interface implementations are excluded.
fn exported(node: Node, source: &[u8]) -> bool {
    if node.kind() == "enum_member_declaration" {
        return true;
    }
    let declaration = declaration(node);
    if has_child_kind(declaration, "explicit_interface_specifier") {
        return false;
    }
    let modifiers = modifiers(declaration, source);
    let has = |keyword: &str| modifiers.contains(&keyword);
    let in_interface = declaration
        .parent()
        .filter(|body| body.kind() == "declaration_list")
        .and_then(|body| body.parent())
        .is_some_and(|owner| owner.kind() == "interface_declaration");
    if in_interface {
        return !has("private") && (!has("internal") || has("protected"));
    }
    has("public") || (has("protected") && !has("private"))
}

/// The first node after leading attributes and comments.
fn start(node: Node) -> Node {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .find(|child| child.kind() != "attribute_list" && !child.kind().contains("comment"))
        .unwrap_or(node)
}

/// The declaration up to its body (or `: base(...)`/`: this(...)` initializer),
/// without leading attributes. Properties show their accessors without bodies.
fn signature(node: Node, name: &str, source: &[u8]) -> String {
    let from = start(declaration(node)).start_byte();
    match node.kind() {
        "enum_member_declaration" => name.to_owned(),
        "variable_declarator" => {
            let kind_end = node
                .parent()
                .and_then(|d| d.child_by_field_name("type"))
                .map_or(from, |t| t.end_byte());
            one_line(
                &format!("{} {name}", between(source, from, kind_end)),
                SIGNATURE_BYTES,
            )
        }
        "property_declaration" => {
            let accessors = node.child_by_field_name("accessors");
            let arrow = node
                .child_by_field_name("value")
                .filter(|v| v.kind() == "arrow_expression_clause");
            let end = accessors
                .or(arrow)
                .map_or(node.end_byte(), |p| p.start_byte());
            let listed: Vec<String> = match (accessors, arrow) {
                (Some(accessors), _) => {
                    let mut cursor = accessors.walk();
                    accessors
                        .named_children(&mut cursor)
                        .filter(|a| a.kind() == "accessor_declaration")
                        .map(|a| {
                            let mut words = modifiers(a, source);
                            words.extend(a.child_by_field_name("name").map(|n| text(n, source)));
                            format!("{};", words.join(" "))
                        })
                        .collect()
                }
                (None, Some(_)) => vec!["get;".to_owned()],
                (None, None) => Vec::new(),
            };
            let declared = between(source, from, end);
            if listed.is_empty() {
                declared
            } else {
                one_line(
                    &format!("{declared} {{ {} }}", listed.join(" ")),
                    SIGNATURE_BYTES,
                )
            }
        }
        _ => {
            let end = child_of_kinds(node, &["constructor_initializer"])
                .or_else(|| node.child_by_field_name("body"))
                .map_or(node.end_byte(), |part| part.start_byte());
            between(source, from, end)
        }
    }
}
