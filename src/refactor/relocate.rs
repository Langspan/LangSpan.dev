//! `move` planned from text alone, like the rename: one definition cut
//! from its file and appended to a sibling file of the same language, with
//! each Rust path through the module it leaves rewritten to the one it
//! joins. No I/O, so every rule here is tested in-process.
//!
//! Only Rust and Go are moved. A Go package is its directory, so nothing
//! outside the two files changes. A Rust module is its file, so a site
//! written `net::name` (a call, or a `use` naming only it) becomes
//! `transfer::name`, and a bare site is left when its file imports it that
//! way. What a path rewrite cannot reach refuses `--apply`: a use left in
//! the file it leaves, a grouped or glob import, a use already in the file
//! it joins, and a name the definition uses that its file defines or
//! imports and the destination does not.

use super::plan::{
    FileChange, MAX_FILES, Mention, Plan, Why, behind, index_refusal, line_at, mention,
};
use crate::rewrite::word_matches;
use langspan_core::{GraphCoverage, SymbolRef};
use langspan_graph::{FileGraph, Language, Role, Site, SymbolKind, extract, name_sites};
use std::{collections::BTreeSet, ops::Range};

/// A move asked for: the definition's name, and the file it moves to.
pub struct Relocation<'a> {
    pub symbol: &'a str,
    pub destination: &'a str,
}

/// Why the move cannot be planned at all; it becomes `plan.refused`.
struct Refused(String);

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self(why)
    }
}

/// The definition found in its file, and where it goes.
struct Source<'a> {
    name: &'a str,
    language: Language,
    /// The file it leaves and the file it joins.
    paths: (&'a str, &'a str),
    /// Each file's name without its extension: a Rust module's name.
    stems: (&'a str, &'a str),
    /// The two files' content.
    texts: (&'a str, &'a str),
    kind: SymbolKind,
    /// The whole lines moved, with the comments and attributes above.
    span: Range<usize>,
}

/// The move across `files` (path, content or `None` when it could not be
/// read), given the index's definitions of the name and its coverage, and
/// the destination's content (`None`: not a readable regular file).
/// `truncated`: more files mention the name than were given.
pub(super) fn plan(
    relocation: &Relocation,
    (definitions, coverage): (&[SymbolRef], &GraphCoverage),
    files: &[(String, Option<String>)],
    destination: Option<&str>,
    truncated: bool,
) -> Plan {
    let name = relocation.symbol;
    let mut plan = Plan {
        from: name.into(),
        to: relocation.destination.into(),
        definition: definitions.first().map(|symbol| super::Place {
            path: symbol.path.clone(),
            line: symbol.line,
        }),
        ..Plan::default()
    };
    let refused = index_refusal(name, definitions, coverage)
        .or_else(|| truncated.then(|| format!("more than {MAX_FILES} files mention {name}")));
    if refused.is_some() {
        plan.refused = refused;
        return plan;
    }
    let mut changes = Vec::new();
    let planned = locate(relocation, definitions, files, destination)
        .and_then(|source| relocate(&source, files, &mut plan, &mut changes));
    if let Err(Refused(why)) = planned {
        plan.refused = Some(why);
        return plan;
    }
    changes.sort_by(|one, other| one.path.cmp(&other.path));
    plan.files = changes;
    plan.unresolved
        .sort_by(|one, other| one.path.cmp(&other.path).then(one.line.cmp(&other.line)));
    plan.refused = plan
        .unresolved
        .iter()
        .find(|m| m.why.blocks())
        .map(|m| format!("{}:{} mentions {name} {}", m.path, m.line, m.why.text()));
    plan
}

