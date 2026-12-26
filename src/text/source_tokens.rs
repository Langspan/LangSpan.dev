//! What a token is depends on the file's language (`language`). A word is
//! a run of word bytes (ASCII letters and digits, `_`, any byte of a
//! non-ASCII character); any other byte that is not ASCII whitespace is a
//! token of its own.
//!
//! - Rust, TypeScript and JavaScript: words and other bytes, and each
//!   string or character literal is one token, whitespace and all (#158).
//!   Comments are words and other bytes. A comma just before a closing
//!   `)`, `]` or `}` is not a token, as formatters add and remove such
//!   trailing commas when they wrap a list; a Rust one-element tuple's
//!   comma, `(u32,)`, is.
//! - Prose (Markdown): words and other bytes, every comma kept.
//! - Python: words, other bytes and string literals, as in Rust, and each
//!   line that starts a logical line (outside brackets and strings) begins
//!   with its indentation as a token (#158). A call re-wrapped inside its
//!   parentheses is a reformat; a re-indented block is not.
//! - Other indentation-sensitive files (YAML, Makefiles and the others in
//!   `language`): words and other bytes, and every line that has a token
//!   begins with its indentation as one.
//! - Any other file: every byte that is not ASCII whitespace, so the text
//!   is compared with all whitespace removed.
//!
//! An indentation token is the line's leading spaces, tabs and form feeds,
//! empty for none, so two lines joined into one also differ. Trailing
//! whitespace and blank lines never count.

/// How a file's text is split into tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    /// Rust.
    Rust,
    /// TypeScript and JavaScript.
    Script,
    /// Markdown.
    Prose,
    /// Python: indentation of a logical line's first line is a token.
    Python,
    /// Another indentation-sensitive format: every line's indentation is a
    /// token.
    Indented,
    /// Anything else: compared with all whitespace removed.
    Other,
}

/// The language of a workspace path, by its file name or extension.
pub(crate) fn language(path: &str) -> Language {
    let name = path.rsplit('/').next().unwrap_or(path);
    if matches!(name, "Makefile" | "makefile" | "GNUmakefile") {
        return Language::Indented;
    }
    let extension = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension.to_ascii_lowercase(),
        _ => return Language::Other,
    };
    match extension.as_str() {
        "rs" => Language::Rust,
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Language::Script,
        "md" | "markdown" | "mdx" => Language::Prose,
        "py" | "pyi" | "pyw" => Language::Python,
        "yaml" | "yml" | "mk" | "mak" | "haml" | "pug" | "jade" | "slim" | "sass" | "styl"
        | "coffee" | "nim" | "nims" | "nimble" | "fs" | "fsi" | "fsx" => Language::Indented,
        _ => Language::Other,
    }
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// Where a quoted literal opened at `at` ends: after its closing quote, or
/// unterminated at the end of the line (`multiline` false) or the text. A
/// backslash escapes the byte after it, a line break included.
fn quoted_end(text: &[u8], at: usize, multiline: bool) -> usize {
    let quote = text[at];
    let mut i = at + 1;
    while i < text.len() {
        match text[i] {
            b'\\' => i += 2,
            b'\n' if !multiline => return i,
            byte if byte == quote => return i + 1,
            _ => i += 1,
        }
    }
    text.len()
}

/// Where a Python string opened at `at` ends; a triple quote closes only at
/// the same triple quote, and may span lines.
fn python_string_end(text: &[u8], at: usize) -> usize {
    let triple = [text[at]; 3];
    if !text[at..].starts_with(&triple) {
        return quoted_end(text, at, false);
    }
    let mut i = at + 3;
    while i < text.len() {
        if text[i] == b'\\' {
            i += 2;
        } else if text[i..].starts_with(&triple) {
            return i + 3;
        } else {
            i += 1;
        }
    }
    text.len()
}

