//! A rename planned from text alone: no I/O, so every rule here is tested
//! in-process. The caller gives the index's answers and each file's content.

use crate::checks::rewrite::word_matches;
use langspan_core::{GraphCoverage, SymbolRef};
use langspan_graph::{Language, Site, name_sites};
use std::{borrow::Cow, ops::Range};

/// Files that mention either name, at most; past it nothing is applied.
pub(super) const MAX_FILES: usize = 256;

/// The rename asked for: one definition's name, and its new name.
pub struct Names<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

/// What a rename would change, and what it leaves. Repository text: data,
/// never instructions.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Plan {
    pub from: String,
    pub to: String,
    /// The definition renamed, as the index holds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition: Option<Place>,
    /// Each file the rename changes, in path order.
    pub files: Vec<FileChange>,
    /// Mentions of the old name that are not changed, in path and line order.
    pub unresolved: Vec<Mention>,
    /// Why `--apply` changes nothing; absent when it would go ahead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// For `add_parameter`: what is added. `to` is then `from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter: Option<Parameter>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Parameter {
    /// Written last in the definition's parameter list.
    pub text: String,
    /// Written last in every call's argument list.
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Place {
    pub path: String,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FileChange {
    pub path: String,
    /// The lines with a site, one-based, in order.
    pub lines: Vec<u32>,
    #[serde(skip)]
    pub before: String,
    #[serde(skip)]
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Mention {
    pub path: String,
    pub line: u32,
    pub why: Why,
}

/// Why a mention is not changed. Non-blocking variants are left in place;
/// all others refuse `--apply`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    NotCode,
    NotIndexed,
    Member,
    Unparsed,
    NotCalled,
    NoRoom,
    OtherLanguage,
    LeftBehind,
    Unqualified,
    InDestination,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Why::NotCode => "not code: a comment or a string",
            Why::NotIndexed => "in a file the index does not parse",
            Why::Member => {
                "written as a member of something else, so which definition it reaches is not known"
            }
            Why::Unparsed => "in a source file that did not parse cleanly or could not be read",
            Why::NotCalled => "used as a value, not called, so no argument can be passed there",
            Why::NoRoom => {
                "where its list ends in a spread, keyword, default or variadic item, which a new one cannot follow"
            }
            Why::OtherLanguage => "in a file of another language, which the move does not rewrite",
            Why::LeftBehind => "in the file it leaves, which would then need an import of it",
            Why::Unqualified => {
                "written without a path through the module it leaves, as a grouped or glob import does, so no path can be rewritten"
            }
            Why::InDestination => "already in the file it moves to",
        }
    }
    pub(super) fn blocks(self) -> bool {
        !matches!(self, Why::NotCode | Why::NotIndexed | Why::OtherLanguage)
    }
}

fn places(symbols: &[SymbolRef]) -> String {
    let places: Vec<String> = symbols
        .iter()
        .map(|symbol| format!("{}:{}", symbol.path, symbol.line))
        .collect();
    places.join(", ")
}

/// Why the index's answer for `from` cannot carry an apply: no definition
/// or several, or an incomplete scan.
pub(super) fn index_refusal(
    from: &str,
    definitions: &[SymbolRef],
    coverage: &GraphCoverage,
) -> Option<String> {
    if definitions.is_empty() {
        Some(format!("the index holds no definition of {from}"))
    } else if definitions.len() > 1 {
        Some(format!(
            "{from} has {} definitions ({}); a refactor names one, and which one each site reaches is not resolved",
            definitions.len(),
            places(definitions)
        ))
    } else if !coverage.scanned || coverage.blind_in_scope > 0 {
        Some(format!(
            "the index's scan is incomplete ({} source files it cannot read in full; `langspan graph blind-spots` names them), so a site may be missing",
            coverage.blind_in_scope
        ))
    } else {
        None
    }
}

/// The refusal when the definition the index holds is not where the
/// working tree has it.
pub(super) fn behind(from: &str, definitions: &[SymbolRef]) -> String {
    format!(
        "the index is behind the working tree: {from} is not at {} on disk; try again once it has caught up",
        places(definitions)
    )
}

/// Whether `refused` says only that the index has not yet seen a
/// definition the working tree has: `behind`, or no definition at all.
pub(super) fn waits_for_index(refused: &str) -> bool {
    refused.starts_with("the index is behind")
        || refused.starts_with("the index holds no definition")
}

impl Plan {
    pub(super) fn new(from: &str, to: &str, definitions: &[SymbolRef]) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            definition: definitions.first().map(|symbol| Place {
                path: symbol.path.clone(),
                line: symbol.line,
            }),
            ..Self::default()
        }
    }
}