/// The one definition in its file, once the two files allow a move.
fn locate<'a>(
    relocation: &Relocation<'a>,
    definitions: &'a [SymbolRef],
    files: &'a [(String, Option<String>)],
    destination: Option<&'a str>,
) -> Result<Source<'a>, Refused> {
    let (name, to) = (relocation.symbol, relocation.destination);
    let (from, line) = definitions
        .first()
        .map_or(("", 0), |symbol| (symbol.path.as_str(), symbol.line));
    let language = match Language::for_path(from) {
        Some(language @ (Language::Rust | Language::Go)) => language,
        _ => return Err(format!("{from} is not Rust or Go, the languages a move rewrites").into()),
    };
    let ((dir, stem), (to_dir, to_stem)) = (split(from), split(to));
    if dir != to_dir || from == to || Language::for_path(to) != Some(language) {
        let extension = from.rsplit_once('.').map_or("", |(_, extension)| extension);
        return Err(
            format!("--to must name another .{extension} file in {from}'s directory").into(),
        );
    }
    let rust = language == Language::Rust;
    if rust
        && [stem, to_stem]
            .iter()
            .any(|s| ["mod", "lib", "main"].contains(s))
    {
        return Err(format!(
            "{from} or {to} is a mod.rs, lib.rs or main.rs, whose module is not named by the file"
        )
        .into());
    }
    let joined = destination.ok_or_else(|| {
        format!("{to} is not a regular UTF-8 file in the working tree; create it first, and declare its module in Rust")
    })?;
    let text = files
        .iter()
        .find(|(path, _)| path == from)
        .and_then(|(_, text)| text.as_deref())
        .ok_or_else(|| behind(name, definitions))?;
    let graph = parsed(language, text, from)?;
    let symbol = graph
        .symbols
        .iter()
        .find(|symbol| symbol.name == name && symbol.line == line)
        .ok_or_else(|| behind(name, definitions))?;
    if rust && symbol.kind == SymbolKind::Method {
        return Err(format!("{name} is a method, which moves with its type's impl").into());
    }
    let span = lines_of(text, symbol.bytes.clone())
        .ok_or_else(|| format!("{name} shares a line with other code in {from}"))?;
    let source = Source {
        name,
        language,
        paths: (from, to),
        stems: (stem, to_stem),
        texts: (text, joined),
        kind: symbol.kind,
        span,
    };
    needs(&source, &graph, &parsed(language, joined, to)?)?;
    Ok(source)
}

/// Refused when the moved text uses a name its file defines (in Rust,
/// where the module is the file) or imports, and the destination does not
/// import it the same way.
fn needs(source: &Source, graph: &FileGraph, joined: &FileGraph) -> Result<(), Refused> {
    let (name, (from, to)) = (source.name, source.paths);
    let moved = source.texts.0.get(source.span.clone()).unwrap_or_default();
    let used: BTreeSet<&str> = moved
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    if source.language == Language::Rust {
        let defined = graph.symbols.iter().find(|other| {
            other.kind != SymbolKind::Method
                && !source.span.contains(&other.bytes.start)
                && used.contains(other.name.as_str())
        });
        if let Some(other) = defined {
            return Err(format!(
                "{name} uses {}, which {from} defines; move it first",
                other.name
            )
            .into());
        }
    }
    for import in &graph.imports {
        let needed = brought(&import.name)
            .into_iter()
            .find(|word| used.contains(word));
        if let Some(word) = needed
            && !joined.imports.iter().any(|have| have.name == import.name)
        {
            return Err(format!(
                "{name} uses {word}, which {from} imports ({}) and {to} does not; add that import to {to} first",
                import.name
            )
            .into());
        }
    }
    Ok(())
}

/// The two files' changes, then every other file's.
fn relocate(
    source: &Source,
    files: &[(String, Option<String>)],
    plan: &mut Plan,
    changes: &mut Vec<FileChange>,
) -> Result<(), Refused> {
    let ((from, to), (text, joined)) = (source.paths, source.texts);
    let rust = source.language == Language::Rust;
    let span = source.span.clone();
    let moved = text.get(span.clone()).unwrap_or_default();
    let left = cut(text, span.clone());
    changes.push(change(from, text, left, (line_at(text, span.start), moved)));
    let old_sites =
        sites(source, from, text).map_err(|m| format!("{}: {}", m.path, m.why.text()))?;
    if rust {
        let stays = old_sites
            .iter()
            .filter(|site| !span.contains(&site.bytes.start));
        plan.unresolved
            .extend(stays.map(|site| mention(from, site.line, Why::LeftBehind)));
    }
    not_code(source.name, (from, text), &old_sites, plan);
    let mut after = joined.to_owned();
    if !after.is_empty() && !after.ends_with('\n') {
        after.push('\n');
    }
    if !after.is_empty() {
        after.push('\n');
    }
    let at = after.len();
    after.push_str(moved);
    if !after.ends_with('\n') {
        after.push('\n');
    }
    if rust {
        match sites(source, to, joined) {
            Ok(found) => plan.unresolved.extend(
                found
                    .iter()
                    .map(|site| mention(to, site.line, Why::InDestination)),
            ),
            Err(m) => plan.unresolved.push(m),
        }
    }
    let first = line_at(&after, at);
    changes.push(change(to, joined, after, (first, moved)));
    for (path, text) in files.iter().filter(|(path, _)| path != from && path != to) {
        other_file(source, (path, text.as_deref()), plan, changes);
    }
    Ok(())
}

