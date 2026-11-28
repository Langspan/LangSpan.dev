//! C (`.c` and `.h`, roadmap D6): definitions, the export rule, signatures
//! and parameter counts. `#include` targets are imports (`import_target`),
//! and call sites need no rule of their own.

use crate::{
    Arity, FileGraph, Language, NAME_BYTES, SIGNATURE_BYTES, Symbol, SymbolKind, between, line,
    one_line, signature, text,
};
use tree_sitter::Node;

/// A definition as found: its name, kind, whole declaration, signature and
/// body.
type Found<'a> = (Node<'a>, SymbolKind, Node<'a>, String, Option<Node<'a>>);

/// C's definitions. `None` when `node` is none, so the caller looks at it
/// as a reference; otherwise what `visit` returns.
///
/// Functions (definitions, prototypes and function-like macros), types
/// (`struct`, `union` and `enum` with a body, and each `typedef` name) and
/// constants (object-like macros, enumerators, and file-scope objects that
/// are themselves `const`). A variable is not a definition, nor is anything
/// declared in a function's body (`in_body`).
///
/// C's own export rule: in a header, everything, since every file that
/// includes it can use it, `static inline` functions and macros included.
/// In a `.c` file, what has external linkage, so another translation unit
/// can call or read it: a function or object that is not `static`. A type,
/// macro or enumerator in a `.c` file has no linkage and reaches no other
/// file.
pub(crate) fn visit(
    language: Language,
    node: Node,
    in_body: bool,
    source: &[u8],
    graph: &mut FileGraph,
) -> Option<Option<usize>> {
    use SymbolKind::{Constant, Function, Type};
    if in_body {
        return None;
    }
    let (name, kind, whole, signature, block) = match node.kind() {
        "function_definition" => (
            declared(node.child_by_field_name("declarator")?)?.0,
            Function,
            node,
            signature(node, source),
            node.child_by_field_name("body"),
        ),
        // A macro's signature ends before its value, as a Java constant's
        // does; a function-like macro's value is its body.
        "preproc_def" | "preproc_function_def" => {
            let function = node.kind() == "preproc_function_def";
            let value = node.child_by_field_name("value");
            let end = value.map_or(node.end_byte(), |value| value.start_byte());
            (
                node.child_by_field_name("name")?,
                if function { Function } else { Constant },
                node,
                between(source, node.start_byte(), end),
                value.filter(|_| function),
            )
        }
        // `struct order;` declares a type defined elsewhere.
        "struct_specifier" | "union_specifier" | "enum_specifier" => {
            node.child_by_field_name("body")?;
            let name = node.child_by_field_name("name")?;
            (name, Type, node, signature(node, source), None)
        }
        "enumerator" => {
            let name = node.child_by_field_name("name")?;
            (name, Constant, node, text(name, source).to_owned(), None)
        }
        _ => declarator(node, source)?,
    };
    let name_text = text(name, source);
    if name_text.is_empty() || name_text.len() > NAME_BYTES {
        return Some(Some(name.id()));
    }
    let linked = matches!(whole.kind(), "function_definition" | "declaration");
    graph.symbols.push(Symbol {
        name: name_text.to_owned(),
        kind,
        line: line(whole),
        end_line: last_line(whole),
        signature,
        exported: language == Language::CHeader || (linked && !is_static(whole, source)),
        bytes: whole.byte_range(),
        block: block.map(|block| block.byte_range()),
        block_digest: None,
    });
    Some(Some(name.id()))
}

/// A declarator of a file-scope declaration or of a `typedef`: a function's
/// prototype, a constant or a type's name. `None` for a variable.
fn declarator<'a>(node: Node<'a>, source: &[u8]) -> Option<Found<'a>> {
    let parent = node.parent()?;
    let typedef = match parent.kind() {
        "type_definition" => true,
        "declaration" => false,
        _ => return None,
    };
    let mut cursor = parent.walk();
    if !parent
        .children_by_field_name("declarator", &mut cursor)
        .any(|declarator| declarator.id() == node.id())
    {
        return None;
    }
    let (name, function) = declared(node)?;
    let (start, end) = (parent.start_byte(), parent.end_byte());
    if typedef {
        return Some((
            name,
            SymbolKind::Type,
            parent,
            typedef_signature(parent, source),
            None,
        ));
    }
    if function.is_some() {
        let prototype = between(source, start, end);
        return Some((name, SymbolKind::Function, parent, prototype, None));
    }
    let object = match node.kind() {
        "init_declarator" => node.child_by_field_name("declarator")?,
        _ => node,
    };
    if !constant(parent, object, source) {
        return None;
    }
    // `const int A = 1, B = 2;`: what comes before the first declarator,
    // then this one without its value.
    let first = parent.child_by_field_name("declarator")?;
    let signature = format!(
        "{} {}",
        between(source, start, first.start_byte()),
        text(object, source)
    );
    Some((
        name,
        SymbolKind::Constant,
        parent,
        one_line(&signature, SIGNATURE_BYTES),
        None,
    ))
}

