//! Kotlin (`.kt`, `.kts`, roadmap D6): definitions, the export rule,
//! signatures, imports, call sites and parameter counts.
//!
//! A `fun` at the top of a file is a function and one in a class, object or
//! interface body is a method; a `fun` inside another function is local and
//! not a definition. A class (data, enum, sealed and the rest), an `object`
//! and a `typealias` are types; an `interface` is an interface. A `const
//! val`, a `val` at the top of a file and an enum entry are constants; any
//! other property is not a definition, as in Java. Kotlin's default is
//! `public`: a `private` or `internal` modifier unexports a definition and
//! every member of it (`internal` stays inside its module). The `package` header is neither a
//! symbol nor a reference; an import is resolved under the directories above
//! the importer (see `resolve.rs`), which is where the package's root is.
//! An annotation is not part of a definition's signature or bytes.

use crate::calls::{Arity, Call};
use crate::{
    FileGraph, NAME_BYTES, Reference, SIGNATURE_BYTES, Symbol, SymbolKind, between, end_line, line,
    one_line, text,
};
use tree_sitter::Node;

/// Kotlin's imports and definitions. `None` when `node` is neither, so the
/// caller looks at it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(node: Node, source: &[u8], graph: &mut FileGraph) -> Option<Option<usize>> {
    let kind = node.kind();
    match kind {
        "import" => {
            import(node, source, graph);
            // The imported names are still references, as in Java.
            return None;
        }
        // Not a symbol, as a Java package is not: its name is not a mention
        // of a type of the same name.
        "package_header" => {
            let mut cursor = node.walk();
            let name = node
                .named_children(&mut cursor)
                .find(|child| child.kind() == "qualified_identifier");
            return Some(name.map(|name| name.id()));
        }
        _ => {}
    }
    let parent = node.parent().map_or("", |parent| parent.kind());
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
        // A `var` can be reassigned, so it is not a constant.
        "property_declaration"
            if has_keyword(node, "val") && (top || (member && is_const(node, source))) =>
        {
            let mut cursor = node.walk();
            let declaration = node
                .named_children(&mut cursor)
                .find(|child| child.kind() == "variable_declaration")?;
            (SymbolKind::Constant, declaration.named_child(0)?)
        }
        _ => return None,
    };
    let name_text = text(name, source);
    if name.kind() != "identifier" || name_text.is_empty() || name_text.len() > NAME_BYTES {
        return Some(Some(name.id()));
    }
    let start = first_part(node);
    let body = body(node);
    graph.symbols.push(Symbol {
        name: name_text.to_owned(),
        kind: symbol_kind,
        line: line(start),
        end_line: end_line(node),
        signature: between(
            source,
            start.start_byte(),
            body.map_or(node.end_byte(), |body| body.start_byte()),
        ),
        exported: exported(node, source),
        bytes: start.start_byte()..node.end_byte(),
        block: matches!(symbol_kind, SymbolKind::Function | SymbolKind::Method)
            .then_some(body)
            .flatten()
            .map(|body| body.byte_range()),
        block_digest: None,
    });
    Some(Some(name.id()))
}

fn has_keyword(node: Node, keyword: &str) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| !child.is_named() && child.kind() == keyword)
}

/// The words of a declaration's `modifiers`, such as `private` and `const`.
fn modifiers<'a>(declaration: Node, source: &'a [u8]) -> Vec<&'a str> {
    let mut cursor = declaration.walk();
    let Some(list) = declaration
        .children(&mut cursor)
        .find(|child| child.kind() == "modifiers")
    else {
        return Vec::new();
    };
    let mut inner = list.walk();
    list.named_children(&mut inner)
        .filter(|modifier| modifier.kind() != "annotation")
        .map(|modifier| text(modifier, source))
        .collect()
}

fn is_const(property: Node, source: &[u8]) -> bool {
    modifiers(property, source).contains(&"const")
}

/// Enclosing declarations looked at for a `private` or `internal` one. A
/// member nested deeper is judged by the nearest ones only: the depth is the
/// source's to choose, and each step up costs a walk from the root.
const ENCLOSING: usize = 16;

/// Whether other files can reach a definition: unless it, or a class or
/// object around it, is `private` or `internal`.
fn exported(declaration: Node, source: &[u8]) -> bool {
    let hidden = |node: Node| {
        modifiers(node, source)
            .iter()
            .any(|modifier| matches!(*modifier, "private" | "internal"))
    };
    if hidden(declaration) {
        return false;
    }
    let mut current = declaration;
    for _ in 0..ENCLOSING {
        let Some(parent) = current.parent() else {
            break;
        };
        if matches!(
            parent.kind(),
            "class_declaration" | "object_declaration" | "companion_object"
        ) && hidden(parent)
        {
            return false;
        }
        current = parent;
    }
    true
}

/// The declaration's first part that is not an annotation (`@Deprecated`),
/// so a changed annotation is not a changed interface.
fn first_part(declaration: Node) -> Node {
    let mut cursor = declaration.walk();
    for child in declaration.children(&mut cursor) {
        if child.kind() != "modifiers" {
            return child;
        }
        let mut inner = child.walk();
        let first = child.children(&mut inner).find(|modifier| {
            modifier.kind() != "annotation" && !modifier.kind().contains("comment")
        });
        if let Some(first) = first {
            return first;
        }
    }
    declaration
}