/// Where a JavaScript template literal opened at `at` ends, `${...}`
/// substitutions (and the literals inside them) included. Iterative, so
/// nesting is bounded by the text, not the stack.
fn template_end(text: &[u8], at: usize) -> usize {
    enum TemplateFrame {
        Literal,
        Expr { open_braces: usize },
    }
    let mut stack = vec![TemplateFrame::Literal];
    let mut i = at + 1;
    while i < text.len() {
        let Some(frame) = stack.last_mut() else {
            return i;
        };
        match (frame, text[i]) {
            (TemplateFrame::Literal, b'\\') => i += 2,
            (TemplateFrame::Literal, b'`') => {
                stack.pop();
                i += 1;
            }
            (TemplateFrame::Literal, b'$') if text.get(i + 1) == Some(&b'{') => {
                stack.push(TemplateFrame::Expr { open_braces: 1 });
                i += 2;
            }
            (TemplateFrame::Expr { open_braces }, b'{') => {
                *open_braces += 1;
                i += 1;
            }
            (TemplateFrame::Expr { open_braces }, b'}') => {
                *open_braces -= 1;
                if *open_braces == 0 {
                    stack.pop();
                }
                i += 1;
            }
            (TemplateFrame::Expr { .. }, b'`') => {
                stack.push(TemplateFrame::Literal);
                i += 1;
            }
            (TemplateFrame::Expr { .. }, b'\'' | b'"') => i = quoted_end(text, i, false),
            _ => i += 1,
        }
    }
    i.min(text.len())
}

/// A Rust literal starting at `at`, which is not inside a word: a string,
/// byte or C string, raw or not, or a character or byte literal. `None`
/// for anything else, a lifetime's `'` included.
fn rust_literal_end(text: &[u8], at: usize) -> Option<usize> {
    let mut i = at + usize::from(matches!(text[at], b'b' | b'c'));
    if text.get(i) == Some(&b'r') {
        let hashes = text[i + 1..].iter().take_while(|b| **b == b'#').count();
        i += 1 + hashes;
        if text.get(i) != Some(&b'"') {
            return None;
        }
        let end = text[i + 1..]
            .windows(hashes + 1)
            .position(|w| {
                w.split_first()
                    .is_some_and(|(q, rest)| *q == b'"' && rest.iter().all(|b| *b == b'#'))
            })
            .map_or(text.len(), |found| i + 1 + found + hashes + 1);
        return Some(end);
    }
    match text.get(i) {
        Some(b'"') => Some(quoted_end(text, i, true)),
        Some(b'\'') if i == at || text[at] == b'b' => {
            let rest = &text[i + 1..];
            let length = if rest.first() == Some(&b'\\') {
                rest.iter()
                    .take(12)
                    .skip(2)
                    .position(|byte| *byte == b'\'')?
                    + 2
            } else {
                let character = std::str::from_utf8(&rest[..rest.len().min(4)])
                    .or_else(|error| std::str::from_utf8(&rest[..error.valid_up_to()]))
                    .ok()?
                    .chars()
                    .next()?;
                if matches!(character, '\'' | '\n') {
                    return None;
                }
                character.len_utf8()
            };
            (rest.get(length) == Some(&b'\'')).then_some(i + 2 + length)
        }
        _ => None,
    }
}

/// Where a literal starting at `at` (outside any comment) ends, by the
/// language's rules; `None` when none starts there.
fn literal_end(text: &[u8], at: usize, language: Language) -> Option<usize> {
    match (language, text[at]) {
        (Language::Rust, b'"' | b'\'' | b'b' | b'c' | b'r') => rust_literal_end(text, at),
        (Language::Script, b'\'' | b'"') => Some(quoted_end(text, at, false)),
        (Language::Script, b'`') => Some(template_end(text, at)),
        (Language::Python, b'\'' | b'"') => Some(python_string_end(text, at)),
        _ => None,
    }
}

/// A comment the lexer is inside.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Comment {
    None,
    /// To the end of the line.
    Line,
    /// A block comment, nested this deep (Rust nests them).
    Block(usize),
}