/// The name a declarator declares, and the function declarator that makes
/// it a function: the one nearest the name, apart from parentheses. So
/// `int (*f)(int)` declares a pointer, and `int (*f(void))(int)` a function
/// that returns one.
pub(crate) fn declared(declarator: Node) -> Option<(Node, Option<Node>)> {
    let mut node = declarator;
    let mut function = None;
    loop {
        node = match node.kind() {
            "identifier" | "type_identifier" => return Some((node, function)),
            "parenthesized_declarator" => node.named_child(0)?,
            "function_declarator" => {
                function = Some(node);
                node.child_by_field_name("declarator")?
            }
            "init_declarator" | "pointer_declarator" | "array_declarator" => {
                function = None;
                node.child_by_field_name("declarator")?
            }
            _ => return None,
        };
    }
}

/// An object is a constant when it is itself `const`: `const int A`,
/// `int const A` or `const char *const NAME`, where the qualifier of the
/// pointer nearest the name is the object's own. A pointer to constant data
/// (`const char *name`) can be pointed elsewhere, so it is not one.
fn constant(declaration: Node, object: Node, source: &[u8]) -> bool {
    let mut owner = declaration;
    let mut node = Some(object);
    while let Some(pointer) = node.filter(|node| node.kind() == "pointer_declarator") {
        owner = pointer;
        node = pointer.child_by_field_name("declarator");
    }
    has_keyword(owner, "type_qualifier", "const", source)
}

fn is_static(declaration: Node, source: &[u8]) -> bool {
    has_keyword(declaration, "storage_class_specifier", "static", source)
}

fn has_keyword(node: Node, kind: &str, keyword: &str, source: &[u8]) -> bool {
    let mut cursor = node.walk();
    node.children(&mut cursor)
        .any(|child| child.kind() == kind && text(child, source) == keyword)
}

/// A `typedef` without the body of the `struct`, `union` or `enum` it
/// defines, whose members are that type's own: `typedef struct order
/// order_t`.
fn typedef_signature(typedef: Node, source: &[u8]) -> String {
    let (start, end) = (typedef.start_byte(), typedef.end_byte());
    let body = typedef
        .child_by_field_name("type")
        .and_then(|kind| kind.child_by_field_name("body"));
    match body {
        Some(body) => one_line(
            &format!(
                "{} {}",
                between(source, start, body.start_byte()),
                between(source, body.end_byte(), end)
            ),
            SIGNATURE_BYTES,
        ),
        None => between(source, start, end),
    }
}

/// The last line of `node`. A preprocessor line's node ends after its
/// newline, at the start of the next line.
fn last_line(node: Node) -> u32 {
    let end = node.end_position();
    let row = if end.column == 0 && end.row > node.start_position().row {
        end.row
    } else {
        end.row + 1
    };
    u32::try_from(row).unwrap_or(u32::MAX)
}

/// A C function's parameter count, from the function declarator nearest its
/// name. `(void)` takes none; `()` declares no parameters before C23 and so
/// accepts any call, and has no count. `...` takes any number more.
pub(crate) fn arity(function: Node, source: &[u8]) -> Option<Arity> {
    let (_, declarator) = declared(function.child_by_field_name("declarator")?)?;
    let list = declarator?.child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    let parameters: Vec<Node> = list
        .named_children(&mut cursor)
        .filter(|parameter| !parameter.kind().contains("comment"))
        .collect();
    let mut arity = Arity {
        min: 0,
        max: Some(0),
        receiver: false,
    };
    if let [only] = parameters.as_slice()
        && only.child_by_field_name("declarator").is_none()
        && only
            .child_by_field_name("type")
            .is_some_and(|kind| text(kind, source) == "void")
    {
        return Some(arity);
    }
    if parameters.is_empty() {
        return None;
    }
    for parameter in parameters {
        match parameter.kind() {
            "parameter_declaration" => {
                arity.min += 1;
                arity.max = arity.max.map(|max| max + 1);
            }
            "variadic_parameter" => arity.max = None,
            // A K&R identifier list or anything else: the count would be a
            // guess.
            _ => return None,
        }
    }
    Some(arity)
}
