//! Who wrote the lines a shell command's change only reformats (issues #124
//! and #141, ADR 0011).
//!
//! A formatter keeps every token of the lines it rewrites, in order, and
//! changes only whitespace and line breaks. Such a rewrite does not change
//! who wrote the code: each line it leaves keeps the author of the lines it
//! came from, whoever ran the formatter and whatever ran alongside it. Only
//! a change that alters tokens is credited as any other shell change is: to
//! the command's session, or to no session when another session's command
//! could have made it (or it rewrote another session's uncommitted lines).
//!
//! Pure: the caller passes both versions and who wrote each line before.
//!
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

use crate::journal::{Lines, MAX_KEYS, line_key};
use std::collections::{BTreeMap, BTreeSet};

/// Tokens one file's comparison may examine. Past it the change is not
/// split, and nothing in it is credited by this module: the caller's rules
/// for a change that alters tokens apply to all of it.
const MAX_WORK: usize = 4_000_000;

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

/// Who wrote one line of the file before the command, by the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Author {
    /// Every copy of the line is in `HEAD`: no session's uncommitted line.
    Committed,
    /// Every copy is uncommitted, and journaled as this one session's.
    Session(String),
    /// Not known to be one session's or committed.
    Unknown,
}

/// What of a change is credited, and to whom.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Credited {
    /// Per session, the lines credited to it, as a journal entry records a
    /// write's lines. Sessions credited with nothing are absent.
    pub sessions: BTreeMap<String, Lines>,
    /// The whole change is credited to the command's session alone.
    pub whole: bool,
}