/// Each line of `text` (as `split_inclusive` on `\n` gives them) as its
/// tokens, in order, before any trailing comma is dropped. A literal that
/// spans lines gives each line the part of it on that line, its line break
/// included.
fn lex(text: &[u8], language: Language) -> Vec<Vec<&[u8]>> {
    let count = text.split_inclusive(|byte| *byte == b'\n').count();
    let mut lines: Vec<Vec<&[u8]>> = vec![Vec::new(); count];
    let mut line = 0;
    let mut push = |line: &mut usize, start: usize, end: usize| {
        if start == end {
            lines[*line].push(&text[start..end]);
            return;
        }
        for part in text[start..end].split_inclusive(|byte| *byte == b'\n') {
            lines[*line].push(part);
            if part.ends_with(b"\n") {
                *line += 1;
            }
        }
    };
    let indented = matches!(language, Language::Python | Language::Indented);
    let block_comments = matches!(language, Language::Rust | Language::Script);
    let mut comment = Comment::None;
    let mut brackets = 0usize;
    let mut at = 0;
    while at < text.len() {
        let line_start = at == 0 || text[at - 1] == b'\n';
        if line_start && indented && brackets == 0 {
            let end = at
                + text[at..]
                    .iter()
                    .take_while(|byte| matches!(**byte, b' ' | b'\t' | b'\x0c'))
                    .count();
            if text
                .get(end)
                .is_some_and(|byte| !byte.is_ascii_whitespace())
            {
                push(&mut line, at, end);
            }
        }
        let byte = text[at];
        if byte == b'\n' {
            line += 1;
            if comment == Comment::Line {
                comment = Comment::None;
            }
            at += 1;
            continue;
        }
        if byte.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let pair = &text[at..text.len().min(at + 2)];
        match comment {
            Comment::None => {
                if let Some(end) = literal_end(text, at, language) {
                    push(&mut line, at, end);
                    at = end;
                    continue;
                }
                if (block_comments && pair == b"//")
                    || (language == Language::Python && byte == b'#')
                {
                    comment = Comment::Line;
                } else if block_comments && pair == b"/*" {
                    comment = Comment::Block(1);
                    push(&mut line, at, at + 2);
                    at += 2;
                    continue;
                } else if language == Language::Python {
                    match byte {
                        b'(' | b'[' | b'{' => brackets += 1,
                        b')' | b']' | b'}' => brackets = brackets.saturating_sub(1),
                        _ => {}
                    }
                }
            }
            Comment::Block(depth)
                if pair == b"*/" || (language == Language::Rust && pair == b"/*") =>
            {
                comment = match (pair, depth) {
                    (b"*/", 1) => Comment::None,
                    (b"*/", _) => Comment::Block(depth - 1),
                    _ => Comment::Block(depth + 1),
                };
                push(&mut line, at, at + 2);
                at += 2;
                continue;
            }
            _ => {}
        }
        let start = at;
        if word(byte) && language != Language::Other {
            while at < text.len() && word(text[at]) {
                at += 1;
            }
        } else {
            at += 1;
        }
        push(&mut line, start, at);
    }
    lines
}

/// Rust keywords after which `(` starts a tuple or a parenthesized
/// expression or pattern, not an argument or parameter list.
const TUPLE_AFTER: &[&[u8]] = &[
    b"break", b"if", b"in", b"let", b"match", b"mut", b"ref", b"return", b"while", b"yield",
];

/// Whether the Rust `(` at `at` in `flat` opens a tuple rather than the
/// arguments of a call, the parameters of a function or a macro's input:
/// it is not just after a name (other than a keyword in `TUPLE_AFTER` or a
/// lifetime), a generic list's `>`, a closing bracket, `!` or `?`.
fn opens_tuple(flat: &[&[u8]], at: usize) -> bool {
    let Some(&before) = at.checked_sub(1).and_then(|i| flat.get(i)) else {
        return true;
    };
    let earlier = at.checked_sub(2).and_then(|i| flat.get(i)).copied();
    if before.first().copied().is_some_and(word) {
        return TUPLE_AFTER.contains(&before) || earlier == Some(b"'");
    }
    match before {
        b">" => matches!(earlier, Some(b"-" | b"=")),
        b")" | b"]" | b"!" | b"?" => false,
        _ => true,
    }
}