/// `text` without the lines in `span`, and without one of the blank lines
/// that then meet.
fn cut(text: &str, span: Range<usize>) -> String {
    let mut cut = span;
    let above_blank = cut.start == 0 || text.get(..cut.start).is_some_and(|t| t.ends_with("\n\n"));
    let below = text.get(cut.end..).unwrap_or_default();
    if above_blank && below.starts_with('\n') {
        cut.end += 1;
    } else if above_blank && below.is_empty() && cut.start > 0 {
        cut.start -= 1;
    }
    format!(
        "{}{}",
        text.get(..cut.start).unwrap_or_default(),
        text.get(cut.end..).unwrap_or_default()
    )
}

fn sites(source: &Source, path: &str, text: &str) -> Result<Vec<Site>, Mention> {
    match name_sites(source.language, text.as_bytes(), source.name) {
        Some(found) if !found.partial => Ok(found.sites),
        _ => Err(mention(path, 1, Why::Unparsed)),
    }
}

/// Each mention of `name` in `text` that is not one of its `sites`.
fn not_code(name: &str, (path, text): (&str, &str), sites: &[Site], plan: &mut Plan) {
    for at in word_matches(text, name) {
        if !sites.iter().any(|site| site.bytes.start == at) {
            plan.unresolved
                .push(mention(path, line_at(text, at), Why::NotCode));
        }
    }
}

/// A file other than the two: its mentions listed, and in Rust its paths
/// through the module left rewritten.
fn other_file(
    source: &Source,
    (path, text): (&str, Option<&str>),
    plan: &mut Plan,
    changes: &mut Vec<FileChange>,
) {
    let language = Language::for_path(path);
    let Some(text) = text else {
        if language.is_some() {
            plan.unresolved.push(mention(path, 1, Why::Unparsed));
        }
        return;
    };
    if language != Some(source.language) {
        let why = if language.is_some() {
            Why::OtherLanguage
        } else {
            Why::NotIndexed
        };
        let mut found: Vec<Mention> = word_matches(text, source.name)
            .map(|at| mention(path, line_at(text, at), why))
            .collect();
        found.dedup();
        plan.unresolved.extend(found);
        return;
    }
    let found = match sites(source, path, text) {
        Ok(found) => found,
        Err(m) => {
            plan.unresolved.push(m);
            return;
        }
    };
    not_code(source.name, (path, text), &found, plan);
    if source.language == Language::Rust {
        rewrite_paths(source, (path, text), &found, plan, changes);
    }
}

/// A Rust file's sites written through the module left, rewritten to go
/// through the one joined; a site that is not, listed.
fn rewrite_paths(
    source: &Source,
    (path, text): (&str, &str),
    sites: &[Site],
    plan: &mut Plan,
    changes: &mut Vec<FileChange>,
) {
    let (stem, to_stem) = source.stems;
    let qualifier = |start: usize| {
        let before = text.get(..start)?.strip_suffix("::")?.strip_suffix(stem)?;
        let word = |c: char| c.is_alphanumeric() || c == '_';
        (!before.ends_with(word)).then_some(before.len()..before.len() + stem.len())
    };
    let (mut after, mut last, mut lines) = (String::with_capacity(text.len()), 0, Vec::new());
    let (mut imported, mut bare) = (false, Vec::new());
    for site in sites {
        if site.member && source.kind != SymbolKind::Method {
            plan.unresolved.push(mention(path, site.line, Why::Member));
        } else if let Some(module) = qualifier(site.bytes.start) {
            after.push_str(text.get(last..module.start).unwrap_or_default());
            after.push_str(to_stem);
            last = module.end;
            lines.push(site.line);
            imported |= site.role == Role::Import;
        } else if site.role == Role::Import {
            plan.unresolved
                .push(mention(path, site.line, Why::Unqualified));
        } else {
            bare.push(site.line);
        }
    }
    after.push_str(text.get(last..).unwrap_or_default());
    if !imported {
        plan.unresolved.extend(
            bare.into_iter()
                .map(|line| mention(path, line, Why::Unqualified)),
        );
    }
    lines.dedup();
    if !lines.is_empty() {
        changes.push(FileChange {
            path: path.into(),
            lines,
            before: text.into(),
            after,
        });
    }
}

fn parsed(language: Language, text: &str, path: &str) -> Result<FileGraph, Refused> {
    match extract(language, text.as_bytes()) {
        Ok(graph) if !graph.partial => Ok(graph),
        _ => Err(format!("{path} did not parse cleanly, so the move cannot be planned").into()),
    }
}

