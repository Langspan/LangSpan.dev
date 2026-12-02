//! Definition findings for a combined check ([ADR 0020], row D9): what
//! cleanly combined branches changed about the same exported definitions.
//! Each branch's changed files are read from Git's object database and indexed
//! in memory against its merge-base with the target. Findings are advisory
//! name matches and never change a check's result.
//!
//! [ADR 0020]: ../docs/adr/0020-source-graph-depth-after-launch.md

use crate::git;
use langspan_core::{
    Arity, MAX_ARITY, MAX_SYMBOL_FINDING_TEXT, MAX_SYMBOL_FINDINGS, MAX_SYMBOL_FINDINGS_NOTE,
    SymbolFinding, SymbolFindingKind, SymbolFindings,
};
use langspan_graph::{Change, FileGraph, Language, MAX_SOURCE_BYTES, Symbol, SymbolKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

/// Time indexing may take before findings are skipped.
const BUDGET: Duration = Duration::from_secs(10);
/// Changed files inspected per branch before counting the rest as skipped.
const MAX_FILES: usize = 1000;
/// Serialized findings cap: half a protocol frame.
const FINDINGS_BYTES: usize = crate::protocol::MAX_FRAME_BYTES / 2;

const OVER_BUDGET: &str = "indexing the changed files took longer than its time limit";
const COMPARE_OVER_BUDGET: &str = "comparing the branches' definitions reached its time limit: there may be more findings than these";

/// The indexing budget, or a shorter test-only override.
pub(crate) fn budget() -> Duration {
    std::env::var("LANGSPAN_TEST_SYMBOL_BUDGET_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(BUDGET)
}

/// A function's parameter counts from its signature, within `MAX_ARITY` ([ADR 0029]).
///
/// [ADR 0029]: ../docs/adr/0029-break-alerts-at-write-time.md
pub(crate) fn arity(language: Language, signature: &str) -> Option<Arity> {
    let arity = langspan_graph::arity(language, signature)?;
    Some(Arity {
        min: arity.min,
        max: arity.max,
        receiver: arity.receiver,
    })
    .filter(|a| a.min <= MAX_ARITY && a.max.is_none_or(|max| max <= MAX_ARITY))
}

/// One exported definition a branch changed or removed.
#[derive(Debug, Clone)]
struct Definition {
    path: String,
    language: Language,
    name: String,
    kind: SymbolKind,
    line: u32,
    before: String,
    after: Option<String>,
    renamed_to: Option<String>,
}

/// A name on a line the branch added.
#[derive(Debug, Clone)]
struct Use {
    path: String,
    language: Language,
    name: String,
    line: u32,
    /// For a call: `(arg_count, has_receiver)`.
    call: Option<(u32, bool)>,
}

/// What one branch changed against its merge-base with the target.
#[derive(Debug, Default)]
struct Branch {
    name: String,
    changed: Vec<Definition>,
    uses: Vec<Use>,
    /// Definitions the branch added or renamed something to, keyed by language family.
    added: BTreeSet<(Language, String)>,
}

/// TypeScript/TSX and C/CHeader share call namespaces.
fn family(language: Language) -> Language {
    match language {
        Language::Tsx => Language::TypeScript,
        Language::CHeader => Language::C,
        other => other,
    }
}

/// Repository text for a finding: redacted, single-line, at most `limit` bytes.
fn clean(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for c in crate::text::redact::redact(text).chars() {
        let c = if c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > limit {
            break;
        }
        out.push(c);
    }
    out
}

/// Compare definitions across `branches` combining onto `target`. Never fails:
/// a Git error or timeout returns empty findings with an explanatory note.
pub(crate) fn findings(
    root: &Path,
    target: &str,
    branches: &[(String, String)],
    budget: Duration,
) -> SymbolFindings {
    let deadline = Instant::now() + budget;
    let mut counts = (0_u32, 0_u32);
    let read = branches
        .iter()
        .map(|(name, commit)| branch(root, target, name, commit, deadline, &mut counts))
        .collect::<Result<Vec<_>, _>>();
    let (files_indexed, files_skipped) = counts;
    let skipped = |why: String| SymbolFindings {
        findings: Vec::new(),
        more: 0,
        files_indexed,
        files_skipped,
        note: Some(clean(
            &format!("definition findings were skipped: {why}; the check ran as without them"),
            MAX_SYMBOL_FINDINGS_NOTE,
        )),
    };
    let branches = match read {
        Ok(branches) => branches,
        Err(error) => return skipped(error),
    };
    if Instant::now() >= deadline {
        return skipped(OVER_BUDGET.into());
    }
    let (findings, more, cut) = compare(&branches, deadline);
    SymbolFindings {
        findings,
        more,
        files_indexed,
        files_skipped,
        note: cut.then(|| COMPARE_OVER_BUDGET.into()),
    }
}

/// Index what `commit` changed since its merge-base with `target`.
fn branch(
    root: &Path,
    target: &str,
    name: &str,
    commit: &str,
    deadline: Instant,
    (indexed, skipped): &mut (u32, u32),
) -> Result<Branch, String> {
    let mut branch = Branch {
        name: name.to_owned(),
        ..Branch::default()
    };
    let base = text(root, &["merge-base", target, commit], deadline)?;
    let listing = git::output(
        root,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-status",
            &base,
            commit,
        ],
        deadline,
        1024 * 1024,
    )?;
    let mut fields = listing.split(|byte| *byte == 0).filter(|f| !f.is_empty());
    let mut seen = 0;
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        let Some(language) = Language::for_path(path) else {
            continue;
        };
        seen += 1;
        if seen > MAX_FILES {
            *skipped += 1;
            continue;
        }
        if Instant::now() >= deadline {
            return Err(OVER_BUDGET.into());
        }
        let status = status.first().copied();
        let read = |empty, rev| {
            if empty {
                Ok(Some(Vec::new()))
            } else {
                blob(root, rev, path, deadline)
            }
        };
        let (Some(before), Some(after)) = (
            read(status == Some(b'A'), &base)?,
            read(status == Some(b'D'), commit)?,
        ) else {
            *skipped += 1;
            continue;
        };
        let added = (status != Some(b'A'))
            .then(|| added_lines(root, &base, commit, path, deadline))
            .transpose()?;
        index(&mut branch, path, language, &before, &after, added.as_ref())?;
        *indexed += 1;
    }
    Ok(branch)
}