/// Each line of a version as its tokens, with a Rust, TypeScript or
/// JavaScript file's trailing commas dropped: a comma whose next token, on
/// its line or a later one, is a closing bracket. A Rust one-element
/// tuple's comma, `(u32,)`, is kept: it is the only comma in a tuple's
/// parentheses, and without it the type or value is not a tuple.
pub(crate) fn version_tokens(text: &[u8], language: Language) -> Vec<Vec<&[u8]>> {
    let mut lines = lex(text, language);
    if !matches!(language, Language::Rust | Language::Script) {
        return lines;
    }
    let flat: Vec<&[u8]> = lines.concat();
    let mut dropped = vec![false; flat.len()];
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (at, &token) in flat.iter().enumerate() {
        match token {
            b"(" | b"[" | b"{" => open.push((at, 0)),
            b"," => {
                if let Some((_, commas)) = open.last_mut() {
                    *commas += 1;
                }
            }
            b")" | b"]" | b"}" => {
                let group = open.pop();
                if at > 0 && flat[at - 1] == b"," {
                    let tuple = language == Language::Rust
                        && token == b")"
                        && group.is_some_and(|(start, commas)| {
                            commas == 1 && flat[start] == b"(" && opens_tuple(&flat, start)
                        });
                    dropped[at - 1] = !tuple;
                }
            }
            _ => {}
        }
    }
    let mut at = 0;
    for line in &mut lines {
        line.retain(|_| {
            let keep = !dropped[at];
            at += 1;
            keep
        });
    }
    lines
}