/// The directory and the file's name without its extension.
fn split(path: &str) -> (&str, &str) {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    (dir, file.split_once('.').map_or(file, |(stem, _)| stem))
}

/// The names an import brings into scope: the words after its last `::`,
/// `/` or `.`.
fn brought(import: &str) -> Vec<&str> {
    let tail = import.trim_matches('"');
    let tail = tail.rsplit("::").next().unwrap_or(tail);
    let tail = tail.rsplit('/').next().unwrap_or(tail);
    tail.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty() && *word != "as" && *word != "self")
        .collect()
}

/// The whole lines holding `bytes`, with the comments and attributes right
/// above them; `None` when other code shares those lines.
fn lines_of(text: &str, bytes: Range<usize>) -> Option<Range<usize>> {
    let mut start = text.get(..bytes.start)?.rfind('\n').map_or(0, |at| at + 1);
    let end = text
        .get(bytes.end..)?
        .find('\n')
        .map_or(text.len(), |at| bytes.end + at + 1);
    if !text.get(start..bytes.start)?.trim().is_empty()
        || !text.get(bytes.end..end)?.trim().is_empty()
    {
        return None;
    }
    while start > 0 {
        let above = text.get(..start - 1)?.rfind('\n').map_or(0, |at| at + 1);
        let line = text.get(above..start)?.trim_start();
        let attached = ["///", "//", "#[", "/*", "*"]
            .iter()
            .any(|p| line.starts_with(p));
        if !attached || line.starts_with("//!") {
            break;
        }
        start = above;
    }
    Some(start..end)
}

