//! C (`.c` and `.h`) and C++ (`.cpp`, `.hpp` and the rest; roadmap D6):
//! definitions, the export rule, signatures and parameter counts. C++ is C's
//! grammar grown, so one walk serves both. `#include` targets are imports
//! (`import_target`), and call sites need no rule of their own.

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
///
/// C++ adds methods (a function declared in a class body, or defined
/// outside it under a qualified name such as `Orders::place`), `class`,
/// `using` aliases, and named namespaces as modules. A template's
/// definition starts at its `template <...>`, which its signature keeps.
/// The export rule is C's, but for three things. A class member in a header
/// is exported only when it is `public`: a `class` starts private, a
/// `struct` or `union` public. In a source file, a member is not exported,
/// nor is anything in an anonymous namespace, nor a constant that is not
/// `extern`, since C++ gives a `const` object internal linkage.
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
        "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" => {
            node.child_by_field_name("body")?;
            let name = node.child_by_field_name("name")?;
            (name, Type, node, signature(node, source), None)
        }
        "enumerator" => {
            let name = node.child_by_field_name("name")?;
            (name, Constant, node, text(name, source).to_owned(), None)
        }
        // An anonymous namespace names nothing.
        "namespace_definition" => {
            let name = node.child_by_field_name("name")?;
            (name, Module, node, signature(node, source), None)
        }
        "alias_declaration" => {
            let name = node.child_by_field_name("name")?;
            (name, Type, node, signature(node, source), None)
        }
        _ => declarator(cpp, node, source)?,
    };
    let name_text = text(name, source);
    if name_text.is_empty() || name_text.len() > NAME_BYTES {
        return Some(Some(name.id()));
    }
    let class = member_of(whole).filter(|_| cpp);
    let qualified = name
        .parent()
        .is_some_and(|parent| parent.kind() == "qualified_identifier");
    let kind = match kind {
        Function if class.is_some() || qualified => Method,
        kind => kind,
    };
    // `template <typename T>` leads what it declares.
    let template = whole
        .parent()
        .filter(|parent| parent.kind() == "template_declaration");
    let (outer, signature) = match template {
        Some(template) => {
            let end = template
                .child_by_field_name("parameters")
                .map_or(template.start_byte(), |parameters| parameters.end_byte());
            let head = between(source, template.start_byte(), end);
            (
                template,
                one_line(&format!("{head} {signature}"), SIGNATURE_BYTES),
            )
        }
        None => (whole, signature),
    };
    let header = matches!(language, Language::CHeader | Language::CppHeader);
    let linked = matches!(whole.kind(), "function_definition" | "declaration");
    let exported = match class {
        Some(class) => header && public(class, outer, source),
        None if header => true,
        None => {
            linked
                && !is_static(whole, source)
                && !(cpp && (anonymous(whole) || (kind == Constant && !is_extern(whole, source))))
        }
    };
    graph.symbols.push(Symbol {
        name: name_text.to_owned(),
        kind,
        line: line(outer),
        end_line: last_line(outer),
        signature,
        exported,
        bytes: outer.byte_range(),
        block: block.map(|block| block.byte_range()),
        block_digest: None,
    });
    Some(Some(name.id()))
}

/// The C++ class body `declaration` is a member of, past a `template`.
fn member_of(declaration: Node) -> Option<Node> {
    let mut parent = declaration.parent()?;
    if parent.kind() == "template_declaration" {
        parent = parent.parent()?;
    }
    (parent.kind() == "field_declaration_list").then_some(parent)
}

/// Whether `member` of the class body `class` is `public`: by the nearest
/// access label before it, or else by the class's own default.
fn public(class: Node, member: Node, source: &[u8]) -> bool {
    let mut sibling = member.prev_sibling();
    while let Some(node) = sibling {
        if node.kind() == "access_specifier" {
            return text(node, source).starts_with("public");
        }
        sibling = node.prev_sibling();
    }
    class
        .parent()
        .is_none_or(|owner| owner.kind() != "class_specifier")
}

/// Whether `node` is inside an anonymous namespace, which no other file
/// reaches.
fn anonymous(node: Node) -> bool {
    let mut parent = node.parent();
    while let Some(scope) = parent {
        if scope.kind() == "namespace_definition" && scope.child_by_field_name("name").is_none() {
            return true;
        }
        parent = scope.parent();
    }
    false
}

/// A declarator of a file-scope declaration or of a `typedef`: a function's
/// prototype, a constant or a type's name. `None` for a variable. In C++, a
/// function declared in a class body too, but no data member.
fn declarator<'a>(cpp: bool, node: Node<'a>, source: &[u8]) -> Option<Found<'a>> {
    let parent = node.parent()?;
    let typedef = match parent.kind() {
        "type_definition" => true,
        "declaration" => false,
        "field_declaration" if cpp => false,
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
/// that returns one. In C++, the last part of a qualified name
/// (`Orders::place`), a member's, a destructor's or an operator's name, and
/// `int &f()` as `int *f()`.
pub(crate) fn declared(declarator: Node) -> Option<(Node, Option<Node>)> {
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

/// An object is a constant when it is itself `const` (or, in C++,
/// `constexpr`): `const int A`, `int const A` or `const char *const NAME`,
/// where the qualifier of the pointer nearest the name is the object's own.
/// A pointer to constant data (`const char *name`) can be pointed elsewhere,
/// so it is not one.
fn constant(declaration: Node, object: Node, source: &[u8]) -> bool {
    let mut owner = declaration;
    let mut node = Some(object);
    while let Some(pointer) = node.filter(|node| node.kind() == "pointer_declarator") {
        owner = pointer;
        node = pointer.child_by_field_name("declarator");
    }
    has_keyword(owner, "type_qualifier", "const", source)
        || has_keyword(owner, "type_qualifier", "constexpr", source)
}

fn is_static(declaration: Node, source: &[u8]) -> bool {
    has_keyword(declaration, "storage_class_specifier", "static", source)
}

fn is_extern(declaration: Node, source: &[u8]) -> bool {
    has_keyword(declaration, "storage_class_specifier", "extern", source)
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

/// A C or C++ function's parameter count, from the function declarator
/// nearest its name. `(void)` takes none; in C, `()` declares no parameters
/// before C23 and so accepts any call, and has no count, while in C++ it
/// takes none. `...` takes any number more, and so does a C++ parameter pack
/// (`Args... rest`); a C++ parameter with a default can be left out.
pub(crate) fn arity(cpp: bool, function: Node, source: &[u8]) -> Option<Arity> {
    let (_, declarator) = declared(function.child_by_field_name("declarator")?)?;
    let list = declarator?.child_by_field_name("parameters")?;
    let mut cursor = list.walk();
    // C++'s `...` is a bare token, not a node of its own as in C.
    let parameters: Vec<Node> = list
        .children(&mut cursor)
        .filter(|parameter| {
            !parameter.kind().contains("comment") && !matches!(parameter.kind(), "(" | ")" | ",")
        })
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
        return cpp.then_some(arity);
    }
    for parameter in parameters {
        match parameter.kind() {
            "parameter_declaration" => {
                arity.min += 1;
                arity.max = arity.max.map(|max| max + 1);
            }
            "optional_parameter_declaration" => arity.max = arity.max.map(|max| max + 1),
            "variadic_parameter" | "variadic_parameter_declaration" | "..." => arity.max = None,
            // A K&R identifier list or anything else: the count would be a
            // guess.
            _ => return None,
        }
    }
    Some(arity)
}