fn text(root: &Path, args: &[&str], deadline: Instant) -> Result<String, String> {
    let bytes = git::output(root, args, deadline, 64 * 1024)?;
    let text = String::from_utf8(bytes).map_err(|_| "Git output is not UTF-8")?;
    Ok(text.trim().to_owned())
}

/// Blob at `commit:path`, or `None` if binary or larger than `MAX_SOURCE_BYTES`.
fn blob(
    root: &Path,
    commit: &str,
    path: &str,
    deadline: Instant,
) -> Result<Option<Vec<u8>>, String> {
    let object = format!("{commit}:{path}");
    let size: usize = text(root, &["cat-file", "-s", &object], deadline)?
        .parse()
        .map_err(|_| "Git did not report a file's size")?;
    if size > MAX_SOURCE_BYTES {
        return Ok(None);
    }
    let bytes = git::output(
        root,
        &["cat-file", "blob", &object],
        deadline,
        MAX_SOURCE_BYTES,
    )?;
    Ok((!bytes.contains(&0)).then_some(bytes))
}

/// Line numbers in `path` at `commit` added since `base`, parsed from `-U0` diff headers.
fn added_lines(
    root: &Path,
    base: &str,
    commit: &str,
    path: &str,
    deadline: Instant,
) -> Result<BTreeSet<u32>, String> {
    let output = git::output(
        root,
        &[
            "--literal-pathspecs",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "-U0",
            base,
            commit,
            "--",
            path,
        ],
        deadline,
        4 * MAX_SOURCE_BYTES,
    )?;
    let mut lines = BTreeSet::new();
    for line in String::from_utf8_lossy(&output).lines() {
        let Some(new) = line
            .strip_prefix("@@ -")
            .and_then(|h| h.split(' ').nth(1))
            .and_then(|n| n.strip_prefix('+'))
        else {
            continue;
        };
        let (start, count) = new.split_once(',').unwrap_or((new, "1"));
        let (Ok(start), Ok(count)) = (start.parse::<u32>(), count.parse::<u32>()) else {
            return Err("Git's diff of a changed file was not readable".into());
        };
        lines.extend(start..start.saturating_add(count));
    }
    Ok(lines)
}