/// What follows a declaration's signature: a function's body (`{ ... }` or
/// `= expression`), a class's body, a property's value. A `typealias` has
/// none: the aliased type is its interface.
fn body(declaration: Node) -> Option<Node> {
    if declaration.kind() == "type_alias" {
        return None;
    }
    let mut cursor = declaration.walk();
    declaration.children(&mut cursor).find(|child| {
        matches!(
            child.kind(),
            "function_body" | "class_body" | "enum_class_body" | "=" | "property_delegate"
        )
    })
}

/// `import a.b.C`, `import a.b.*` and `import a.b.C as D`: the imported
/// path, with its asterisk and without its alias.
fn import(node: Node, source: &[u8], graph: &mut FileGraph) {
    let mut cursor = node.walk();
    let Some(path) = node
        .named_children(&mut cursor)
        .find(|child| child.kind() == "qualified_identifier")
    else {
        return;
    };
    let mut written = text(path, source).to_owned();
    if has_keyword(node, "*") {
        written.push_str(".*");
    }
    graph.imports.push(Reference {
        name: one_line(&written, SIGNATURE_BYTES),
        line: line(node),
    });
}

/// A Kotlin call: `f(x)`, `a.f(x)`, `a?.f(x)`, a constructor call `T(x)`,
/// and a call with a trailing lambda, `f(x) { ... }` or `f { ... }`, whose
/// lambda is one more argument. A spread argument (`*items`) makes the count
/// unknown. A call of a computed callee names nothing and is left out.
pub(crate) fn call_site(node: Node, source: &[u8]) -> Option<Call> {
    if node.kind() != "call_expression" {
        return None;
    }
    let callee = node.named_child(0)?;
    let (name, member) = match callee.kind() {
        "identifier" => (callee, false),
        "navigation_expression" => {
            let mut cursor = callee.walk();
            let last = callee.named_children(&mut cursor).last()?;
            (last, true)
        }
        // `f(x) { ... }`: the inner call is the one reported.
        _ => return None,
    };
    let name_text = text(name, source);
    if name.kind() != "identifier" || name_text.is_empty() || name_text.len() > NAME_BYTES {
        return None;
    }
    let mut count = 0u32;
    let mut known = true;
    let mut end = node;
    let mut cursor = node.walk();
    for part in node.named_children(&mut cursor) {
        match part.kind() {
            "value_arguments" => {
                let mut inner = part.walk();
                for argument in part.named_children(&mut inner) {
                    if argument.kind() != "value_argument" {
                        continue;
                    }
                    let spread = argument
                        .named_child(0)
                        .is_some_and(|value| value.kind() == "spread_expression");
                    known &= !spread;
                    count += 1;
                }
            }
            "annotated_lambda" => count += 1,
            _ => {}
        }
    }
    // `f(x) { ... }` parses as a call of the call `f(x)`.
    if let Some(outer) = node.parent()
        && outer.kind() == "call_expression"
        && outer
            .named_child(0)
            .is_some_and(|first| first.id() == node.id())
    {
        let mut cursor = outer.walk();
        let lambdas = outer
            .named_children(&mut cursor)
            .filter(|part| part.kind() == "annotated_lambda")
            .count();
        count += u32::try_from(lambdas).unwrap_or(u32::MAX);
        end = outer;
    }
    Some(Call {
        name: name_text.to_owned(),
        line: line(name),
        lines: (line(node), end_line(end)),
        args: known.then_some(count),
        member,
    })
}

/// The parameters of a function. A default (`= value`, which follows its
/// parameter) makes one optional, and a `vararg` parameter takes any number.
pub(crate) fn arity(function: Node, source: &[u8]) -> Option<Arity> {
    let mut arity = Arity {
        min: 0,
        max: Some(0),
        receiver: false,
    };
    let mut cursor = function.walk();
    let list = function
        .children(&mut cursor)
        .find(|child| child.kind() == "function_value_parameters")?;
    let mut vararg = false;
    // The last parameter counted in `min`, and whether a default is being read.
    let mut required = false;
    let mut default = false;
    let mut inner = list.walk();
    for child in list.children(&mut inner) {
        match child.kind() {
            "," => default = false,
            // The default's value.
            _ if default => {}
            "(" | ")" => {}
            kind if kind.contains("comment") => {}
            "parameter_modifiers" => {
                vararg |= text(child, source)
                    .split_whitespace()
                    .any(|word| word == "vararg");
            }
            "parameter" if vararg => {
                arity.max = None;
                vararg = false;
                required = false;
            }
            "parameter" => {
                arity.min += 1;
                arity.max = arity.max.map(|max| max + 1);
                required = true;
            }
            // The default of the parameter before it.
            "=" => {
                if required {
                    arity.min = arity.min.saturating_sub(1);
                }
                required = false;
                default = true;
            }
            // Anything else: the count would be a guess.
            _ => return None,
        }
    }
    Some(arity)
}