/// A file's change, its lines those `moved` starts at `first`.
fn change(path: &str, before: &str, after: String, (first, moved): (u32, &str)) -> FileChange {
    let count = u32::try_from(moved.lines().count()).unwrap_or(u32::MAX);
    FileChange {
        path: path.into(),
        lines: (first..first.saturating_add(count)).collect(),
        before: before.into(),
        after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refactor::unified_diff;

    fn symbol(path: &str, line: u32) -> SymbolRef {
        SymbolRef {
            path: path.into(),
            name: "upload".into(),
            kind: "function".into(),
            line,
            end_line: line,
            ..SymbolRef::default()
        }
    }

    fn complete() -> GraphCoverage {
        GraphCoverage {
            scanned: true,
            ..GraphCoverage::default()
        }
    }

    const MOVE: Relocation = Relocation {
        symbol: "upload",
        destination: "src/transfer.rs",
    };
    const NET: &str = "use std::fs;\n\npub fn size() -> u64 {\n    0\n}\n\n/// Send one file.\npub fn upload(path: &str) {\n    upload_more(path);\n}\n";
    const TRANSFER: &str = "pub fn download() {}\n";

    fn files(extra: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        [
            ("docs/usage.md", "Run upload to send a file.\n"),
            ("src/cli.rs", "use crate::net::upload;\nfn main() {\n    // upload it\n    upload(\"a\");\n    crate::net::upload(\"b\");\n}\n"),
            ("src/net.rs", NET),
        ]
        .iter()
        .chain(extra)
        .map(|(path, text)| ((*path).to_owned(), Some((*text).to_owned())))
        .collect()
    }

    fn moved(files: &[(String, Option<String>)], destination: Option<&str>) -> Plan {
        let defined = [symbol("src/net.rs", 8)];
        plan(&MOVE, (&defined, &complete()), files, destination, false)
    }

    #[test]
    fn the_definition_and_its_doc_move_and_each_path_through_its_module_is_rewritten() {
        let plan = moved(&files(&[]), Some(TRANSFER));
        assert_eq!(plan.refused, None);
        assert_eq!(
            unified_diff(&plan.files),
            "--- a/src/cli.rs\n+++ b/src/cli.rs\n@@ -1,1 +1,1 @@\n-use crate::net::upload;\n+use crate::transfer::upload;\n\
             @@ -5,1 +5,1 @@\n-    crate::net::upload(\"b\");\n+    crate::transfer::upload(\"b\");\n\
             --- a/src/net.rs\n+++ b/src/net.rs\n@@ -6,5 +5,0 @@\n-\n-/// Send one file.\n-pub fn upload(path: &str) {\n-    upload_more(path);\n-}\n\
             --- a/src/transfer.rs\n+++ b/src/transfer.rs\n@@ -1,0 +2,5 @@\n+\n+/// Send one file.\n+pub fn upload(path: &str) {\n+    upload_more(path);\n+}\n"
        );
        let left: Vec<(&str, u32, Why)> = plan
            .unresolved
            .iter()
            .map(|m| (m.path.as_str(), m.line, m.why))
            .collect();
        assert_eq!(
            left,
            [
                ("docs/usage.md", 1, Why::NotIndexed),
                ("src/cli.rs", 3, Why::NotCode)
            ]
        );
    }

    #[test]
    fn what_a_path_rewrite_cannot_reach_refuses_the_apply() {
        let refused = |extra: &[(&str, &str)], net: &str, destination: Option<&str>| {
            let mut all = files(extra);
            if let Some(entry) = all.iter_mut().find(|(path, _)| path == "src/net.rs") {
                entry.1 = Some(net.into());
            }
            moved(&all, destination).refused.unwrap_or_default()
        };
        let grouped = [(
            "src/a.rs",
            "use crate::net::{size, upload};\nfn f() { upload(\"x\"); }\n",
        )];
        assert!(
            refused(&grouped, NET, Some(TRANSFER))
                .starts_with("src/a.rs:1 mentions upload written without")
        );
        let glob = [(
            "src/a.rs",
            "use crate::net::*;\nfn f() { upload(\"x\"); }\n",
        )];
        assert!(
            refused(&glob, NET, Some(TRANSFER))
                .starts_with("src/a.rs:2 mentions upload written without")
        );
        let behind = format!("{NET}fn g() {{ upload(\"x\"); }}\n");
        assert!(refused(&[], &behind, Some(TRANSFER)).contains("in the file it leaves"));
        let joined = "use crate::net::upload;\n";
        assert!(
            refused(&[], NET, Some(joined))
                .starts_with("src/transfer.rs:1 mentions upload already")
        );
        assert!(refused(&[], NET, None).contains("not a regular UTF-8 file"));
        let defines = NET.replace("upload_more(path)", "size()");
        assert!(
            refused(&[], &defines, Some(TRANSFER)).contains("uses size, which src/net.rs defines")
        );
        let imports = NET.replace("upload_more(path)", "fs::read(path)");
        assert!(
            refused(&[], &imports, Some(TRANSFER))
                .contains("uses fs, which src/net.rs imports (std::fs)")
        );
        let imported = format!("use std::fs;\n{TRANSFER}");
        assert_eq!(refused(&[], &imports, Some(&imported)), "");
        let other_dir = Relocation {
            destination: "src/io/transfer.rs",
            ..MOVE
        };
        let defined = [symbol("src/net.rs", 8)];
        let plan = plan(
            &other_dir,
            (&defined, &complete()),
            &files(&[]),
            Some(TRANSFER),
            false,
        );
        assert!(
            plan.refused
                .unwrap_or_default()
                .contains("another .rs file in src/net.rs's directory")
        );
        let moved_on = [symbol("src/net.rs", 3)];
        let plan = super::plan(
            &MOVE,
            (&moved_on, &complete()),
            &files(&[]),
            Some(TRANSFER),
            false,
        );
        assert!(plan.refused.unwrap_or_default().contains("index is behind"));
    }

    #[test]
    fn a_go_function_moves_within_its_package_and_no_caller_changes() {
        let go = Relocation {
            symbol: "Upload",
            destination: "net/transfer.go",
        };
        let net = "package net\n\nimport \"fmt\"\n\n// Upload sends one file.\nfunc Upload(path string) {\n\tfmt.Println(path)\n}\n";
        let transfer = "package net\n\nimport \"fmt\"\n";
        let caller = "package main\n\nfunc main() { net.Upload(\"a\") }\n";
        let all: Vec<(String, Option<String>)> = [("cmd/main.go", caller), ("net/net.go", net)]
            .map(|(path, text)| (path.to_owned(), Some(text.to_owned())))
            .to_vec();
        let defined = [SymbolRef {
            name: "Upload".into(),
            ..symbol("net/net.go", 6)
        }];
        let planned = plan(&go, (&defined, &complete()), &all, Some(transfer), false);
        assert_eq!(planned.refused, None);
        let paths: Vec<&str> = planned
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["net/net.go", "net/transfer.go"]);
        assert_eq!(
            planned.files[1].after,
            "package net\n\nimport \"fmt\"\n\n// Upload sends one file.\nfunc Upload(path string) {\n\tfmt.Println(path)\n}\n"
        );
        let without = plan(
            &go,
            (&defined, &complete()),
            &all,
            Some("package net\n"),
            false,
        );
        assert!(
            without
                .refused
                .unwrap_or_default()
                .contains("uses fmt, which net/net.go imports")
        );
    }
}