/// Add one file's definition changes and new uses to `branch` (`added == None` means all lines).
fn index(
    branch: &mut Branch,
    path: &str,
    language: Language,
    before: &[u8],
    after: &[u8],
    added: Option<&BTreeSet<u32>>,
) -> Result<(), String> {
    let graph = |source: &[u8]| -> Result<FileGraph, String> {
        let mut graph = langspan_graph::extract(language, source)?;
        langspan_graph::digest_blocks(&mut graph, source, |block| {
            crate::sha256::hex(&crate::sha256::digest(block))
        });
        Ok(graph)
    };
    let (old, new) = (graph(before)?, graph(after)?);
    fn find_sym<'a>(graph: &'a FileGraph, name: &str, kind: SymbolKind) -> Option<&'a Symbol> {
        graph
            .symbols
            .iter()
            .find(|s| s.exported && s.name == name && s.kind == kind)
    }
    // A partial parse is not trusted to report changes, but any new or modified
    // exported symbol still marks the name as the branch's own.
    let changes = if old.partial || new.partial {
        for sym in new.symbols.iter().filter(|s| s.exported) {
            let kept = old.symbols.iter().any(|was| {
                was.exported
                    && was.name == sym.name
                    && was.kind == sym.kind
                    && langspan_graph::same_signature(&was.signature, &sym.signature)
            });
            if !kept {
                branch.added.insert((family(language), sym.name.clone()));
            }
        }
        Vec::new()
    } else {
        langspan_graph::diff(&old, &new)
    };
    for change in changes {
        let (line, before, after, renamed_to) = match change.change {
            Change::SignatureChanged { before, after } => (
                find_sym(&new, &change.name, change.kind).map_or(1, |s| s.line),
                before,
                Some(after),
                None,
            ),
            Change::Removed => {
                let sym = find_sym(&old, &change.name, change.kind);
                (
                    sym.map_or(1, |s| s.line),
                    sym.map(|s| s.signature.clone()).unwrap_or_default(),
                    None,
                    None,
                )
            }
            Change::Renamed { to, before, .. } => {
                branch.added.insert((family(language), to.clone()));
                (
                    find_sym(&old, &change.name, change.kind).map_or(1, |s| s.line),
                    before,
                    None,
                    Some(to),
                )
            }
            Change::Added => {
                branch.added.insert((family(language), change.name));
                continue;
            }
            // Multiple definitions share the name: calls are ambiguous from text alone.
            Change::DefinitionsAdded { .. } | Change::DefinitionsRemoved { .. } => continue,
        };
        branch.changed.push(Definition {
            path: path.to_owned(),
            language,
            name: change.name,
            kind: change.kind,
            line,
            before,
            after,
            renamed_to,
        });
    }
    let new_line = |line: u32| added.is_none_or(|lines| lines.contains(&line));
    let calls = langspan_graph::calls(language, after)?;
    branch.uses.extend(calls.into_iter().filter_map(|call| {
        let written = (call.lines.0..=call.lines.1).any(new_line);
        let args = call.args.filter(|&n| n <= MAX_ARITY)?;
        written.then(|| Use {
            path: path.to_owned(),
            language,
            name: call.name,
            line: call.line,
            call: Some((args, call.member)),
        })
    }));
    branch.uses.extend(
        new.references
            .into_iter()
            .filter(|r| new_line(r.line))
            .map(|r| Use {
                path: path.to_owned(),
                language,
                name: r.name,
                line: r.line,
                call: None,
            }),
    );
    Ok(())
}

/// Keep a finding under `MAX_SYMBOL_FINDINGS`, counting any overflow lazily.
fn keep(all: &mut Vec<SymbolFinding>, more: &mut u32, finding: impl FnOnce() -> SymbolFinding) {
    if all.len() < MAX_SYMBOL_FINDINGS {
        all.push(finding());
    } else {
        *more = more.saturating_add(1);
    }
}