/// What a change is compared as.
pub(crate) struct Change<'a> {
    pub before: &'a [u8],
    pub after: &'a [u8],
    pub language: Language,
    /// The session whose command made the change.
    pub command: &'a str,
    /// Another session's command could also have made it.
    pub overlapped: bool,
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
    // 0 = inside template literal; n > 0 = inside `${...}` with n open braces.
    let mut stack = vec![0usize];
    let mut i = at + 1;
    while i < text.len() {
        let Some(open) = stack.last_mut() else {
            return i;
        };
        match (*open, text[i]) {
            (0, b'\\') => i += 2,
            (0, b'`') => {
                stack.pop();
                i += 1;
            }
            (0, b'$') if text.get(i + 1) == Some(&b'{') => {
                stack.push(1);
                i += 2;
            }
            (1.., b'{') => {
                *open += 1;
                i += 1;
            }
            (1.., b'}') => {
                *open -= 1;
                if *open == 0 {
                    stack.pop();
                }
                i += 1;
            }
            (1.., b'`') => {
                stack.push(0);
                i += 1;
            }
            (1.., b'\'' | b'"') => i = quoted_end(text, i, false),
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
            // `'x'`, `'\n'`, `'\u{1F600}'`; a lone `'` is a lifetime's.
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
    // The token `text[start..end]`, split where it spans lines; an empty
    // one (no indentation) is kept.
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
    // Python's open brackets: inside them a line's indentation is layout.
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
        // `->` and `=>` end in `>` too.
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
fn version_tokens(text: &[u8], language: Language) -> Vec<Vec<&[u8]>> {
    let mut lines = lex(text, language);
    if !matches!(language, Language::Rust | Language::Script) {
        return lines;
    }
    let flat: Vec<&[u8]> = lines.concat();
    let mut dropped = vec![false; flat.len()];
    // Each open bracket's position and the commas directly inside it.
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

/// One change's lines, by index into the change's removed and added lines:
/// the groups with the same tokens, and the lines in none.
#[derive(Debug, Default)]
struct Split {
    groups: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>,
    other_removed: Vec<usize>,
    other_added: Vec<usize>,
}

/// The work bound was reached.
struct Exhausted;

/// Take `tokens` from the tokens a comparison may still examine.
fn spend(left: &mut usize, tokens: usize) -> Result<(), Exhausted> {
    *left = left.checked_sub(tokens).ok_or(Exhausted)?;
    Ok(())
}

/// From `removed[i]` and `added[j]` on, the smallest run of removed lines
/// (at least one) and added lines with the same tokens, at least one token
/// unless no line left on either side has one, followed by the lines
/// without tokens after it: the ends of both runs, or `None` when the
/// tokens part first. `left` is the tokens it may still examine.
fn group(
    removed: &[Vec<&[u8]>],
    added: &[Vec<&[u8]>],
    i: usize,
    j: usize,
    left: &mut usize,
) -> Result<Option<(usize, usize)>, Exhausted> {
    let (mut i, mut j) = (i, j);
    let mut ours: Vec<&[u8]> = Vec::new();
    let mut theirs: Vec<&[u8]> = Vec::new();
    let mut matched = 0;
    loop {
        let common = ours.len().min(theirs.len());
        spend(left, common - matched)?;
        if ours[matched..common] != theirs[matched..common] {
            return Ok(None);
        }
        matched = common;
        if ours.len() == theirs.len() && !ours.is_empty() {
            while removed.get(i).is_some_and(Vec::is_empty) {
                i += 1;
            }
            while added.get(j).is_some_and(Vec::is_empty) {
                j += 1;
            }
            return Ok(Some((i, j)));
        }
        if ours.len() <= theirs.len() {
            let Some(line) = removed.get(i) else {
                // Only lines without tokens are left on both sides.
                return Ok((theirs.is_empty() && added[j..].iter().all(Vec::is_empty))
                    .then_some((i, added.len())));
            };
            spend(left, line.len())?;
            ours.extend(line);
            i += 1;
        } else {
            let Some(line) = added.get(j) else {
                return Ok(None);
            };
            spend(left, line.len())?;
            theirs.extend(line);
            j += 1;
        }
    }
}

/// Split one change (`removed` lines became `added` lines) into groups of
/// lines with the same tokens. Where the tokens part, one removed and one
/// added line are left out and grouping goes on after them; added lines
/// left at the end are in no group, unless none of them has a token and a
/// group comes before them.
fn split(
    removed: &[Vec<&[u8]>],
    added: &[Vec<&[u8]>],
    left: &mut usize,
) -> Result<Split, Exhausted> {
    let mut out = Split::default();
    let (mut i, mut j) = (0, 0);
    while i < removed.len() {
        match group(removed, added, i, j, left)? {
            Some((end_removed, end_added)) => {
                out.groups.push((i..end_removed, j..end_added));
                (i, j) = (end_removed, end_added);
            }
            None => {
                out.other_removed.push(i);
                if j < added.len() {
                    out.other_added.push(j);
                }
                i += 1;
                j = (j + 1).min(added.len());
            }
        }
    }
    let rest = j..added.len();
    match out.groups.last_mut() {
        Some((_, last)) if last.end == j && added[rest.clone()].iter().all(Vec::is_empty) => {
            last.end = added.len();
        }
        _ => out.other_added.extend(rest),
    }
    Ok(out)
}

/// The session a line is credited to, `None` for no session.
type Owner = Option<String>;

/// Who is credited with a group of lines that keeps its tokens, and which
/// of the lines it removes each takes away (by position), given each removed
/// line's writer and whether it has a token. The lines with a token decide
/// (every line, in a group without any). Lines of several sessions joined or
/// re-split (issue #689): each session takes away its own lines and is
/// credited with every line the group gives, as with a line both wrote; a
/// line that decides for none of them goes with the first. A deciding line
/// of no session's makes the group no one's.
fn group_owners(lines: &[(Owner, bool)]) -> Vec<(Owner, Vec<usize>)> {
    let any_token = lines.iter().any(|(_, token)| *token);
    let owners: BTreeSet<&Owner> = lines
        .iter()
        .filter(|(_, token)| *token || !any_token)
        .map(|(owner, _)| owner)
        .collect();
    if owners.is_empty() || owners.contains(&&None) {
        return vec![(None, (0..lines.len()).collect())];
    }
    let mut taken: Vec<(Owner, Vec<usize>)> = owners
        .into_iter()
        .map(|owner| (owner.clone(), Vec::new()))
        .collect();
    for (at, (owner, _)) in lines.iter().enumerate() {
        let to = taken.iter().position(|(o, _)| o == owner).unwrap_or(0);
        if let Some((_, rows)) = taken.get_mut(to) {
            rows.push(at);
        }
    }
    taken
}

/// Who is credited with the lines a change of `change.before` into
/// `change.after` gives, where `author` says who wrote each line of
/// `before`, by its line key.
///
/// A group of lines that keeps its tokens is credited to the sessions that
/// wrote the lines it removes (those with a token; a group of lines without
/// any goes by all its removed lines): each session with its own removed
/// lines and every line the group gives, so a line joined from two
/// sessions' lines is both's (issue #689). A committed line counts as the
/// command's session's unless the change `overlapped` another session's
/// command; an unknown line credits the group to no session. The other
/// lines of a change are the command's session's when nothing overlapped
/// and every line they remove is committed or that session's own; otherwise
/// no session's.
///
/// A credited line whose key the uncredited part also adds or removes is
/// not credited: the journal matches lines by content, so that copy could
/// be taken for the other. `None` when the versions cannot be compared (not
/// UTF-8, the work bound, or more credited lines than the journal keeps).
pub(crate) fn authors(change: &Change<'_>, author: impl Fn(&str) -> Author) -> Option<Credited> {
    authors_within(change, author, MAX_WORK)
}

fn record_lines<'a>(
    nets: &mut BTreeMap<Owner, BTreeMap<String, i64>>,
    owner: Owner,
    removed: impl IntoIterator<Item = &'a [u8]>,
    added: impl IntoIterator<Item = &'a [u8]>,
) {
    let net = nets.entry(owner).or_default();
    for line in removed {
        *net.entry(line_key(line)).or_default() -= 1;
    }
    for line in added {
        *net.entry(line_key(line)).or_default() += 1;
    }
}

/// `authors`, examining at most `limit` tokens.
fn authors_within(
    change: &Change<'_>,
    author: impl Fn(&str) -> Author,
    limit: usize,
) -> Option<Credited> {
    let changes = crate::lines::compared(
        std::str::from_utf8(change.before).ok()?,
        std::str::from_utf8(change.after).ok()?,
    )?;
    fn split_lines(b: &[u8]) -> Vec<&[u8]> {
        b.split_inclusive(|byte| *byte == b'\n').collect()
    }
    let (old, new) = (split_lines(change.before), split_lines(change.after));
    let (old_tokens, new_tokens) = (
        version_tokens(change.before, change.language),
        version_tokens(change.after, change.language),
    );
    let command = || Some(change.command.to_owned());
    let resolve = |line: &[u8]| -> Owner {
        match author(&line_key(line)) {
            Author::Committed if change.overlapped => None,
            Author::Committed => command(),
            Author::Session(session) => Some(session),
            Author::Unknown => None,
        }
    };
    let mut nets: BTreeMap<Owner, BTreeMap<String, i64>> = BTreeMap::new();
    let mut left = limit;
    // Each change as the lines it replaces in `before` and those it gives in
    // `after`. Changes with only blank lines between them are one: the
    // comparison may have matched a blank line inside one reformat.
    let mut blocks: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)> = Vec::new();
    // Added lines start this far after removed ones in `after`.
    let mut shift: isize = 0;
    for run in changes {
        let start = (run.start as usize).checked_sub(1)?;
        let (count_removed, count_added) = (run.removed as usize, run.added as usize);
        let from = start.checked_add_signed(shift)?;
        shift += count_added as isize - count_removed as isize;
        let (rows, cols) = (start..start + count_removed, from..from + count_added);
        match blocks.last_mut() {
            Some((last_rows, last_cols))
                if old
                    .get(last_rows.end..rows.start)?
                    .iter()
                    .all(|line| line.iter().all(u8::is_ascii_whitespace)) =>
            {
                last_rows.end = rows.end;
                last_cols.end = cols.end;
            }
            _ => blocks.push((rows, cols)),
        }
    }
    for (rows, cols) in blocks {
        let removed_lines = old.get(rows.clone())?;
        let added_lines = new.get(cols.clone())?;
        let removed = old_tokens.get(rows)?;
        let added = new_tokens.get(cols)?;
        spend(
            &mut left,
            removed.iter().chain(added).map(Vec::len).sum::<usize>(),
        )
        .ok()?;
        let parts = split(removed, added, &mut left).ok()?;
        for (rows, cols) in &parts.groups {
            let written: Vec<(Owner, bool)> = rows
                .clone()
                .map(|r| {
                    let line = removed_lines.get(r).copied().unwrap_or_default();
                    (resolve(line), removed.get(r).is_some_and(|t| !t.is_empty()))
                })
                .collect();
            for (owner, taken) in group_owners(&written) {
                record_lines(
                    &mut nets,
                    owner,
                    taken
                        .iter()
                        .filter_map(|k| removed_lines.get(rows.start + k).copied()),
                    cols.clone().filter_map(|c| added_lines.get(c).copied()),
                );
            }
        }
        let others_own = !change.overlapped
            && parts.other_removed.iter().all(|r| {
                removed_lines
                    .get(*r)
                    .is_some_and(|line| resolve(line).as_deref() == Some(change.command))
            });
        record_lines(
            &mut nets,
            if others_own { command() } else { None },
            parts
                .other_removed
                .iter()
                .filter_map(|r| removed_lines.get(*r).copied()),
            parts
                .other_added
                .iter()
                .filter_map(|c| added_lines.get(*c).copied()),
        );
    }
    let uncredited = nets.remove(&None).unwrap_or_default();
    let mut dropped = uncredited.values().any(|count| *count != 0);
    let mut sessions = BTreeMap::new();
    for (owner, net) in nets {
        let Some(session) = owner else { continue };
        let mut lines = Lines {
            added: Vec::new(),
            removed: Vec::new(),
        };
        for (key, count) in net {
            if count == 0 {
                continue;
            }
            if uncredited.get(&key).is_some_and(|c| *c != 0) {
                dropped = true;
                continue;
            }
            let side = if count > 0 {
                &mut lines.added
            } else {
                &mut lines.removed
            };
            side.extend(std::iter::repeat_n(key, count.unsigned_abs() as usize));
        }
        if lines.added.len() > MAX_KEYS || lines.removed.len() > MAX_KEYS {
            return None;
        }
        if !lines.added.is_empty() || !lines.removed.is_empty() {
            sessions.insert(session, lines);
        }
    }
    let whole = !dropped && sessions.keys().all(|session| session == change.command);
    Some(Credited { sessions, whole })
}

#[cfg(test)]
#[path = "../tests/properties/reformat.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "me";

    fn keys(lines: &[&str]) -> Vec<String> {
        let mut keys: Vec<String> = lines.iter().map(|l| line_key(l.as_bytes())).collect();
        keys.sort();
        keys
    }

    /// Who wrote each line of `before`: `who` maps a line's text to its
    /// author; any other line is committed.
    fn credit(
        before: &str,
        after: &str,
        language: Language,
        overlapped: bool,
        who: &[(&str, Author)],
    ) -> Credited {
        let who: BTreeMap<String, Author> = who
            .iter()
            .map(|(line, author)| (line_key(line.as_bytes()), author.clone()))
            .collect();
        let change = Change {
            before: before.as_bytes(),
            after: after.as_bytes(),
            language,
            command: ME,
            overlapped,
        };
        authors(&change, |key| {
            who.get(key).cloned().unwrap_or(Author::Committed)
        })
        .unwrap()
    }

    fn session(name: &str) -> Author {
        Author::Session(name.into())
    }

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
        // A non-ASCII character is part of its word.
        assert_eq!(tokens("é1 x".as_bytes(), code), vec!["é1".as_bytes(), b"x"]);
        // Other files: all whitespace removed, so words may meet.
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
        // TypeScript and JavaScript have no one-element tuple syntax.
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
        // Raw, byte, char, multiline strings, lifetimes, and quotes in comments.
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
        // Template literals (with substitutions) and unterminated quotes.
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
    fn a_reformat_keeps_each_lines_author_whoever_ran_it() {
        let before = "keep\nfn a(x,y) {}\nfn b(p,q) {}\n";
        let after = "keep\nfn a(x, y) {}\nfn b(p, q) {}\n";
        for overlapped in [false, true] {
            let credited = credit(
                before,
                after,
                Language::Rust,
                overlapped,
                &[
                    ("fn a(x,y) {}\n", session("alice")),
                    ("fn b(p,q) {}\n", session("bob")),
                ],
            );
            assert!(!credited.whole);
            assert_eq!(credited.sessions["alice"].added, keys(&["fn a(x, y) {}\n"]));
            assert_eq!(
                credited.sessions["alice"].removed,
                keys(&["fn a(x,y) {}\n"])
            );
            assert_eq!(credited.sessions["bob"].added, keys(&["fn b(p, q) {}\n"]));
            assert!(!credited.sessions.contains_key(ME));
        }
        // All the command's session's own: the whole change is its own.
        let mine = credit(
            before,
            after,
            Language::Rust,
            true,
            &[
                ("fn a(x,y) {}\n", session(ME)),
                ("fn b(p,q) {}\n", session(ME)),
            ],
        );
        assert!(mine.whole, "{mine:?}");
    }

    #[test]
    fn joined_and_split_lines_are_a_reformat_and_a_wrapped_lists_trailing_comma_is_not_a_token() {
        let alice = |text: &'static str| -> Vec<(&'static str, Author)> {
            text.split_inclusive('\n')
                .map(|line| (line, session("alice")))
                .collect()
        };
        let before = "call(a,\nb);\nlong(x, y, z);\n";
        let after = "call(a, b);\nlong(\n    x,\n    y,\n    z,\n);\n";
        let code = credit(before, after, Language::Rust, true, &alice(before));
        assert!(
            code.sessions["alice"].added.len() == 6 && code.sessions.len() == 1,
            "{code:?}"
        );
        // Wrapped with a trailing comma whose closing bracket did not change.
        let wrapped = credit(
            "f(\n    a,\n    b\n)\n",
            "f(\n    a,\n    b,\n)\n",
            Language::Rust,
            true,
            &alice("f(\n    a,\n    b\n)\n"),
        );
        assert_eq!(wrapped.sessions["alice"].added, keys(&["    b,\n"]));
        // In Markdown, or any other file, a comma is a comma: only the
        // joined call keeps its author.
        for language in [Language::Prose, Language::Other] {
            let other = credit(before, after, language, true, &alice(before));
            assert_eq!(
                other.sessions["alice"].added,
                keys(&["call(a, b);\n"]),
                "{language:?}"
            );
        }
        // A comma before anything else is still a token.
        let changed = credit(
            "f(a, b)\n",
            "f(a b)\n",
            Language::Rust,
            true,
            &alice("f(a, b)\n"),
        );
        assert!(changed.sessions.is_empty(), "{changed:?}");
    }

    #[test]
    fn a_rewrapped_markdown_paragraph_and_reindented_other_text_keep_their_author() {
        let before = "# Title\n\nA paragraph that\nwraps   here and\nends.\n";
        let after = "# Title\n\nA paragraph that wraps here\nand ends.\n";
        let who: Vec<(&str, Author)> = before
            .split_inclusive('\n')
            .skip(2)
            .map(|line| (line, session("bob")))
            .collect();
        let prose = credit(before, after, Language::Prose, true, &who);
        assert_eq!(
            prose.sessions["bob"].added,
            keys(&["A paragraph that wraps here\n", "and ends.\n"])
        );
        let toml = credit(
            "[a]\nkey=1\n",
            "[a]\n  key = 1\n",
            Language::Other,
            true,
            &[("key=1\n", session("bob"))],
        );
        assert_eq!(toml.sessions["bob"].added, keys(&["  key = 1\n"]));
    }

    #[test]
    fn a_token_change_is_the_commands_unless_it_overlapped_or_rewrote_anothers_line() {
        let before = "keep\nlet total = 1;\n";
        let after = "keep\nlet sum = 1;\nsum;\n";
        let own = [("let total = 1;\n", session(ME))];
        let alone = credit(before, after, Language::Rust, false, &own);
        assert!(alone.whole, "{alone:?}");
        // While another session's command ran: no session's.
        let overlapped = credit(before, after, Language::Rust, true, &own);
        assert!(
            overlapped.sessions.is_empty() && !overlapped.whole,
            "{overlapped:?}"
        );
        // Rewriting another session's uncommitted line: no session's.
        let theirs = credit(
            before,
            after,
            Language::Rust,
            false,
            &[("let total = 1;\n", session("bob"))],
        );
        assert!(theirs.sessions.is_empty() && !theirs.whole, "{theirs:?}");
        // A pure addition while nothing ran is the command's.
        let added = credit("a\n", "a\nb\n", Language::Rust, false, &[]);
        assert!(added.whole && added.sessions[ME].added == keys(&["b\n"]));
    }

    #[test]
    fn committed_lines_count_as_the_commands_only_when_nothing_overlapped() {
        let before = "fn a(x,y) {}\n";
        let after = "fn a(x, y) {}\n";
        assert!(credit(before, after, Language::Rust, false, &[]).whole);
        let overlapped = credit(before, after, Language::Rust, true, &[]);
        assert!(overlapped.sessions.is_empty() && !overlapped.whole);
    }

    #[test]
    fn a_group_of_several_sessions_lines_is_each_ones_and_of_unknown_lines_no_ones() {
        // Alice's line and Bob's joined into one (issue #689): each gives up
        // its own line, and the joined line is both's.
        let joined = credit(
            "call(a,\nb);\n",
            "call(a, b);\n",
            Language::Rust,
            false,
            &[("call(a,\n", session("alice")), ("b);\n", session("bob"))],
        );
        assert!(!joined.whole, "{joined:?}");
        assert_eq!(joined.sessions.len(), 2, "{joined:?}");
        for (who, line) in [("alice", "call(a,\n"), ("bob", "b);\n")] {
            assert_eq!(
                joined.sessions[who].added,
                keys(&["call(a, b);\n"]),
                "{who}"
            );
            assert_eq!(joined.sessions[who].removed, keys(&[line]), "{who}");
        }
        // Bob's line joined to a committed one, while nothing else ran: the
        // committed line counts as the command's session's.
        let with_committed = credit(
            "call(a,\nb);\n",
            "call(a, b);\n",
            Language::Rust,
            false,
            &[("b);\n", session("bob"))],
        );
        assert_eq!(with_committed.sessions[ME].removed, keys(&["call(a,\n"]));
        assert_eq!(with_committed.sessions["bob"].removed, keys(&["b);\n"]));
        // A blank line inside the group goes with the first session only.
        let blank = credit(
            "call(a,\n\nb);\n",
            "call(a, b);\n",
            Language::Rust,
            false,
            &[("call(a,\n", session("alice")), ("b);\n", session("bob"))],
        );
        assert_eq!(blank.sessions["alice"].removed, keys(&["\n", "call(a,\n"]));
        assert_eq!(blank.sessions["bob"].removed, keys(&["b);\n"]));
        // A line of no known session's: the group is no one's.
        let partly_unknown = credit(
            "call(a,\nb);\n",
            "call(a, b);\n",
            Language::Rust,
            false,
            &[("call(a,\n", session("alice")), ("b);\n", Author::Unknown)],
        );
        assert!(partly_unknown.sessions.is_empty() && !partly_unknown.whole);
        let unknown = credit(
            "f(a,b);\n",
            "f(a, b);\n",
            Language::Rust,
            false,
            &[("f(a,b);\n", Author::Unknown)],
        );
        assert!(unknown.sessions.is_empty() && !unknown.whole);
    }

    #[test]
    fn a_line_also_in_the_uncredited_part_is_not_credited() {
        // Bob's `x();` is reformatted; another `x();` is added by a change
        // nobody is credited with, so neither copy is credited.
        let credited = credit(
            "x( );\ny\n",
            "x();\nz\nx();\n",
            Language::Rust,
            true,
            &[("x( );\n", session("bob")), ("y\n", session("bob"))],
        );
        assert!(!credited.whole);
        assert!(
            credited
                .sessions
                .get("bob")
                .is_none_or(|lines| !lines.added.contains(&line_key(b"x();\n"))),
            "{credited:?}"
        );
    }

    #[test]
    fn lines_without_tokens_join_a_neighbouring_group() {
        let who: Vec<(&str, Author)> =
            vec![("fn a() {\n", session("alice")), ("x\n", session("alice"))];
        // A blank line removed between Alice's lines, and one added after.
        let credited = credit(
            "fn a() {\n\nx\n}\n",
            "fn a() {\n    x\n\n}\n",
            Language::Rust,
            true,
            &who,
        );
        assert_eq!(credited.sessions.len(), 1, "{credited:?}");
        assert!(
            credited.sessions["alice"]
                .added
                .contains(&line_key(b"    x\n"))
        );
    }

    fn rust_change<'a>(before: &'a [u8], after: &'a [u8]) -> Change<'a> {
        Change {
            before,
            after,
            language: Language::Rust,
            command: ME,
            overlapped: true,
        }
    }

    #[test]
    fn not_utf8_or_past_the_work_bound_is_not_compared() {
        assert!(authors(&rust_change(b"\xff\n", b"x\n"), |_| Author::Committed).is_none());
        // A long line split in two: 4,000 tokens to read, 4,000 to gather
        // and 2,000 to compare. Within a bound of that, it is compared;
        // below, nothing.
        let long: String = (0..1000).map(|n| format!("a{n} ")).collect();
        let before = format!("{long}{long}\n");
        let after = format!("{long}\n{long}\n");
        let change = rust_change(before.as_bytes(), after.as_bytes());
        let bob = |_: &str| Author::Session("bob".into());
        assert_eq!(
            authors_within(&change, bob, 10_000).unwrap().sessions["bob"]
                .added
                .len(),
            2
        );
        assert!(authors_within(&change, bob, 9_999).is_none());
    }

    /// A large file every line of which is re-indented: what one file's
    /// comparison costs at the journal's limit of 8,192 credited lines.
    #[test]
    fn a_large_reformat_is_compared_within_the_bound() {
        let before: String = (0..8000)
            .map(|n| format!("fn f{n}(a,b) {{ a+b }}\n"))
            .collect();
        let after: String = (0..8000)
            .map(|n| format!("    fn f{n}(a, b) {{ a + b }}\n"))
            .collect();
        let change = rust_change(before.as_bytes(), after.as_bytes());
        let started = std::time::Instant::now();
        let credited = authors(&change, |_| Author::Session("bob".into())).unwrap();
        eprintln!(
            "{} KiB, 8,000 lines re-indented: {:?}",
            before.len() / 1024,
            started.elapsed()
        );
        assert_eq!(credited.sessions["bob"].added.len(), 8000);
        assert!(!credited.whole);
    }
}
