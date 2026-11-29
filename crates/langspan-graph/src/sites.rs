//! Where a name is written as code in one file, to the byte, for a typed
//! rename (roadmap B20, issue #36).
//!
//! A site is an identifier node whose text is the name: a definition's own
//! name or a reference, of the kinds `extract` counts as references. Text
//! in a comment or a string is never a site. Like every answer of this
//! crate, it is a name match: nothing resolves scopes.

use crate::{Language, MAX_SOURCE_BYTES, is_reference, line, text};

/// Sites returned for one file at most; past it the answer is partial.
pub const MAX_SITES: usize = 20_000;

/// One identifier written as the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub bytes: std::ops::Range<usize>,
    /// One-based.
    pub line: u32,
    /// Written after `.` or `->`, as a member of something else.
    pub member: bool,
    pub role: Role,
}

/// What the identifier is doing where it is written, read from its
/// parents in the syntax tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A function's own name; its parameter list.
    Definition(Option<List>),
    /// The function part of a call; its argument list.
    Call(Option<List>),
    /// Named by an import or re-export.
    Import,
    /// Any other use: a value, a type, a field.
    Value,
}

/// A parenthesised list a new last item can be added to. A list that
/// cannot take one, because it ends in a spread, a keyword, a default, a
/// variadic or C's `void`, or is not in parentheses, is `None` in `Role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List {
    /// The byte the new item goes at: after the last item, or after `(`.
    pub at: usize,
    /// An item comes before `at`, so the new one needs `, ` first.
    pub after_item: bool,
}

/// Kinds a list's last item may have that a new item cannot follow.
const LAST_ONLY: [&str; 6] = [
    "keyword_argument",
    "default_parameter",
    "typed_default_parameter",
    "optional_parameter",
    "keyword_separator",
    "positional_separator",
];

/// Kinds of a parenthesised list of parameters or arguments.
const LISTS: [&str; 5] = [
    "arguments",
    "argument_list",
    "parameters",
    "parameter_list",
    "formal_parameters",
];

fn role(node: tree_sitter::Node, source: &[u8]) -> Role {
    let mut ancestor = node.parent();
    while let Some(up) = ancestor {
        if matches!(
            up.kind(),
            "use_declaration"
                | "import_statement"
                | "import_from_statement"
                | "import_declaration"
                | "import_specifier"
                | "export_specifier"
                | "using_directive"
        ) {
            return Role::Import;
        }
        ancestor = up.parent();
    }
    let is = |parent: tree_sitter::Node, field: &str, child: tree_sitter::Node| {
        parent.child_by_field_name(field) == Some(child)
    };
    let mut current = node;
    // A path or member chain, `a::b::name` or `a.name`, is the callee
    // when its last segment is the name: three steps up at most.
    for _ in 0..4 {
        let Some(parent) = current.parent() else {
            break;
        };
        if let Some(params) = parent.child_by_field_name("parameters")
            && (is(parent, "name", current) || is(parent, "declarator", current))
        {
            return Role::Definition(list(params, source));
        }
        if let Some(args) = parent.child_by_field_name("arguments")
            && (is(parent, "function", current) || is(parent, "name", current))
        {
            return Role::Call(list(args, source));
        }
        let last = ["name", "field", "attribute", "property", "function"]
            .iter()
            .any(|field| is(parent, field, current));
        if !last {
            break;
        }
        current = parent;
    }
    Role::Value
}