/// Compare every pair of branches up to `MAX_SYMBOL_FINDINGS`, `FINDINGS_BYTES`, and `deadline`.
fn compare(branches: &[Branch], deadline: Instant) -> (Vec<SymbolFinding>, u32, bool) {
    let mut all = Vec::new();
    let mut more = 0_u32;
    let mut seen = BTreeSet::new();
    let uses_of: Vec<BTreeMap<&str, Vec<&Use>>> = branches
        .iter()
        .map(|branch| {
            let mut by_name = BTreeMap::<&str, Vec<&Use>>::new();
            for used in &branch.uses {
                by_name.entry(&used.name).or_default().push(used);
            }
            by_name
        })
        .collect();
    let clean_text = |s: &str| clean(s, MAX_SYMBOL_FINDING_TEXT);
    let finding =
        |kind, a: &Branch, d: &Definition, b: &Branch, path: &str, line: u32| SymbolFinding {
            finding: kind,
            name: clean_text(&d.name),
            branch: clean_text(&a.name),
            path: clean_text(&d.path),
            line: d.line.max(1),
            before: clean_text(&d.before),
            after: d.after.as_deref().map(clean_text),
            renamed_to: d.renamed_to.as_deref().map(clean_text),
            other_branch: clean_text(&b.name),
            other_path: clean_text(path),
            other_line: line.max(1),
            other_after: None,
            args: None,
            takes: None,
        };
    let mut cut = false;
    'pairs: for (i, a) in branches.iter().enumerate() {
        for (j, (b, b_uses)) in branches.iter().zip(&uses_of).enumerate() {
            if i == j {
                continue;
            }
            let touches = |d: &Definition| {
                let fam = family(d.language);
                b.added.contains(&(fam, d.name.clone()))
                    || b.changed
                        .iter()
                        .any(|o| o.name == d.name && family(o.language) == fam)
            };
            for d in a.changed.iter().filter(|d| !d.before.is_empty()) {
                if Instant::now() >= deadline {
                    cut = true;
                    break 'pairs;
                }
                let uses = b_uses
                    .get(d.name.as_str())
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let fam = family(d.language);
                if let Some(after) = &d.after
                    && i < j
                {
                    for other in &b.changed {
                        if let Some(other_after) = &other.after
                            && other.path == d.path
                            && other.name == d.name
                            && other.kind == d.kind
                            && !langspan_graph::same_signature(after, other_after)
                        {
                            keep(&mut all, &mut more, || SymbolFinding {
                                other_after: Some(clean_text(other_after)),
                                ..finding(
                                    SymbolFindingKind::BothChanged,
                                    a,
                                    d,
                                    b,
                                    &other.path,
                                    other.line,
                                )
                            });
                        }
                    }
                }
                if touches(d) {
                    continue;
                }
                let arities = match &d.after {
                    Some(after) => match (arity(d.language, &d.before), arity(d.language, after)) {
                        (Some(old), Some(new)) => Some((old, new)),
                        _ => continue,
                    },
                    None => None,
                };
                for used in uses.iter().filter(|u| family(u.language) == fam) {
                    let mismatch = match arities {
                        Some((old, new)) => match used.call {
                            Some((args, member))
                                if old.fits(args, member) && !new.fits(args, member) =>
                            {
                                Some((args, new))
                            }
                            _ => continue,
                        },
                        None => None,
                    };
                    if !seen.insert((i, j, d.name.clone(), used.path.clone(), used.line)) {
                        continue;
                    }
                    keep(&mut all, &mut more, || match mismatch {
                        Some((args, new)) => SymbolFinding {
                            args: Some(args),
                            takes: Some(new),
                            ..finding(
                                SymbolFindingKind::ChangedAndCalled,
                                a,
                                d,
                                b,
                                &used.path,
                                used.line,
                            )
                        },
                        None => finding(
                            SymbolFindingKind::RemovedAndUsed,
                            a,
                            d,
                            b,
                            &used.path,
                            used.line,
                        ),
                    });
                }
            }
        }
    }
    let mut bytes = 0;
    let fit = all
        .iter()
        .take_while(|f| {
            bytes += serde_json::to_vec(f).map_or(FINDINGS_BYTES, |json| json.len() + 1);
            bytes <= FINDINGS_BYTES
        })
        .count();
    let dropped = u32::try_from(all.len() - fit).unwrap_or(u32::MAX);
    all.truncate(fit);
    (all, more.saturating_add(dropped), cut)
}