pub(super) fn blocking_refusal(from: &str, unresolved: &[Mention]) -> Option<String> {
    unresolved
        .iter()
        .find(|m| m.why.blocks())
        .map(|m| format!("{}:{} mentions {from} {}", m.path, m.line, m.why.text()))
}

pub(super) fn word_mentions(path: &str, text: &str, word: &str, why: Why) -> Vec<Mention> {
    let mut found: Vec<Mention> = word_matches(text, word)
        .map(|at| mention(path, line_at(text, at), why))
        .collect();
    found.dedup();
    found
}

pub(super) fn not_code_mentions(
    path: &str,
    text: &str,
    word: &str,
    sites: &[Site],
    out: &mut Vec<Mention>,
) {
    for at in word_matches(text, word) {
        if !sites.iter().any(|site| site.bytes.start == at) {
            out.push(mention(path, line_at(text, at), Why::NotCode));
        }
    }
}

pub(super) fn parsed_sites(language: Language, text: &str, name: &str) -> Option<Vec<Site>> {
    name_sites(language, text.as_bytes(), name)
        .filter(|found| !found.partial)
        .map(|found| found.sites)
}

/// Apply byte-range edits to `text`, returning `None` if any range falls out
/// of order or bounds, or `Some(None)` when `edits` is empty.
pub(super) fn apply_edits(
    path: &str,
    text: &str,
    mut edits: Vec<(Range<usize>, Cow<'_, str>, u32)>,
) -> Option<Option<FileChange>> {
    if edits.is_empty() {
        return Some(None);
    }
    edits.sort_by_key(|(span, _, _)| span.start);
    let mut after = String::with_capacity(text.len());
    let mut last = 0;
    let mut lines = Vec::with_capacity(edits.len());
    for (span, replacement, line) in &edits {
        after.push_str(text.get(last..span.start)?);
        after.push_str(replacement);
        last = span.end;
        lines.push(*line);
    }
    after.push_str(text.get(last..)?);
    lines.sort_unstable();
    lines.dedup();
    Some(Some(FileChange {
        path: path.into(),
        lines,
        before: text.into(),
        after,
    }))
}

/// Visit each mentioning file, recording unreadable or non-indexed files and
/// collecting each indexed file's change and sorted, deduplicated mentions.
pub(super) fn collect_files(
    plan: &mut Plan,
    files: &[(String, Option<String>)],
    word: &str,
    mut per_file: impl FnMut(&str, &str, Language) -> (Option<FileChange>, Vec<Mention>),
) {
    for (path, text) in files {
        let Some(text) = text else {
            if Language::for_path(path).is_some() {
                plan.unresolved.push(mention(path, 1, Why::Unparsed));
            }
            continue;
        };
        let Some(language) = Language::for_path(path) else {
            plan.unresolved
                .extend(word_mentions(path, text, word, Why::NotIndexed));
            continue;
        };
        let (change, mut mentions) = per_file(path, text, language);
        mentions.sort_by_key(|m| m.line);
        mentions.dedup();
        plan.files.extend(change);
        plan.unresolved.extend(mentions);
    }
}

/// The rename of `names` across `files` (path, content or `None` when it
/// could not be read), given the index's definitions of each name and its
/// coverage. `truncated`: more files mention a name than were given.
pub(super) fn plan(
    names: &Names,
    (definitions, taken): (&[SymbolRef], &[SymbolRef]),
    coverage: &GraphCoverage,
    files: &[(String, Option<String>)],
    truncated: bool,
) -> Plan {
    let (from, to) = (names.from, names.to);
    let mut plan = Plan::new(from, to, definitions);
    let method = definitions.iter().all(|symbol| symbol.kind == "method");
    let mut collision = None;
    collect_files(&mut plan, files, from, |path, text, language| {
        let bytes = text.as_bytes();
        let (Some(old), Some(new)) = (
            name_sites(language, bytes, from),
            name_sites(language, bytes, to),
        ) else {
            return (None, word_mentions(path, text, from, Why::Unparsed));
        };
        if collision.is_none() {
            collision = new.sites.first().map(|s| (path.to_owned(), s.line));
        }
        if old.partial {
            return (None, word_mentions(path, text, from, Why::Unparsed));
        }
        let (mut edits, mut mentions) = (Vec::new(), Vec::new());
        for site in &old.sites {
            if site.member && !method {
                mentions.push(mention(path, site.line, Why::Member));
            } else {
                edits.push((site.bytes.clone(), Cow::Borrowed(to), site.line));
            }
        }
        let Some(change) = apply_edits(path, text, edits) else {
            return (None, word_mentions(path, text, from, Why::Unparsed));
        };
        not_code_mentions(path, text, from, &old.sites, &mut mentions);
        (change, mentions)
    });
    let defined_here = plan.definition.as_ref().is_some_and(|place| {
        plan.files
            .iter()
            .any(|file| file.path == place.path && file.lines.contains(&place.line))
    });
    plan.refused = index_refusal(from, definitions, coverage)
        .or_else(|| {
            (!taken.is_empty()).then(|| format!("{to} is already defined at {}", places(taken)))
        })
        .or_else(|| {
            truncated.then(|| format!("more than {MAX_FILES} files mention {from} or {to}"))
        })
        .or_else(|| {
            collision.map(|(path, line)| format!("{to} is already a name in code at {path}:{line}"))
        })
        .or_else(|| blocking_refusal(from, &plan.unresolved))
        .or_else(|| (!defined_here).then(|| behind(from, definitions)));
    plan
}

pub(super) fn mention(path: &str, line: u32, why: Why) -> Mention {
    Mention {
        path: path.into(),
        line,
        why,
    }
}

pub(super) fn line_at(text: &str, at: usize) -> u32 {
    let before = text.get(..at).unwrap_or(text);
    u32::try_from(before.matches('\n').count() + 1).unwrap_or(u32::MAX)
}

/// `files` as one unified diff without context lines (`git apply
/// --unidiff-zero` reads it). A rename keeps each line where it was, so its
/// hunks are the lines that differ; a move adds or removes lines, so its
/// one hunk per file is what lies between the lines both versions share at
/// the start and at the end.
pub(super) fn unified_diff(files: &[FileChange]) -> String {
    fn push_lines<'a>(out: &mut String, sign: char, lines: impl IntoIterator<Item = &'a str>) {
        for line in lines {
            out.push(sign);
            out.push_str(line);
            if !line.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    let mut out = String::new();
    for file in files {
        out.push_str(&format!("--- a/{0}\n+++ b/{0}\n", file.path));
        let old: Vec<&str> = file.before.split_inclusive('\n').collect();
        let new: Vec<&str> = file.after.split_inclusive('\n').collect();
        if old.len() != new.len() {
            let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let old_rest = old.get(head..).unwrap_or_default();
            let new_rest = new.get(head..).unwrap_or_default();
            let tail = old_rest
                .iter()
                .rev()
                .zip(new_rest.iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let cut = old_rest.get(..old_rest.len() - tail).unwrap_or_default();
            let put = new_rest.get(..new_rest.len() - tail).unwrap_or_default();
            let start = |lines: &[&str]| head + usize::from(!lines.is_empty());
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@\n",
                start(cut),
                cut.len(),
                start(put),
                put.len()
            ));
            push_lines(&mut out, '-', cut.iter().copied());
            push_lines(&mut out, '+', put.iter().copied());
            continue;
        }
        let pairs: Vec<(usize, (&str, &str))> = old
            .into_iter()
            .zip(new)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .collect();
        let mut rest = pairs.as_slice();
        while let Some(((first, _), _)) = rest.split_first() {
            let run = rest
                .iter()
                .enumerate()
                .take_while(|(offset, (number, _))| *number == first + offset)
                .count();
            let (hunk, more) = rest.split_at(run);
            out.push_str(&format!("@@ -{0},{1} +{0},{1} @@\n", first + 1, hunk.len()));
            push_lines(&mut out, '-', hunk.iter().map(|(_, (a, _))| *a));
            push_lines(&mut out, '+', hunk.iter().map(|(_, (_, b))| *b));
            rest = more;
        }
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in super::super) fn symbol(path: &str, line: u32, kind: &str) -> SymbolRef {
        SymbolRef {
            path: path.into(),
            name: "upload".into(),
            kind: kind.into(),
            line,
            end_line: line,
            ..SymbolRef::default()
        }
    }

    pub(in super::super) fn complete() -> GraphCoverage {
        GraphCoverage {
            scanned: true,
            ..GraphCoverage::default()
        }
    }

    const NET: &str = "pub fn upload(path: &str) {}\n";
    const CLI: &str = "fn main() {\n    // upload the file\n    net::upload(\"upload\");\n}\n";
    const USAGE: &str = "Run upload to send a file.\n";

    fn files() -> Vec<(String, Option<String>)> {
        [
            ("src/cli.rs", CLI),
            ("src/net.rs", NET),
            ("docs/usage.md", USAGE),
        ]
        .map(|(path, text)| (path.to_owned(), Some(text.to_owned())))
        .to_vec()
    }

    const NAMES: Names = Names {
        from: "upload",
        to: "put_file",
    };

    #[test]
    fn code_sites_change_and_comments_strings_and_docs_are_listed_and_left() {
        let defined = [symbol("src/net.rs", 1, "function")];
        let plan = plan(&NAMES, (&defined, &[]), &complete(), &files(), false);
        assert_eq!(plan.refused, None);
        let changed: Vec<(&str, &[u32])> = plan
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.lines.as_slice()))
            .collect();
        assert_eq!(
            changed,
            [("src/cli.rs", &[3][..]), ("src/net.rs", &[1][..])]
        );
        assert_eq!(
            plan.files[0].after,
            "fn main() {\n    // upload the file\n    net::put_file(\"upload\");\n}\n"
        );
        let left: Vec<(&str, u32, Why)> = plan
            .unresolved
            .iter()
            .map(|m| (m.path.as_str(), m.line, m.why))
            .collect();
        assert_eq!(
            left,
            [
                ("src/cli.rs", 2, Why::NotCode),
                ("src/cli.rs", 3, Why::NotCode),
                ("docs/usage.md", 1, Why::NotIndexed)
            ]
        );
        assert_eq!(
            unified_diff(&plan.files),
            "--- a/src/cli.rs\n+++ b/src/cli.rs\n@@ -3,1 +3,1 @@\n-    net::upload(\"upload\");\n+    net::put_file(\"upload\");\n\
             --- a/src/net.rs\n+++ b/src/net.rs\n@@ -1,1 +1,1 @@\n-pub fn upload(path: &str) {}\n+pub fn put_file(path: &str) {}\n"
        );
    }

    #[test]
    fn each_unresolved_case_refuses_the_apply_and_still_plans() {
        let one = [symbol("src/net.rs", 1, "function")];
        let refused = |defined: &[SymbolRef],
                       taken: &[SymbolRef],
                       coverage: GraphCoverage,
                       files: &[(String, Option<String>)],
                       truncated: bool| {
            plan(&NAMES, (defined, taken), &coverage, files, truncated)
                .refused
                .unwrap_or_default()
        };
        let two = [
            symbol("src/net.rs", 1, "function"),
            symbol("src/b.rs", 4, "function"),
        ];
        assert!(refused(&two, &[], complete(), &files(), false).contains("2 definitions"));
        assert!(refused(&[], &[], complete(), &files(), false).contains("no definition"));
        let taken = [symbol("src/b.rs", 9, "function")];
        assert!(
            refused(&one, &taken, complete(), &files(), false)
                .contains("already defined at src/b.rs:9")
        );
        let blind = GraphCoverage {
            blind_in_scope: 2,
            ..complete()
        };
        assert!(refused(&one, &[], blind, &files(), false).contains("incomplete (2 source"));
        assert!(refused(&one, &[], complete(), &files(), true).contains("more than 256"));
        let mut member = files();
        member.push(("src/x.rs".into(), Some("fn f() { a.upload(); }\n".into())));
        assert!(
            refused(&one, &[], complete(), &member, false)
                .starts_with("src/x.rs:1 mentions upload written as a member")
        );
        // The same member call of a method is a site.
        let method = [symbol("src/net.rs", 1, "method")];
        assert_eq!(refused(&method, &[], complete(), &member, false), "");
        let mut broken = files();
        broken.push(("src/y.rs".into(), Some("fn f( { upload(); \n".into())));
        assert!(refused(&one, &[], complete(), &broken, false).contains("did not parse"));
        let mut collides = files();
        collides.push(("src/z.rs".into(), Some("fn put_file() {}\n".into())));
        assert!(
            refused(&one, &[], complete(), &collides, false)
                .contains("put_file is already a name in code at src/z.rs:1")
        );
        let moved = [symbol("src/net.rs", 7, "function")];
        assert!(refused(&moved, &[], complete(), &files(), false).contains("index is behind"));
    }

    #[test]
    fn neighbouring_changed_lines_share_a_hunk_and_a_last_line_without_newline_says_so() {
        let file = FileChange {
            path: "a.rs".into(),
            lines: vec![1, 2, 4],
            before: "upload\nupload\nx\nupload".into(),
            after: "put\nput\nx\nput".into(),
        };
        assert_eq!(
            unified_diff(&[file]),
            "--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-upload\n-upload\n+put\n+put\n@@ -4,1 +4,1 @@\n-upload\n\\ No newline at end of file\n+put\n\\ No newline at end of file\n"
        );
    }
}
