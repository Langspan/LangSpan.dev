//! Where in a file an edit falls, for region admission ([ADR 0012]).
//!
//! Pure: the caller reads the file once and passes its bytes; nothing here
//! touches the disk. Every answer is `None`, meaning "hold the whole file",
//! unless the edit can be placed exactly and every line it touches belongs to
//! a known definition (parsed languages) or the language is not parsed (line
//! ranges with a margin). Ambiguity always falls back to the whole file.
//!
//! [ADR 0012]: ../docs/adr/0012-region-admission.md

pub(crate) mod breaks;
pub(crate) mod line_diff;
pub(crate) mod line_keys;
pub(crate) mod patch;
pub use patch::{patch_edits, patch_paths};

use crate::ids::sha256;
use langspan_core::{MAX_KEY_DEPTH, MAX_REGIONS, PathRegions, Region};
use langspan_graph::{Language, Symbol};

/// Larger files are held whole: the parser's own bound.
pub(crate) const MAX_LOCATED_BYTES: usize = langspan_graph::MAX_SOURCE_BYTES;
/// Lines added on each side of a range in a file whose language is not parsed.
const LINE_MARGIN: u32 = 3;
/// Lines of a hunk or replacement times definitions examined, at most.
const MAX_WORK: usize = 4_000_000;

/// What a tool call will change in one file, as the host's input states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Claude Code string replacements, applied in order (`Edit`, `MultiEdit`).
    Replace(Vec<Replacement>),
    /// Codex `apply_patch` hunks of one `Update File` section.
    Hunks(Vec<Hunk>),
    /// Claude Code `Write`: the file's whole new content. Never placed in a
    /// region; its changed lines are found by comparison.
    Write(String),
    /// A `Write` whose content the host cut: the whole file, text unknown.
    CutWrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub old: String,
    pub new: String,
    pub replace_all: bool,
}

pub(crate) fn replaced(content: &str, replacements: &[Replacement]) -> Option<String> {
    if replacements.is_empty() || replacements.len() > MAX_REGIONS {
        return None;
    }
    let mut current = content.to_owned();
    for replacement in replacements {
        let old = replacement.old.as_str();
        if old.is_empty() {
            return None;
        }
        let count = current.matches(old).count();
        if count == 0 || (count > 1 && !replacement.replace_all) {
            return None;
        }
        replaced_size(current.len(), count, old.len(), replacement.new.len())?;
        current = current.replace(old, &replacement.new);
    }
    Some(current)
}

pub(crate) fn replaced_size(len: usize, count: usize, old: usize, new: usize) -> Option<usize> {
    len.checked_sub(count.checked_mul(old)?)?
        .checked_add(count.checked_mul(new)?)
        .filter(|size| *size <= MAX_LOCATED_BYTES)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkLine {
    Context,
    Removed,
    Added,
}

/// One hunk: its lines in order, each with its kind and text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hunk {
    pub lines: Vec<(HunkLine, String)>,
}

/// The regions of `path` that `edit` touches in `bytes`, or `None` for the
/// whole file.
pub(crate) fn locate(path: &str, bytes: &[u8], edit: &Edit) -> Option<PathRegions> {
    if bytes.len() > MAX_LOCATED_BYTES {
        return None;
    }
    let content = std::str::from_utf8(bytes).ok()?;
    let ranges = match edit {
        Edit::Replace(replacements) => replacement_ranges(content, replacements, false)?,
        Edit::Hunks(hunks) => hunk_ranges(content, hunks)?,
        Edit::Write(_) | Edit::CutWrite => return None,
    };
    if ranges.is_empty() {
        return None;
    }
    let lines = file_lines(content);
    let mut regions = match Language::for_path(path) {
        Some(language) => {
            let graph = langspan_graph::extract(language, bytes).ok()?;
            if graph.partial {
                return None;
            }
            symbol_regions(&lines, &graph.symbols, &ranges)?
        }
        None => {
            let last = u32::try_from(lines.len().max(1)).ok()?;
            ranges
                .iter()
                .map(|&(start, end)| Region::Lines {
                    start_line: start.saturating_sub(LINE_MARGIN).max(1),
                    end_line: end.saturating_add(LINE_MARGIN).min(last).max(start),
                })
                .collect()
        }
    };
    regions.sort();
    regions.dedup();
    if regions.is_empty() || regions.len() > MAX_REGIONS {
        return None;
    }
    Some(PathRegions {
        path: path.into(),
        digest: sha256::hex(&sha256::digest(bytes)),
        regions,
    })
}