fn takes(arity: &Arity) -> String {
    let word = |n| if n == 1 { "argument" } else { "arguments" };
    match arity.max {
        Some(max) if max == arity.min => format!("{max} {}", word(max)),
        Some(max) => format!("{} to {max} arguments", arity.min),
        None => format!("at least {} {}", arity.min, word(arity.min)),
    }
}

/// Format findings for people, one line each, with repository text quoted.
pub fn lines(found: &SymbolFindings) -> Vec<String> {
    let mut lines: Vec<String> = found
        .findings
        .iter()
        .map(|f| {
            let at = format!("({}, {:?}:{})", f.branch, f.path, f.line);
            let other = format!("{:?}:{}", f.other_path, f.other_line);
            match f.finding {
                SymbolFindingKind::BothChanged => format!(
                    "both_changed: {:?} changed to {:?} {at} and to {:?} on {} at {other}",
                    f.name,
                    f.after.as_deref().unwrap_or_default(),
                    f.other_after.as_deref().unwrap_or_default(),
                    f.other_branch
                ),
                SymbolFindingKind::ChangedAndCalled => format!(
                    "changed_and_called: {:?} now takes {} {at}; {} calls it with {} at {other}",
                    f.name,
                    f.takes.as_ref().map(takes).unwrap_or_default(),
                    f.other_branch,
                    f.args.unwrap_or_default()
                ),
                SymbolFindingKind::RemovedAndUsed => format!(
                    "removed_and_used: {:?} {} {at}; {} mentions it at {other}",
                    f.name,
                    match &f.renamed_to {
                        Some(to) => format!("was renamed to {to:?}"),
                        None => "was removed".to_owned(),
                    },
                    f.other_branch
                ),
            }
        })
        .collect();
    if found.more > 0 {
        lines.push(format!("{} more not shown", found.more));
    }
    if let Some(note) = &found.note {
        lines.push(note.clone());
    }
    lines
}

