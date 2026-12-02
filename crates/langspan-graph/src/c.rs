//! C (`.c` and `.h`) and C++ (`.cpp`, `.hpp` and the rest; roadmap D6):
//! definitions, the export rule, signatures and parameter counts. C++ is C's
//! grammar grown, so one walk serves both. `#include` targets are imports
//! (`import_target`), and call sites need no rule of their own.

use crate::calls::{has_child_text, is_field_child, make_symbol, valid_name};
use crate::{
    Arity, FileGraph, Language, SIGNATURE_BYTES, SymbolKind, between, one_line, signature, text,
};
use tree_sitter::Node;

type Found<'a> = (Node<'a>, SymbolKind, Node<'a>, String, Option<Node<'a>>);

/// C and C++ definitions. `None` when `node` is none, so the caller looks at
/// it as a reference; otherwise what `visit` returns.
pub(crate) fn visit(
    language: Language,
    node: Node,
    in_body: bool,
    source: &[u8],
    graph: &mut FileGraph,
) -> Option<Option<usize>> {
    use SymbolKind::{Constant, Function, Method, Module, Type};
    if in_body {
        return None;
    }
    let cpp = matches!(language, Language::Cpp | Language::CppHeader);
    let (name, kind, whole, sig, block) = match node.kind() {
        "function_definition" => (
            declared(node.child_by_field_name("declarator")?)?.0,
            Function,
            node,
            signature(node, source),
            node.child_by_field_name("body"),
        ),
        "preproc_def" | "preproc_function_def" => {
            let function = node.kind() == "preproc_function_def";
            let value = node.child_by_field_name("value");
            let end = value.map_or(node.end_byte(), |v| v.start_byte());
            (
                node.child_by_field_name("name")?,
                if function { Function } else { Constant },
                node,
                between(source, node.start_byte(), end),
                value.filter(|_| function),
            )
        }
        "struct_specifier"
        | "union_specifier"
        | "enum_specifier"
        | "class_specifier"
        | "namespace_definition"
        | "alias_declaration" => {
            let kind = match node.kind() {
                "namespace_definition" => Module,
                "alias_declaration" => Type,
                // `struct order;` declares a type defined elsewhere.
                _ => {
                    node.child_by_field_name("body")?;
                    Type
                }
            };
            (
                node.child_by_field_name("name")?,
                kind,
                node,
                signature(node, source),
                None,
            )
        }
        "enumerator" => {
            let name = node.child_by_field_name("name")?;
            (name, Constant, node, text(name, source).to_owned(), None)
        }
        _ => declarator(cpp, node, source)?,
    };
    let Some(name_text) = valid_name(name, source) else {
        return Some(Some(name.id()));
    };
    let class = member_of(whole).filter(|_| cpp);
    let qualified = name
        .parent()
        .is_some_and(|p| p.kind() == "qualified_identifier");
    let kind = if kind == Function && (class.is_some() || qualified) {
        Method
    } else {
        kind
    };
    // `template <typename T>` leads what it declares.
    let (outer, sig) = match whole
        .parent()
        .filter(|p| p.kind() == "template_declaration")
    {
        Some(template) => {
            let end = template
                .child_by_field_name("parameters")
                .map_or(template.start_byte(), |p| p.end_byte());
            let head = between(source, template.start_byte(), end);
            (
                template,
                one_line(&format!("{head} {sig}"), SIGNATURE_BYTES),
            )
        }
        None => (whole, sig),
    };
    let header = matches!(language, Language::CHeader | Language::CppHeader);
    let linked = matches!(whole.kind(), "function_definition" | "declaration");
    let exported = match class {
        Some(class) => header && public(class, outer, source),
        None if header => true,
        None => {
            linked
                && !has_child_text(whole, "storage_class_specifier", &["static"], source)
                && !(cpp
                    && (anonymous(whole)
                        || (kind == Constant
                            && !has_child_text(
                                whole,
                                "storage_class_specifier",
                                &["extern"],
                                source,
                            ))))
        }
    };
    let mut symbol = make_symbol(name_text, kind, outer, outer, sig, exported, block);
    symbol.end_line = last_line(outer);
    graph.symbols.push(symbol);
    Some(Some(name.id()))
}

fn member_of(declaration: Node) -> Option<Node> {
    let mut parent = declaration.parent()?;
    if parent.kind() == "template_declaration" {
        parent = parent.parent()?;
    }
    (parent.kind() == "field_declaration_list").then_some(parent)
}

fn public(class: Node, member: Node, source: &[u8]) -> bool {
    std::iter::successors(member.prev_sibling(), Node::prev_sibling)
        .find(|n| n.kind() == "access_specifier")
        .map_or_else(
            || class.parent().is_none_or(|o| o.kind() != "class_specifier"),
            |n| text(n, source).starts_with("public"),
        )
}

fn anonymous(node: Node) -> bool {
    std::iter::successors(node.parent(), Node::parent)
        .any(|s| s.kind() == "namespace_definition" && s.child_by_field_name("name").is_none())
}