/// Lines as `apply_patch` sees them: split on `\n`, without the empty piece
/// after a final newline.
pub(crate) fn file_lines(content: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = content.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

fn line_of(content: &str, offset: usize) -> Option<u32> {
    let newlines = content
        .as_bytes()
        .get(..offset)?
        .iter()
        .filter(|b| **b == b'\n')
        .count();
    u32::try_from(newlines + 1).ok()
}

/// One-based inclusive line ranges, in the original content, of the text the
/// replacements remove. Each replacement must match exactly once in the text
/// as the earlier ones left it, and must not touch text an earlier one wrote:
/// otherwise its place in the original cannot be stated, and the answer is
/// the whole file. `replace_all` and an empty `old` are the whole file.
fn replacement_ranges(
    content: &str,
    replacements: &[Replacement],
    allow_unique_replace_all: bool,
) -> Option<Vec<(u32, u32)>> {
    if replacements.is_empty() || replacements.len() > MAX_REGIONS {
        return None;
    }
    let shift_pos =
        |pos: usize, delta: isize| usize::try_from(isize::try_from(pos).ok()? + delta).ok();
    let mut current = content.to_owned();
    let mut written: Vec<(usize, usize, isize)> = Vec::new();
    let mut ranges = Vec::new();
    for replacement in replacements {
        let old = replacement.old.as_str();
        if (replacement.replace_all && !allow_unique_replace_all) || old.is_empty() {
            return None;
        }
        let start = current.find(old)?;
        if current.rfind(old) != Some(start) {
            return None;
        }
        let end = start + old.len();
        if written.iter().any(|&(s, e, _)| start <= e && end >= s) {
            return None;
        }
        let shift: isize = written
            .iter()
            .filter(|&&(_, e, _)| e <= start)
            .map(|&(_, _, delta)| delta)
            .sum();
        let original = shift_pos(start, -shift)?;
        ranges.push((
            line_of(content, original)?,
            line_of(content, original + old.len() - 1)?,
        ));
        let delta =
            isize::try_from(replacement.new.len()).ok()? - isize::try_from(old.len()).ok()?;
        for (s, e, _) in written.iter_mut().filter(|(s, _, _)| *s >= end) {
            *s = shift_pos(*s, delta)?;
            *e = shift_pos(*e, delta)?;
        }
        current.replace_range(start..end, &replacement.new);
        written.push((start, start + replacement.new.len(), delta));
    }
    Some(ranges)
}

/// A comparison deliberately looser than any `apply_patch` applies: ends
/// trimmed, and every character that is not an ASCII letter or digit
/// treated as the same character. A hunk that matches this way in exactly
/// one place can only be applied there.
pub(crate) fn loose(line: &str) -> String {
    line.trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// One-based inclusive line ranges of what each hunk changes: its removed
/// lines, and for an insertion the lines on either side of it. Context lines
/// are not part of the range: the host refuses a hunk whose context no longer
/// matches. Each hunk's context and removed lines must match exactly one place
/// in the file; a hunk with nothing to match is the whole file.
fn hunk_ranges(content: &str, hunks: &[Hunk]) -> Option<Vec<(u32, u32)>> {
    let mut ranges = Vec::new();
    for (hunk, (at, old_len)) in hunks.iter().zip(hunk_places(content, hunks)?) {
        let (mut position, mut bounds) = (0usize, None::<(usize, usize)>);
        let mut mark = |p: usize| {
            bounds = Some(match bounds {
                Some((low, high)) => (low.min(p), high.max(p)),
                None => (p, p),
            });
        };
        for (kind, _) in &hunk.lines {
            match kind {
                HunkLine::Context => position += 1,
                HunkLine::Removed => {
                    mark(position);
                    position += 1;
                }
                HunkLine::Added => {
                    if position > 0 {
                        mark(position - 1);
                    }
                    mark(position);
                }
            }
        }
        let (low, high) = bounds?;
        let limit = old_len - 1;
        ranges.push((
            u32::try_from(at + low.min(limit) + 1).ok()?,
            u32::try_from(at + high.min(limit) + 1).ok()?,
        ));
    }
    Some(ranges)
}

pub(crate) fn survives_wait(before: &str, after: &str, edit: &Edit) -> bool {
    let ranges = |text: &str| match edit {
        Edit::Replace(items) => replacement_ranges(text, items, true),
        Edit::Hunks(items) => {
            let lines = file_lines(text);
            for (hunk, (at, _)) in items.iter().zip(hunk_places(text, items)?) {
                let old = hunk
                    .lines
                    .iter()
                    .filter(|(kind, _)| *kind != HunkLine::Added);
                if !old
                    .enumerate()
                    .all(|(i, (_, line))| lines.get(at + i) == Some(&line.as_str()))
                {
                    return None;
                }
            }
            hunk_ranges(text, items)
        }
        Edit::Write(_) | Edit::CutWrite => None,
    };
    let (Some(old), Some(new), Some(changes)) = (
        ranges(before),
        ranges(after),
        line_diff::compared(before, after),
    ) else {
        return false;
    };
    old.iter().zip(new).all(|(&(start, end), (now, _))| {
        let mut shift = 0i64;
        for change in &changes {
            if change.start + change.removed <= start {
                shift += i64::from(change.added) - i64::from(change.removed);
            } else if change.start <= end {
                return false;
            }
        }
        i64::from(start) + shift == i64::from(now)
    })
}

/// Where each hunk applies: the zero-based line its context and removed
/// lines start at, and how many lines they are, when they match exactly one
/// place in the file under `loose`. `None` if any hunk does not.
pub(crate) fn hunk_places(content: &str, hunks: &[Hunk]) -> Option<Vec<(usize, usize)>> {
    if hunks.is_empty() || hunks.len() > MAX_REGIONS {
        return None;
    }
    let file: Vec<String> = file_lines(content).iter().map(|line| loose(line)).collect();
    let mut places = Vec::with_capacity(hunks.len());
    for hunk in hunks {
        let mut old: Vec<String> = hunk
            .lines
            .iter()
            .filter(|(kind, _)| *kind != HunkLine::Added)
            .map(|(_, text)| loose(text))
            .collect();
        // The host retries a hunk without its trailing empty lines; a match of
        // the shorter form is the one that must be unique.
        while old.last().is_some_and(String::is_empty) {
            old.pop();
        }
        if old.is_empty() || old.len() > file.len() || file.len().checked_mul(old.len())? > MAX_WORK
        {
            return None;
        }
        let mut matches = file
            .windows(old.len())
            .enumerate()
            .filter(|(_, window)| *window == old.as_slice())
            .map(|(at, _)| at);
        let at = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        places.push((at, old.len()));
    }
    Some(places)
}

/// Lines directly above a definition that belong to it: attributes,
/// decorators and comments, with no blank line between. A C# attribute
/// (`[Obsolete]`) is a whole line in brackets, so a statement such as
/// JavaScript's `[a, b] = f();` is not one.
fn leading(line: &str) -> bool {
    let line = line.trim();
    ["#", "@", "//", "/*", "*"]
        .iter()
        .any(|p| line.starts_with(p))
        || (line.starts_with('[') && line.ends_with(']'))
}

struct Definition<'a> {
    symbol: &'a Symbol,
    /// First line including attributes, decorators and leading comments.
    start: u32,
}

/// The definitions the ranges fall in, keyed by name below the enclosing
/// definitions, so that two methods of one type are different symbols while
/// an edit anywhere in one function is the same symbol. A non-blank line in
/// no definition (an import, a top-level statement, an `impl` header) makes
/// the answer the whole file.
fn symbol_regions(
    lines: &[&str],
    symbols: &[Symbol],
    ranges: &[(u32, u32)],
) -> Option<Vec<Region>> {
    let text = |line: u32| lines.get(line.checked_sub(1)? as usize).copied();
    let definitions: Vec<Definition> = symbols
        .iter()
        .filter(|symbol| symbol.line >= 1 && symbol.line <= symbol.end_line)
        .map(|symbol| {
            let mut start = symbol.line;
            while start > 1
                && text(start - 1).is_some_and(|line| !line.trim().is_empty() && leading(line))
                && !symbols.iter().any(|other| {
                    other.line < start
                        && start - 1 <= other.end_line
                        && !(other.line <= symbol.line && symbol.end_line <= other.end_line)
                })
            {
                start -= 1;
            }
            Definition { symbol, start }
        })
        .collect();
    let touched: usize = ranges
        .iter()
        .map(|&(first, last)| (last - first + 1) as usize)
        .sum();
    if touched.checked_mul(definitions.len().max(1))? > MAX_WORK {
        return None;
    }
    let mut chosen = std::collections::BTreeSet::new();
    for &(first, last) in ranges {
        let mut keyed = false;
        for line in first..=last {
            let innermost = definitions
                .iter()
                .enumerate()
                .filter(|(_, d)| d.start <= line && line <= d.symbol.end_line)
                .min_by(|(_, a), (_, b)| {
                    (
                        a.symbol.end_line - a.start,
                        std::cmp::Reverse(a.start),
                        &a.symbol.name,
                    )
                        .cmp(&(
                            b.symbol.end_line - b.start,
                            std::cmp::Reverse(b.start),
                            &b.symbol.name,
                        ))
                });
            match innermost {
                Some((index, _)) => {
                    keyed = true;
                    chosen.insert(index);
                }
                None if text(line).is_none_or(|l| l.trim().is_empty()) => {}
                None => return None,
            }
        }
        if !keyed {
            return None;
        }
    }
    Some(
        chosen
            .into_iter()
            .filter_map(|index| definitions.get(index))
            .map(|definition| Region::Symbol {
                key: key(&definitions, definition),
                digest: symbol_digest(lines, definition),
                start_line: definition.start,
                end_line: definition.symbol.end_line,
            })
            .collect(),
    )
}

/// The definition's name below the names of the definitions enclosing it,
/// outermost first. A key cut at the depth bound is a prefix, so it can
/// only conflict more.
fn key(definitions: &[Definition], definition: &Definition) -> Vec<String> {
    let inner = definition.symbol;
    let mut enclosing: Vec<&Symbol> = definitions
        .iter()
        .map(|d| d.symbol)
        .filter(|outer| {
            outer.line <= inner.line
                && inner.end_line <= outer.end_line
                && outer.end_line - outer.line > inner.end_line - inner.line
        })
        .collect();
    enclosing.sort_by_key(|outer| std::cmp::Reverse(outer.end_line - outer.line));
    let mut key: Vec<String> = enclosing.into_iter().map(|o| o.name.clone()).collect();
    key.push(inner.name.clone());
    key.truncate(MAX_KEY_DEPTH);
    key
}

/// SHA-256 of the definition's lines, each without trailing whitespace (and
/// so without a carriage return), joined by newlines.
fn symbol_digest(lines: &[&str], definition: &Definition) -> String {
    let first = definition.start as usize - 1;
    let last = (definition.symbol.end_line as usize).min(lines.len());
    let text = lines
        .get(first..last.max(first))
        .unwrap_or_default()
        .iter()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n");
    sha256::hex(&sha256::digest(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str = "use std::fmt;

/// The first.
#[inline]
fn alpha() -> u32 {
    let one = 1;
    one
}

fn beta() -> u32 {
    2
}

struct Store;

impl Store {
    fn open(&self) -> u32 {
        3
    }

    fn close(&self) -> u32 {
        4
    }
}

fn outer() -> u32 {
    fn inner() -> u32 {
        5
    }
    inner()
}
";

    const PYTHON: &str = "import os


class Store:
    limit = 3

    def open(self):
        return 1

    @staticmethod
    def close():
        return 2


def helper():
    return os.sep
";

    fn replace(old: &str, new: &str) -> Edit {
        Edit::Replace(vec![Replacement {
            old: old.into(),
            new: new.into(),
            replace_all: false,
        }])
    }

    fn keys(located: &PathRegions) -> Vec<String> {
        located
            .regions
            .iter()
            .map(|region| match region {
                Region::Symbol { key, .. } => key.join("::"),
                Region::Lines {
                    start_line,
                    end_line,
                } => format!("{start_line}-{end_line}"),
            })
            .collect()
    }

    fn rust(edit: &Edit) -> Option<Vec<String>> {
        locate("src/lib.rs", RUST.as_bytes(), edit).map(|located| keys(&located))
    }

    fn assert_cases(path: &str, src: &str, cases: &[(&str, &str, Option<&[&str]>)]) {
        for &(old, new, want) in cases {
            let got = locate(path, src.as_bytes(), &replace(old, new)).map(|l| keys(&l));
            let want = want.map(|k| k.iter().map(|s| (*s).to_owned()).collect());
            assert_eq!(got, want, "{path}: {old:?} -> {new:?}");
        }
    }

    #[test]
    fn a_claude_edit_is_the_definition_holding_its_unique_old_string() {
        assert_cases(
            "src/lib.rs",
            RUST,
            &[
                ("    one\n", "    one + 1\n", Some(&["alpha"])),
                ("let one = 1;", "let one = 2;", Some(&["alpha"])),
                ("#[inline]", "#[inline(always)]", Some(&["alpha"])),
                ("    2\n", "    20\n", Some(&["beta"])),
                (
                    "    one\n}\n\nfn beta",
                    "    one\n}\n\nfn gamma",
                    Some(&["alpha", "beta"]),
                ),
            ],
        );
    }

    #[test]
    fn methods_and_nested_functions_are_keyed_below_their_enclosing_definitions() {
        assert_cases(
            "src/lib.rs",
            RUST,
            &[
                ("        3\n", "        30\n", Some(&["open"])),
                ("        4\n", "        40\n", Some(&["close"])),
                ("        5\n", "        50\n", Some(&["outer::inner"])),
                ("    inner()\n", "    inner() + 1\n", Some(&["outer"])),
            ],
        );
        assert_cases(
            "app.py",
            PYTHON,
            &[
                ("return 1", "return 10", Some(&["Store::open"])),
                ("return 2", "return 20", Some(&["Store::close"])),
                ("@staticmethod", "@classmethod", Some(&["Store::close"])),
                ("limit = 3", "limit = 4", Some(&["Store"])),
                ("return os.sep", "return os.pathsep", Some(&["helper"])),
                ("import os", "import sys", None),
            ],
        );
    }

    #[test]
    fn a_java_method_holds_its_annotations_and_javadoc() {
        const JAVA: &str = "package shop;

public class Orders {
    /** Places one order. */
    @Override
    public Order place(Cart cart) {
        return null;
    }

    private int count() {
        return 0;
    }
}
";
        assert_cases(
            "src/main/java/shop/Orders.java",
            JAVA,
            &[
                (
                    "return null;",
                    "return new Order();",
                    Some(&["Orders::place"]),
                ),
                ("@Override", "@Deprecated", Some(&["Orders::place"])),
                (
                    "Places one order.",
                    "Places an order.",
                    Some(&["Orders::place"]),
                ),
                ("return 0;", "return 1;", Some(&["Orders::count"])),
                ("package shop;", "package store;", None),
            ],
        );
    }

    #[test]
    fn a_csharp_method_holds_its_attributes_and_doc_comment() {
        const CSHARP: &str = "namespace Shop;

public class Orders
{
    /// <summary>Places one order.</summary>
    [Obsolete]
    public Order Place(Cart cart)
    {
        return null;
    }

    private int Count()
    {
        return 0;
    }
}
";
        assert_cases(
            "src/Shop/Orders.cs",
            CSHARP,
            &[
                (
                    "return null;",
                    "return new Order();",
                    Some(&["Orders::Place"]),
                ),
                ("[Obsolete]", "[Obsolete(\"no\")]", Some(&["Orders::Place"])),
                (
                    "Places one order.",
                    "Places an order.",
                    Some(&["Orders::Place"]),
                ),
                ("return 0;", "return 1;", Some(&["Orders::Count"])),
                ("namespace Shop;", "namespace Store;", None),
            ],
        );
    }

    /// A C function holds its comment; a macro directly above it is a
    /// definition of its own, and an `#include` is in none.
    #[test]
    fn a_c_function_holds_its_comment_and_a_macro_above_it_is_its_own() {
        const C: &str = "#include \"orders.h\"

#define LIMIT 3
/* Places one order. */
int place(struct cart *cart)
{
    return LIMIT;
}

static int count(void)
{
    return 0;
}
";
        assert_cases(
            "src/orders.c",
            C,
            &[
                ("return LIMIT;", "return 4;", Some(&["place"])),
                ("one order", "an order", Some(&["place"])),
                ("LIMIT 3", "LIMIT 4", Some(&["LIMIT"])),
                ("return 0;", "return 1;", Some(&["count"])),
                ("orders.h", "shop.h", None),
            ],
        );
    }

    #[test]
    fn a_bracketed_statement_above_a_function_is_not_its_attribute() {
        const SCRIPT: &str =
            "let a, b;\n[a, b] = pair();\nexport function run() {\n  return a;\n}\n";
        let located = locate(
            "web/run.ts",
            SCRIPT.as_bytes(),
            &replace("[a, b] = pair();", "[b, a] = pair();"),
        );
        assert_eq!(located, None, "a statement outside any definition");
    }

    #[test]
    fn ambiguity_or_an_edit_outside_any_definition_is_the_whole_file() {
        for edit in [
            replace("absent text", "x"),
            replace("}\n", "};\n"),
            replace("", "x"),
            Edit::Replace(vec![Replacement {
                old: "    2\n".into(),
                new: "    20\n".into(),
                replace_all: true,
            }]),
            replace("use std::fmt;", "use std::io;"),
            replace("impl Store {", "impl Store where Self: Sized {"),
        ] {
            assert_eq!(rust(&edit), None, "{edit:?}");
        }
        let broken = format!("{RUST}\nfn broken( {{\n");
        assert_eq!(
            locate(
                "src/lib.rs",
                broken.as_bytes(),
                &replace("    2\n", "    3\n")
            ),
            None
        );
        let large = format!("{RUST}{}", " ".repeat(MAX_LOCATED_BYTES));
        assert_eq!(
            locate(
                "src/lib.rs",
                large.as_bytes(),
                &replace("    2\n", "    3\n")
            ),
            None
        );
        assert_eq!(locate("src/lib.rs", b"\xff\xfe", &replace("x", "y")), None);
    }

    #[test]
    fn a_multi_edit_is_the_union_and_any_ambiguity_is_the_whole_file() {
        let edits = |pairs: &[(&str, &str)]| {
            Edit::Replace(
                pairs
                    .iter()
                    .map(|(old, new)| Replacement {
                        old: (*old).into(),
                        new: (*new).into(),
                        replace_all: false,
                    })
                    .collect(),
            )
        };
        assert_eq!(
            rust(&edits(&[
                ("    2\n", "    20\n"),
                ("        4\n", "        40\n")
            ]))
            .unwrap(),
            ["beta", "close"]
        );
        assert_eq!(
            rust(&edits(&[("    2\n", "    marker\n"), ("marker", "two")])),
            None
        );
        assert_eq!(
            rust(&edits(&[
                ("    2\n", "        4\n"),
                ("        4\n", "x\n")
            ])),
            None
        );
        assert_eq!(
            rust(&edits(&[
                ("    one\n", "    one\n    + 0\n    + 0\n"),
                ("        5\n", "        6\n")
            ]))
            .unwrap(),
            ["alpha", "outer::inner"]
        );
    }

    fn hunk(lines: &[(HunkLine, &str)]) -> Hunk {
        Hunk {
            lines: lines
                .iter()
                .map(|(kind, text)| (*kind, (*text).into()))
                .collect(),
        }
    }

    #[test]
    fn a_codex_hunk_is_located_by_its_context_and_removed_lines() {
        use HunkLine::*;
        let change = hunk(&[
            (Context, "fn beta() -> u32 {"),
            (Removed, "    2"),
            (Added, "    20"),
            (Context, "}"),
        ]);
        assert_eq!(rust(&Edit::Hunks(vec![change.clone()])).unwrap(), ["beta"]);
        let edge = hunk(&[
            (Context, "}"),
            (Context, ""),
            (Context, "fn beta() -> u32 {"),
            (Removed, "    2"),
            (Added, "    20"),
        ]);
        assert_eq!(rust(&Edit::Hunks(vec![edge])).unwrap(), ["beta"]);
        let insert = hunk(&[
            (Context, "    let one = 1;"),
            (Added, "    let two = 2;"),
            (Context, "    one"),
        ]);
        assert_eq!(rust(&Edit::Hunks(vec![insert])).unwrap(), ["alpha"]);
        let close = hunk(&[(Removed, "        4"), (Added, "        40")]);
        assert_eq!(
            rust(&Edit::Hunks(vec![change, close])).unwrap(),
            ["beta", "close"]
        );
        let loose = hunk(&[
            (Context, "fn beta() -> u32 {   "),
            (Removed, "\t2"),
            (Added, "    20"),
        ]);
        assert_eq!(rust(&Edit::Hunks(vec![loose])).unwrap(), ["beta"]);
    }

    #[test]
    fn waiting_edits_require_unique_matches_on_unchanged_lines() {
        use HunkLine::*;
        let before = "first\nunique needle\nlast\n";
        for edit in [
            replace("needle", "thread"),
            Edit::Hunks(vec![hunk(&[(Removed, "unique needle"), (Added, "thread")])]),
        ] {
            assert!(survives_wait(before, &format!("added\n{before}"), &edit));
            for after in [
                "first\nunique needle suffix\nlast\n",
                "first\nlast\n",
                "unique needle\nfirst\nunique needle\nlast\n",
            ] {
                assert!(!survives_wait(before, after, &edit), "{after}");
            }
        }
    }

    #[test]
    fn an_ambiguous_missing_or_context_free_hunk_is_the_whole_file() {
        use HunkLine::*;
        for hunks in [
            vec![hunk(&[(Removed, "}"), (Added, "};")])],
            vec![hunk(&[(Removed, "    absent"), (Added, "x")])],
            vec![hunk(&[(Added, "fn appended() {}")])],
            vec![hunk(&[(Context, "use std::fmt;"), (Added, "use std::io;")])],
            vec![],
        ] {
            assert_eq!(rust(&Edit::Hunks(hunks.clone())), None, "{hunks:?}");
        }
    }

    #[test]
    fn an_unparsed_language_gets_line_ranges_with_a_margin_and_the_file_digest() {
        let text = (1..=20).map(|n| format!("line {n}\n")).collect::<String>();
        let want_digest = sha256::hex(&sha256::digest(text.as_bytes()));
        for (old, new, start_line, end_line) in [
            ("line 10\n", "ten\n", 7, 13),
            ("line 1\n", "one\n", 1, 4),
            ("line 20\n", "twenty\n", 17, 20),
        ] {
            let located = locate("notes.txt", text.as_bytes(), &replace(old, new)).unwrap();
            assert_eq!(located.digest, want_digest);
            assert_eq!(
                located.regions,
                [Region::Lines {
                    start_line,
                    end_line
                }]
            );
        }
    }

    #[test]
    fn a_symbol_digest_ignores_line_endings_and_trailing_whitespace_but_not_content() {
        let digest = |source: &str| match &locate(
            "src/lib.rs",
            source.as_bytes(),
            &replace("    2", "    3"),
        )
        .unwrap()
        .regions[0]
        {
            Region::Symbol { digest, .. } => digest.clone(),
            other => panic!("{other:?}"),
        };
        let plain = "fn beta() -> u32 {\n    2\n}\n";
        assert_eq!(
            digest(plain),
            digest("fn beta() -> u32 {  \r\n    2\r\n}\r\n")
        );
        assert_ne!(
            digest(plain),
            digest("fn beta() -> u32 {\n    2 \n    + 1\n}\n")
        );
        assert_eq!(
            digest(plain),
            digest("fn alpha() {}\n\nfn beta() -> u32 {\n    2\n}\n")
        );
    }
}