#[cfg(test)]
#[path = "../tests/properties/definitions.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str, files: &[(&str, &str, &str)]) -> Branch {
        let mut branch = Branch {
            name: name.into(),
            ..Branch::default()
        };
        for (path, before, after) in files {
            let language = Language::for_path(path).unwrap();
            index(
                &mut branch,
                path,
                language,
                before.as_bytes(),
                after.as_bytes(),
                None,
            )
            .unwrap();
        }
        branch
    }

    fn sync() -> Branch {
        branch(
            "sync",
            &[(
                "src/s.rs",
                "pub fn save(x: u32) {}\n",
                "pub fn save(x: u32, y: u32) {}\n",
            )],
        )
    }

    #[test]
    fn findings_stop_at_their_bound_and_count_the_rest() {
        let calls: String = (0..40).map(|_| "fn c() { save(1); }\n").collect();
        let import = branch("import", &[("src/i.rs", "", &calls)]);
        let (findings, more) = found(&[sync(), import]);
        assert_eq!(findings.len(), MAX_SYMBOL_FINDINGS);
        assert_eq!(more, 40 - MAX_SYMBOL_FINDINGS as u32);
        assert!(
            findings
                .iter()
                .all(|f| f.finding == SymbolFindingKind::ChangedAndCalled)
        );
    }

    #[test]
    fn a_branch_that_changes_or_defines_the_name_itself_is_not_told_about_it() {
        let base = "pub fn save(x: u32) {}\n";
        // It adds a call that fits its own new version of `save`, and a
        // call with one argument alongside a definition of its own.
        let own = branch(
            "own",
            &[
                ("src/s.rs", base, "pub fn save(x: u32, z: u8) {}\n"),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        let (findings, _) = found(&[sync(), own]);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].finding, SymbolFindingKind::BothChanged);
    }

    #[test]
    fn a_call_that_fits_both_signatures_or_another_language_is_not_a_finding() {
        let base = "pub fn save(x: u32) {}\n";
        let retry = branch("retry", &[("src/s.rs", base, "pub fn save(x: u64) {}\n")]);
        let rust = branch("rust", &[("src/i.rs", "", "fn c() { save(1); }\n")]);
        let script = branch("script", &[("web/i.ts", "", "save(1);\n")]);
        assert_eq!(found(&[retry, rust]).0, Vec::new());
        assert_eq!(found(&[sync(), script]).0, Vec::new());
    }

    #[test]
    fn text_is_cut_on_a_character_boundary_and_kept_on_one_line() {
        assert_eq!(clean("a\nb", 10), "a b");
        assert_eq!(clean("ééé", 5), "éé");
    }

    // Review follow-ups #265.

    #[test]
    fn a_call_with_more_arguments_than_an_arity_states_is_not_a_finding() {
        let base = "export function save(...rest: number[]) {}\n";
        let one = branch(
            "one",
            &[("web/s.ts", base, "export function save(a: number) {}\n")],
        );
        let call = format!("save({});\n", vec!["1"; MAX_ARITY as usize + 1].join(", "));
        let wide = branch("wide", &[("web/i.ts", "", &call)]);
        assert_eq!(found(&[one, wide]).0, Vec::new());
    }

    #[test]
    fn a_name_the_branch_renamed_a_definition_to_is_its_own() {
        // It renames `store` to `save` and calls its own `save`.
        let own = branch(
            "own",
            &[
                (
                    "src/m.rs",
                    "pub fn store(x: u32) {}\n",
                    "pub fn save(x: u32) {}\n",
                ),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        assert_eq!(found(&[sync(), own]).0, Vec::new());
    }

    // Review follow-up on #279 (#285).
    #[test]
    fn a_definition_of_the_name_in_another_language_is_not_the_branch_own() {
        // It adds a TypeScript `save`, or changes a Python one, then calls
        // the Rust `save` the way `sync` no longer takes.
        let elsewhere = [
            ("web/save.ts", "", "export function save() {}\n"),
            (
                "app/s.py",
                "def save(a):\n    pass\n",
                "def save(a, b):\n    pass\n",
            ),
        ];
        for other in elsewhere {
            let mixed = branch("mixed", &[other, ("src/i.rs", "", "fn c() { save(1); }\n")]);
            let (findings, _) = found(&[sync(), mixed]);
            assert_eq!(findings.len(), 1, "{}: {findings:?}", other.0);
            assert_eq!(findings[0].finding, SymbolFindingKind::ChangedAndCalled);
            assert_eq!(findings[0].other_path, "src/i.rs");
        }
    }

    #[test]
    fn findings_are_kept_only_while_they_fit_half_a_frame() {
        let long = "\"".repeat(MAX_SYMBOL_FINDING_TEXT);
        let fns = |params: &str| -> String {
            (0..MAX_SYMBOL_FINDINGS)
                .map(|i| format!("pub fn f{i}({params}) {{}}\n"))
                .collect()
        };
        let path = format!("src/{long}.rs");
        let (base, a, b) = (fns("x: u32"), fns("x: u32, y: u32"), fns("x: u64"));
        let (findings, more) = found(&[
            branch(&long, &[(&path, &base, &a)]),
            branch(&long, &[(&path, &base, &b)]),
        ]);
        let bytes = serde_json::to_vec(&findings).unwrap().len();
        assert!(
            bytes <= FINDINGS_BYTES && !findings.is_empty(),
            "{bytes} bytes"
        );
        assert_eq!(findings.len() + more as usize, MAX_SYMBOL_FINDINGS);
    }

    #[test]
    fn a_file_that_did_not_parse_completely_changes_no_definition() {
        // Its parse finds nothing defined, which is not evidence `save` went.
        let edit = branch("edit", &[("src/s.rs", "pub fn save(x: u32) {}\n", ")\n")]);
        let caller = branch("caller", &[("src/i.rs", "", "fn c() { save(1); }\n")]);
        assert_eq!(found(&[edit, caller]).0, Vec::new());
    }

    // Review follow-up #265: comparison work is bounded.

    fn sync_and_callers(lines: usize, line: &str) -> [Branch; 2] {
        let calls: String = (0..lines).map(|_| format!("{line}\n")).collect();
        [sync(), branch("import", &[("src/i.rs", "", &calls)])]
    }

    #[test]
    fn a_comparison_past_its_deadline_stops_and_says_so() {
        let branches = sync_and_callers(3, "fn c() { save(1); }");
        let (findings, more, cut) = compare(&branches, Instant::now());
        assert_eq!((findings, more, cut), (Vec::new(), 0, true));
        let (findings, more, cut) = compare(&branches, far());
        assert_eq!((findings.len(), more, cut), (3, 0, false));
        assert!(COMPARE_OVER_BUDGET.len() <= MAX_SYMBOL_FINDINGS_NOTE);
    }

    #[test]
    fn findings_past_the_bound_are_counted_once_per_line() {
        // Two calls on one line are one finding, past the bound as well.
        let branches = sync_and_callers(40, "fn c() { save(1); save(2); }");
        let (findings, more, cut) = compare(&branches, far());
        assert_eq!(findings.len(), MAX_SYMBOL_FINDINGS);
        assert_eq!((more, cut), (40 - MAX_SYMBOL_FINDINGS as u32, false));
    }

    /// What `compare` finds with time to spare.
    fn found(branches: &[Branch]) -> (Vec<SymbolFinding>, u32) {
        let (findings, more, cut) = compare(branches, far());
        assert!(!cut);
        (findings, more)
    }

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    // Review follow-up on #279: a partial parse still names the branch's own
    // definitions.

    /// `first`, then more exported functions than one parse extracts.
    fn past_the_symbol_bound(first: &str) -> String {
        let mut source = format!("{first}\n");
        for i in 0..langspan_graph::MAX_SYMBOLS {
            source.push_str(&format!("pub fn filler{i}() {{}}\n"));
        }
        source
    }

    #[test]
    fn a_definition_the_branch_adds_in_a_file_past_the_symbol_bound_is_its_own() {
        let big = past_the_symbol_bound("pub fn save(x: u32) {}");
        let own = branch(
            "own",
            &[
                ("src/big.rs", "", &big),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        assert_eq!(found(&[sync(), own]).0, Vec::new());
    }

    #[test]
    fn a_definition_the_branch_changes_in_a_file_past_the_symbol_bound_is_its_own() {
        let before = past_the_symbol_bound("pub fn save(x: u32) {}");
        let after = past_the_symbol_bound("pub fn save(x: u32, z: u8) {}");
        let own = branch(
            "own",
            &[
                ("src/big.rs", &before, &after),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        assert_eq!(found(&[sync(), own]).0, Vec::new());
    }

    #[test]
    fn a_name_the_branch_renames_to_in_a_file_past_the_symbol_bound_is_its_own() {
        let before = past_the_symbol_bound("pub fn store(x: u32) {}");
        let after = past_the_symbol_bound("pub fn save(x: u32) {}");
        let own = branch(
            "own",
            &[
                ("src/big.rs", &before, &after),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        assert_eq!(found(&[sync(), own]).0, Vec::new());
    }

    #[test]
    fn a_definition_added_where_only_the_old_parse_was_partial_is_its_own() {
        let after = "pub fn save(x: u32) {}\n";
        let own = branch(
            "own",
            &[
                ("src/m.rs", ")\n", after),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        assert_eq!(found(&[sync(), own]).0, Vec::new());
    }

    #[test]
    fn a_definition_a_partial_file_keeps_unchanged_is_not_the_branch_own() {
        // `save` is in the file before and after, as it was: a call to it
        // still breaks against the other branch's change.
        let big = past_the_symbol_bound("pub fn save(x: u32) {}");
        let caller = branch(
            "caller",
            &[
                ("src/big.rs", &big, &format!("{big})\n")),
                ("src/i.rs", "", "fn c() { save(1); }\n"),
            ],
        );
        let (findings, _) = found(&[sync(), caller]);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].finding, SymbolFindingKind::ChangedAndCalled);
    }
}