/// A declarator of a file-scope declaration or `typedef`: a prototype,
/// constant or type name. `None` for variables and C++ data members.
fn declarator<'a>(cpp: bool, node: Node<'a>, source: &[u8]) -> Option<Found<'a>> {
    let parent = node.parent()?;
    let typedef = match parent.kind() {
        "type_definition" => true,
        "declaration" => false,
        "field_declaration" if cpp => false,
        _ => return None,
    };
    if !is_field_child(parent, "declarator", node) {
        return None;
    }
    let (name, function) = declared(node)?;
    let (start, end) = (parent.start_byte(), parent.end_byte());
    if typedef {
        let sig = match parent
            .child_by_field_name("type")
            .and_then(|t| t.child_by_field_name("body"))
        {
            Some(body) => one_line(
                &format!(
                    "{} {}",
                    between(source, start, body.start_byte()),
                    between(source, body.end_byte(), end)
                ),
                SIGNATURE_BYTES,
            ),
            None => between(source, start, end),
        };
        return Some((name, SymbolKind::Type, parent, sig, None));
    }
    if function.is_some() {
        return Some((
            name,
            SymbolKind::Function,
            parent,
            between(source, start, end),
            None,
        ));
    }
    if parent.kind() == "field_declaration" {
        return None;
    }
    let object = match node.kind() {
        "init_declarator" => node.child_by_field_name("declarator")?,
        _ => node,
    };
    if !constant(parent, object, source) {
        return None;
    }
    let first = parent.child_by_field_name("declarator")?;
    let sig = format!(
        "{} {}",
        between(source, start, first.start_byte()),
        text(object, source)
    );
    Some((
        name,
        SymbolKind::Constant,
        parent,
        one_line(&sig, SIGNATURE_BYTES),
        None,
    ))
}

/// The name a declarator declares and the function declarator nearest it
/// (ignoring parentheses), so `int (*f)(int)` is a pointer and
/// `int (*f(void))(int)` is a function.
fn declared(declarator: Node) -> Option<(Node, Option<Node>)> {
    let mut node = declarator;
    let mut function = None;
    loop {
        node = match node.kind() {
            "identifier" | "type_identifier" | "field_identifier" | "destructor_name"
            | "operator_name" => return Some((node, function)),
            "parenthesized_declarator" => node.named_child(0)?,
            "qualified_identifier" | "template_function" => node.child_by_field_name("name")?,
            "function_declarator" => {
                function = Some(node);
                node.child_by_field_name("declarator")?
            }
            "init_declarator" | "pointer_declarator" | "array_declarator" => {
                function = None;
                node.child_by_field_name("declarator")?
            }
            "reference_declarator" => {
                function = None;
                node.named_child(0)?
            }
            _ => return None,
        };
    }
}

/// An object is a constant when it is itself `const` or `constexpr` (for a
/// pointer, the qualifier on the pointer nearest the name).
fn constant(declaration: Node, object: Node, source: &[u8]) -> bool {
    let (mut owner, mut node) = (declaration, Some(object));
    while let Some(pointer) = node.filter(|n| n.kind() == "pointer_declarator") {
        owner = pointer;
        node = pointer.child_by_field_name("declarator");
    }
    has_child_text(owner, "type_qualifier", &["const", "constexpr"], source)
}

/// The last line of `node`. A preprocessor line ends after its newline, at column 0.
fn last_line(node: Node) -> u32 {
    let end = node.end_position();
    let row = if end.column == 0 && end.row > node.start_position().row {
        end.row
    } else {
        end.row + 1
    };
    u32::try_from(row).unwrap_or(u32::MAX)
}

/// A C or C++ function's parameter count. `(void)` takes none; `()` takes
/// none in C++ and has no count in C; `...` and parameter packs are variadic.
pub(crate) fn arity(cpp: bool, function: Node, source: &[u8]) -> Option<Arity> {
    let list = declared(function.child_by_field_name("declarator")?)?
        .1?
        .child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    // C++'s `...` is a bare token, not a node of its own as in C.
    let parameters: Vec<Node> = list
        .children(&mut cursor)
        .filter(|p| !p.kind().contains("comment") && !matches!(p.kind(), "(" | ")" | ","))
        .collect();
    let mut arity = Arity::zero();
    if let [only] = parameters.as_slice()
        && only.child_by_field_name("declarator").is_none()
        && only
            .child_by_field_name("type")
            .is_some_and(|t| text(t, source) == "void")
    {
        return Some(arity);
    }
    if parameters.is_empty() {
        return cpp.then_some(arity);
    }
    for parameter in parameters {
        match parameter.kind() {
            "parameter_declaration" => arity.add(true),
            "optional_parameter_declaration" => arity.add(false),
            "variadic_parameter" | "variadic_parameter_declaration" | "..." => arity.max = None,
            _ => return None,
        }
    }
    Some(arity)
}