fn list(node: tree_sitter::Node, source: &[u8]) -> Option<List> {
    let whole = text(node, source);
    if !LISTS.contains(&node.kind()) || !whole.starts_with('(') || !whole.ends_with(')') {
        return None;
    }
    let mut cursor = node.walk();
    let last = node
        .named_children(&mut cursor)
        .filter(|item| !item.kind().contains("comment"))
        .last();
    let Some(last) = last else {
        return Some(List {
            at: node.start_byte() + 1,
            after_item: false,
        });
    };
    let item = text(last, source);
    // C#'s `name: value`.
    let named = last.kind() == "argument" && last.child_by_field_name("name").is_some();
    let ends = LAST_ONLY.contains(&last.kind())
        || named
        || item.starts_with('*')
        || item.contains("...")
        || item.starts_with("params ")
        || item == "void";
    (!ends).then_some(List {
        at: last.end_byte(),
        after_item: true,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NameSites {
    /// In order of position.
    pub sites: Vec<Site>,
    /// The parser reported a syntax error, or `MAX_SITES` was reached: a
    /// site may be missing or misplaced.
    pub partial: bool,
}

/// Every site of `name` in `source`. `None` when nothing can be said: the
/// input is over `MAX_SOURCE_BYTES` or the parser cannot be prepared.
pub fn name_sites(language: Language, source: &[u8], name: &str) -> Option<NameSites> {
    if source.len() > MAX_SOURCE_BYTES || name.is_empty() {
        return None;
    }
    let tree = crate::calls::parse(language, source).ok()?;
    let mut found = NameSites {
        partial: tree.root_node().has_error(),
        ..NameSites::default()
    };
    // An explicit stack: nesting depth is attacker-controlled.
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        if node.child_count() == 0
            && is_reference(language, node.kind())
            && text(node, source) == name
        {
            if found.sites.len() == MAX_SITES {
                found.partial = true;
                break;
            }
            let before = source.get(..node.start_byte()).unwrap_or_default();
            let before = before.trim_ascii_end();
            found.sites.push(Site {
                bytes: node.byte_range(),
                line: line(node),
                member: before.ends_with(b".") || before.ends_with(b"->"),
                role: role(node, source),
            });
        }
        let mut cursor = node.walk();
        let children: Vec<_> = node.children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(language: Language, source: &str, name: &str) -> Vec<(u32, bool)> {
        name_sites(language, source.as_bytes(), name)
            .unwrap()
            .sites
            .iter()
            .map(|site| (site.line, site.member))
            .collect()
    }

    #[test]
    fn a_definition_and_its_calls_are_sites_and_a_comment_or_string_is_not() {
        let source = "// upload here\npub fn upload() {}\nfn main() {\n    upload();\n    let s = \"upload\";\n    net::upload();\n    x.upload();\n}\n";
        assert_eq!(
            lines(Language::Rust, source, "upload"),
            [(2, false), (4, false), (6, false), (7, true)]
        );
        let found = name_sites(Language::Rust, source.as_bytes(), "upload").unwrap();
        assert!(!found.partial);
        for site in &found.sites {
            assert_eq!(&source[site.bytes.clone()], "upload");
        }
    }

    #[test]
    fn a_longer_name_and_each_language_s_member_access_are_told_apart() {
        assert_eq!(
            lines(
                Language::Python,
                "def upload():\n    pass\n# upload\nupload_all()\nself.upload()\n",
                "upload"
            ),
            [(1, false), (5, true)]
        );
        assert_eq!(
            lines(
                Language::C,
                "void upload(void);\nvoid f(struct s *p) { p->upload(); upload(); }\n",
                "upload"
            ),
            [(1, false), (2, true), (2, false)]
        );
    }

    /// Each site's role, with a list's insertion point shown as the text
    /// from the name to it: `Some("(a")` means after `a`, `Some("(")` an
    /// empty list.
    fn roles(language: Language, source: &str) -> Vec<(u32, &'static str, Option<String>)> {
        let found = name_sites(language, source.as_bytes(), "upload").unwrap();
        assert!(!found.partial, "{source}");
        found
            .sites
            .iter()
            .map(|site| {
                let (role, list) = match site.role {
                    Role::Definition(list) => ("definition", list),
                    Role::Call(list) => ("call", list),
                    Role::Import => ("import", None),
                    Role::Value => ("value", None),
                };
                let shown = list.map(|list| {
                    let shown = source[site.bytes.end..list.at].trim_start();
                    assert_eq!(list.after_item, shown != "(");
                    shown.to_owned()
                });
                (site.line, role, shown)
            })
            .collect()
    }

    #[test]
    fn a_site_s_role_and_where_a_new_last_item_of_its_list_goes() {
        let rust = "use net::upload;\nfn upload(a: u8, // last\n) {}\nfn f() {\n    upload();\n    net::upload(1, 2);\n    x.upload(g(3));\n    let h = upload;\n}\n";
        assert_eq!(
            roles(Language::Rust, rust),
            [
                (1, "import", None),
                (2, "definition", Some("(a: u8".into())),
                (5, "call", Some("(".into())),
                (6, "call", Some("(1, 2".into())),
                (7, "call", Some("(g(3)".into())),
                (8, "value", None),
            ]
        );
        let python = "from net import upload\ndef upload(a, *rest): pass\nupload(1, key=2)\nupload(*xs)\nself.upload(1)\n";
        assert_eq!(
            roles(Language::Python, python),
            [
                (1, "import", None),
                (2, "definition", None),
                (3, "call", None),
                (4, "call", None),
                (5, "call", Some("(1".into())),
            ]
        );
        let typescript = "import { upload } from './net';\nexport function upload(a: string, b?: number) {}\nupload('x');\nupload(...xs);\n";
        assert_eq!(
            roles(Language::TypeScript, typescript),
            [
                (1, "import", None),
                (2, "definition", None),
                (3, "call", Some("('x'".into())),
                (4, "call", None),
            ]
        );
        let go =
            "package net\nfunc upload(a int, b ...int) {}\nfunc f() { upload(1); upload(xs...) }\n";
        assert_eq!(
            roles(Language::Go, go),
            [
                (2, "definition", None),
                (3, "call", Some("(1".into())),
                (3, "call", None),
            ]
        );
        let c = "void upload(void);\nint upload2(int a);\nvoid upload(int a) { upload(a); }\n";
        assert_eq!(
            roles(Language::C, c),
            [
                (1, "definition", None),
                (3, "definition", Some("(int a".into())),
                (3, "call", Some("(a".into())),
            ]
        );
        let java = "class N { void upload(int a) { this.upload(a); } }\n";
        assert_eq!(
            roles(Language::Java, java),
            [
                (1, "definition", Some("(int a".into())),
                (1, "call", Some("(a".into())),
            ]
        );
        let csharp = "class N { void upload(int a) { upload(a); upload(b: 1); } }\n";
        assert_eq!(
            roles(Language::CSharp, csharp),
            [
                (1, "definition", Some("(int a".into())),
                (1, "call", Some("(a".into())),
                (1, "call", None),
            ]
        );
    }

    #[test]
    fn a_syntax_error_makes_the_answer_partial_and_too_large_a_file_has_none() {
        assert!(
            name_sites(Language::Rust, b"fn upload( {", "upload")
                .unwrap()
                .partial
        );
        let large = vec![b' '; MAX_SOURCE_BYTES + 1];
        assert_eq!(name_sites(Language::Rust, &large, "upload"), None);
    }
}