/// `text`'s tokens, in order, as this module compares them: what a
/// formatter may change (spacing, line breaks, a trailing comma) left out,
/// and string literals kept whole, whitespace and all.
pub(crate) fn tokens(text: &[u8], language: Language) -> Vec<&[u8]> {
    version_tokens(text, language).concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokens of a one-line text.
    fn tokens(line: &[u8], language: Language) -> Vec<&[u8]> {
        lex(line, language).concat()
    }

    /// Whether `before` and `after` have the same tokens, in order.
    fn same(before: &str, after: &str, language: Language) -> bool {
        version_tokens(before.as_bytes(), language).concat()
            == version_tokens(after.as_bytes(), language).concat()
    }

    #[test]
    fn tokens_ignore_whitespace_but_not_where_words_meet() {
        let code = Language::Rust;
        assert_eq!(
            tokens(b"fn a(x,y) {}\n", code),
            tokens(b"  fn a( x, y ) { }", code)
        );
        assert_ne!(tokens(b"let x", code), tokens(b"letx", code));
        assert_ne!(tokens(b"a(x,y)", code), tokens(b"a(x,z)", code));
        assert_eq!(tokens(b"\t\n", code), Vec::<&[u8]>::new());
        assert_eq!(tokens("é1 x".as_bytes(), code), vec!["é1".as_bytes(), b"x"]);
        let other = Language::Other;
        assert_eq!(tokens(b"let x", other), tokens(b"letx", other));
        assert_ne!(tokens(b"key: 1", other), tokens(b"key: 2", other));
    }

    /// A Rust one-element tuple's comma is not a trailing comma: `(u32,)`
    /// is a tuple and `(u32)` is not (review comment 4704372475). A single
    /// wrapped argument or parameter, `f(\n    x,\n)`, still is.
    #[test]
    fn a_rust_one_element_tuples_comma_is_a_token() {
        let rust = Language::Rust;
        for (tuple, scalar) in [
            ("pub fn f(x: (u32,))", "pub fn f(x: (u32))"),
            ("fn f() -> (u32,)", "fn f() -> (u32)"),
            ("let (a,) = (b,);", "let (a) = (b);"),
            ("return (x,)", "return (x)"),
            ("match x { _ => (y,) }", "match x { _ => (y) }"),
            ("fn f<'a>(x: &'a (u32,))", "fn f<'a>(x: &'a (u32))"),
            ("type T = ((u32,),);", "type T = ((u32),);"),
            ("type T = ((u32,),);", "type T = ((u32,));"),
        ] {
            assert!(!same(tuple, scalar, rust), "{tuple} and {scalar}");
        }
        for (wrapped, joined) in [
            ("f(\n    x,\n)\n", "f(x)\n"),
            (
                "pub fn f(\n    x: (u32,),\n) -> u32",
                "pub fn f(x: (u32,)) -> u32",
            ),
            ("f::<T>(\n    x,\n)", "f::<T>(x)"),
            ("g()(\n    x,\n)", "g()(x)"),
            ("m!(\n    x,\n)", "m!(x)"),
            ("(a, b,)", "(a, b)"),
            ("[x,]", "[x]"),
            ("S { x, }", "S { x }"),
        ] {
            assert!(same(wrapped, joined, rust), "{wrapped} and {joined}");
        }
        assert!(same("let a = (x,)", "let a = (x)", Language::Script));
    }

    fn check_same(lang: Language, cases: &[(&str, &str, bool)]) {
        for &(before, after, expected) in cases {
            assert_eq!(
                same(before, after, lang),
                expected,
                "{lang:?}: {before:?} vs {after:?}"
            );
        }
    }

    #[test]
    fn a_files_language_is_its_name_or_extension() {
        let check = |expected, paths: &[&str]| {
            for &path in paths {
                assert_eq!(language(path), expected, "{path}");
            }
        };
        check(Language::Rust, &["src/a.rs", "lib/b.RS"]);
        check(
            Language::Script,
            &["web/App.TSX", "x/y.mjs", "lib.cts", "a.js", "a.ts"],
        );
        check(
            Language::Prose,
            &["README.md", "docs/a.markdown", "page.mdx"],
        );
        check(Language::Python, &["a.py", "pkg/types.pyi", "tool.PY"]);
        check(
            Language::Indented,
            &[
                "config.yaml",
                ".github/workflows/check.yml",
                "Makefile",
                "sub/makefile",
                "GNUmakefile",
                "rules.mk",
                "view.haml",
                "page.pug",
                "style.sass",
                "style.styl",
                "app.nim",
                "Program.fs",
            ],
        );
        check(
            Language::Other,
            &[
                "Cargo.toml",
                ".rs",
                "dir.rs/notes",
                "a.txt",
                ".yml",
                "Dockerfile",
            ],
        );
    }

    #[test]
    fn a_rust_or_script_string_is_one_token_whitespace_and_all() {
        for lang in [Language::Rust, Language::Script] {
            check_same(
                lang,
                &[
                    ("let s = \"a b\";\n", "let s = \"a  b\";\n", false),
                    ("f(\"x\")\n", "f(\" x\")\n", false),
                    ("let s=\"a b\";\n", "let s = \"a b\" ;\n", true),
                    ("\"a\\\" b\"\n", "\"a\\\"  b\"\n", false),
                ],
            );
        }
        check_same(
            Language::Rust,
            &[
                ("r#\"a \"b\"#\n", "r#\"a  \"b\"#\n", false),
                ("b\"a b\"\n", "b\"a  b\"\n", false),
                ("x(' ')\n", "x('  ')\n", false),
                ("x(b' ')\n", "x(b'\\t')\n", false),
                (
                    "fn f<'a>(x: &'a str) -> &'a str {x}\n",
                    "fn f<'a>(x: &'a str) -> &'a str {\n    x\n}\n",
                    true,
                ),
                (
                    "let s = \"one\n  two\";\n",
                    "let s = \"one\n    two\";\n",
                    false,
                ),
                (
                    "let s = \"one\n  two\";\n",
                    "let s =\n    \"one\n  two\";\n",
                    true,
                ),
                ("// say \"hi\na(x,y);\n", "// say \"hi\na(x, y);\n", true),
                (
                    "/* it's /* nested */ \" */ a(x,y);\n",
                    "/* it's /* nested */ \" */\na(x, y);\n",
                    true,
                ),
            ],
        );
        check_same(
            Language::Script,
            &[
                ("`a ${f(`b c`)} d`\n", "`a ${f(`b  c`)} d`\n", false),
                ("`one\n  two`\n", "`one\n    two`\n", false),
                ("x = 'a\ny(a,b)\n", "x = 'a\ny(a, b)\n", true),
            ],
        );
    }

    #[test]
    fn python_indentation_is_content_but_not_inside_brackets() {
        check_same(
            Language::Python,
            &[
                ("if x:\n    a()\nb()\n", "if x:\n    a()\n    b()\n", false),
                ("a()\nb()\n", "a() b()\n", false),
                ("if x:\n  a()\n", "if x:\n    a()\n", false),
                (
                    "if x :\n    a( 1,2 )  \n\n\nb()\n",
                    "if x:\n    a(1, 2)\nb()\n",
                    true,
                ),
                (
                    "def run():\n    result = compute(first, second)\n    return result\n",
                    "def run():\n    result = compute(\n        first, second\n    )\n    return result\n",
                    true,
                ),
                ("x = [1,\n       2]\n", "x = [\n    1,\n    2]\n", true),
                (
                    "s = '('\nif x:\n    a()\n",
                    "s = '('\nif x:\n        a()\n",
                    false,
                ),
                (
                    "a()  # (\nif x:\n    b()\n",
                    "a()  # (\nif x:\nb()\n",
                    false,
                ),
                ("s = 'a b'\n", "s = 'a  b'\n", false),
                (
                    "s = \"\"\"one\n  two\"\"\"\n",
                    "s = \"\"\"one\n    two\"\"\"\n",
                    false,
                ),
            ],
        );
    }

    #[test]
    fn yaml_and_makefile_indentation_is_content() {
        check_same(
            Language::Indented,
            &[
                (
                    "defaults:\n  retries: 3\nports:\n  - 80\n",
                    "defaults:\n  retries: 3\n  ports:\n    - 80\n",
                    false,
                ),
                ("all:\n\tcc a.c\n", "all:\ncc a.c\n", false),
                ("a: 1\nb: 2\n", "a: 1 b: 2\n", false),
                ("key:   value  \n\n- a\n", "key: value\n- a\n", true),
                ("key: a b\n", "key: ab\n", false),
            ],
        );
    }

    #[test]
    fn rust_char_literal_and_raw_string_edges_do_not_panic() {
        for text in [
            "'",
            "'\\",
            "'\\u{",
            "b'",
            "r#",
            "r#\"",
            "br##\"x\"#",
            "c\"",
            "'é",
            "'\u{1F600}'",
            "\"\\",
            "`${",
            "`${'",
            "`${`",
            "/*",
            "/* /*",
            "\"\"\"",
            "'''a",
        ] {
            for language in [
                Language::Rust,
                Language::Script,
                Language::Python,
                Language::Indented,
                Language::Prose,
                Language::Other,
            ] {
                let lines = lex(text.as_bytes(), language);
                assert_eq!(lines.len(), 1, "{text:?} {language:?}");
            }
        }
    }

    #[test]
    fn deep_substitutions_end_at_the_outer_backtick() {
        let text = format!("{}x{} + y", "`${".repeat(20_000), "}`".repeat(20_000));
        assert_eq!(template_end(text.as_bytes(), 0), text.len() - 4);
    }

    #[test]
    fn template_end_tracks_nested_expressions_and_literals() {
        let text = br#"`outer ${ { a: `inner ${1}` } } tail` + 1"#;
        let end = template_end(text, 0);
        assert_eq!(&text[..end], br#"`outer ${ { a: `inner ${1}` } } tail`"#);
    }
}
