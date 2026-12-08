//! The source graph and write checks.

use langspan_core::{
    BlindSpots, GraphCoverage, ImpactLevel, InflightNotice, LineRange, MapArea, MapEdge, NameRef,
    PlanEdge, PlanLive, RankReason, Rename, ScanFailure, SymbolPath, SymbolRef, WriteCheck,
};

fn index_incomplete(coverage: &GraphCoverage) -> bool {
    coverage.blind_in_scope > 0 || coverage.current_files < coverage.indexable_files
}

/// What follows a coverage line while the coordinator's first scan since it
/// started has not checked the files, so the line claims none as current.
fn scan_note(coverage: &GraphCoverage) -> &'static str {
    if coverage.scan_running {
        " The startup scan is still running; ask again once it has finished."
    } else {
        ""
    }
}

/// The closing line of a `graph path` or `graph map` answer when the index
/// cannot vouch for it: no complete scan, or files it cannot read in full.
fn print_index_caveat(coverage: &GraphCoverage) {
    if !coverage.scanned {
        println!("Nothing is indexed for this workspace yet; an empty answer means nothing.");
    } else if index_incomplete(coverage) {
        println!(
            "Index: {} of {} supported files at their current content; `langspan graph blind-spots` names the rest.{}",
            coverage.current_files,
            coverage.indexable_files,
            scan_note(coverage)
        );
    }
}

/// `graph impact --depth N`: one line per level, paths and names quoted
/// because they are repository text. An empty level never claims that
/// nothing is affected.
fn print_impact_levels(levels: &[ImpactLevel], coverage: &GraphCoverage) {
    let empty_note = if index_incomplete(coverage) {
        "none found by name, but the index is not complete, so this is no claim that none is affected"
    } else {
        "none found by name"
    };
    for level in levels {
        let heading = match (level.level, level.files.first()) {
            (1, Some(file)) => format!("Level 1 (mentions an export of {:?})", file.from),
            (n, _) => format!("Level {n}"),
        };
        let found = if level.files.is_empty() {
            empty_note.to_owned()
        } else {
            level
                .files
                .iter()
                .map(|file| {
                    if level.level == 1 {
                        format!("{:?} via {:?}", file.path, file.via)
                    } else {
                        format!("{:?} via {:?} from {:?}", file.path, file.via, file.from)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let cut = if level.truncated {
            " (cut by a bound; more may exist)"
        } else {
            ""
        };
        println!("{heading}: {found}{cut}");
    }
}

/// `graph path`: each chain one step per line, path quoted because it is
/// repository text, then how its steps were found (roadmap D3).
pub(super) fn print_paths(
    (from, to, max_hops): (&str, &str, u32),
    paths: &[SymbolPath],
    coverage: &GraphCoverage,
    truncated: bool,
) {
    if paths.is_empty() && coverage.scanned {
        println!(
            "No chain of calls from {from} to {to} within {max_hops} calls was found by name or import path."
        );
    }
    let steps = |n: usize| format!("{n} step{}", if n == 1 { "" } else { "s" });
    for (index, chain) in paths.iter().enumerate() {
        if paths.len() > 1 {
            println!("Chain {} of {}:", index + 1, paths.len());
        }
        for (number, step) in chain.steps.iter().enumerate() {
            let what = match &step.callee {
                Some(callee) => format!("{} calls {callee}", step.name),
                None => format!("{} (defined)", step.name),
            };
            let amb = if step.ambiguous {
                " (ambiguous: the name has other definitions)"
            } else {
                ""
            };
            println!("{}. {:?}:{} {what}{amb}", number + 1, step.path, step.line);
        }
        let by_path = chain
            .steps
            .iter()
            .filter(|s| s.resolution == "path")
            .count();
        let extra = if by_path > 0 {
            format!(" and by import path ({})", steps(by_path))
        } else {
            String::new()
        };
        println!(
            "Found by name ({}){extra}; not type-checked.",
            steps(chain.steps.len() - by_path)
        );
    }
    if truncated {
        println!("The search stopped at a bound; a chain may still exist.");
    }
    print_index_caveat(coverage);
}

/// `graph map`: one line per area, then one per edge, paths quoted
/// (roadmap D3).
pub(super) fn print_map(
    depth: u32,
    areas: &[MapArea],
    edges: &[MapEdge],
    coverage: &GraphCoverage,
    truncated: bool,
) {
    for area in areas {
        println!(
            "{:?}: {} files, {} exported, {}",
            area.path,
            area.files,
            area.exported,
            area.languages.join(", ")
        );
    }
    for edge in edges {
        println!(
            "{:?} -> {:?}: {} {} (by {})",
            edge.from, edge.to, edge.count, edge.kind, edge.resolution
        );
    }
    if coverage.scanned {
        println!(
            "Areas at depth {depth}. Imports are resolved by path; calls are counted by name, only for a name with one definition; not type-checked."
        );
    }
    if truncated {
        println!("Some areas or edges are left out by a bound.");
    }
    print_index_caveat(coverage);
}

/// `graph blind-spots`: one line per non-empty list, paths quoted, with the
/// full count in parentheses.
pub(super) fn print_blind_spots(
    spots: &BlindSpots,
    coverage: &GraphCoverage,
    failure: Option<&ScanFailure>,
    truncated: bool,
) {
    if let Some(failure) = failure {
        println!(
            "The last scan failed ({:?}); this is as of the last complete one.",
            failure.detail
        );
    }
    if !coverage.scanned {
        println!("No complete scan of this workspace yet: nothing is known.");
        return;
    }
    let now = crate::time::clock::now_ms();
    let since = |at: u64| match now.saturating_sub(at) / 1000 {
        s @ 0..=89 => format!("{s}s"),
        s @ 90..=5399 => format!("{}m", s / 60),
        s @ 5400..=129_599 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    };
    let line = |label: &str, total: u32, paths: Vec<String>| {
        if total > 0 {
            let more = (total as usize).saturating_sub(paths.len());
            let tail = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            println!("{label} ({total}): {}{tail}", paths.join(", "));
        }
    };
    let totals = &spots.totals;
    line(
        "partial",
        totals.partial,
        spots
            .partial
            .iter()
            .map(|file| format!("{:?} (since {})", file.path, since(file.since_ms)))
            .collect(),
    );
    for (label, total, paths) in [
        (
            "never parsed cleanly",
            totals.never_clean,
            &spots.never_clean,
        ),
        ("waiting", totals.waiting, &spots.waiting),
        ("too large", totals.too_large, &spots.too_large),
        ("left out of the scan", totals.unscanned, &spots.unscanned),
    ] {
        line(
            label,
            total,
            paths.iter().map(|p| format!("{p:?}")).collect(),
        );
    }
    if !spots.unsupported_languages.is_empty() {
        let langs: Vec<String> = spots
            .unsupported_languages
            .iter()
            .map(|c| format!("{} {}", c.extension, c.files))
            .collect();
        println!("not indexed, other languages: {}", langs.join(", "));
    }
    if coverage.blind_in_scope == 0
        && !coverage.scan_running
        && spots.unsupported_languages.is_empty()
    {
        println!("The index reads every supported file at its current content.");
    }
    if truncated {
        println!("More paths exist than the limit allows.");
    }
}

/// A ranked definition's reasons and dependents (roadmap C2), under it.
fn print_symbol_rank(symbol: &SymbolRef) {
    let reason = |reason: &RankReason| match reason {
        RankReason::OwnFile { edited: true } => "the session edited this file".to_owned(),
        RankReason::OwnFile { edited: false } => "the session read this file".to_owned(),
        RankReason::PeerEditing { session_id } => format!("session {session_id} is editing it"),
        RankReason::Exported => "exported".to_owned(),
        RankReason::QualifiedInPrompt => "the prompt names its path".to_owned(),
    };
    if let Some(reasons) = symbol.rank_reasons.as_ref().filter(|r| !r.is_empty()) {
        let reasons: Vec<String> = reasons.iter().map(reason).collect();
        println!("  ranked by: {}", reasons.join("; "));
    }
    let Some(dependents) = &symbol.dependents else {
        return;
    };
    let listed: Vec<String> = dependents
        .iter()
        .map(|dep| {
            let mut parts = vec![format!("{} mention(s)", dep.mentions)];
            parts.extend(dep.rank_reasons.iter().map(reason));
            format!("{} ({})", dep.path, parts.join(", "))
        })
        .collect();
    let more = symbol
        .dependent_count
        .unwrap_or(0)
        .saturating_sub(dependents.len() as u32);
    match (listed.is_empty(), more) {
        (true, _) => println!("  used by: no other indexed file"),
        (false, 0) => println!("  used by: {}", listed.join(", ")),
        (false, more) => println!("  used by: {} and {more} more file(s)", listed.join(", ")),
    }
}

/// The lines `graph symbol --detail` adds under a definition. Note text is
/// another session's: quoted, so it reads as data.
fn print_symbol_detail(symbol: &SymbolRef) {
    if let Some(digest) = &symbol.body_digest {
        println!("  body digest {digest}");
    }
    if let Some(calls) = &symbol.calls {
        let shown = if calls.is_empty() {
            "none found".into()
        } else {
            calls
                .iter()
                .map(|c| format!("{} ×{} (line {})", c.name, c.count, c.line))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!("  calls: {shown}");
    }
    if let Some(callers) = &symbol.callers {
        let sep = if callers.sites.is_empty() { "" } else { ": " };
        let more = if callers.count as usize > callers.sites.len() {
            ", …"
        } else {
            ""
        };
        println!(
            "  called by name at {} site(s){sep}{}{more}",
            callers.count,
            callers.sites.join(", ")
        );
    }
    for note in symbol.notes.iter().flatten() {
        println!("  note {}: {:?}", note.id, note.text);
    }
    if let Some(check) = &symbol.last_check {
        println!(
            "  last check on this file's content: {} {} on tree {}",
            check.name, check.result, check.tree
        );
    }
}

/// Line ranges as `1-2, 6`.
fn line_ranges(ranges: &[LineRange]) -> String {
    ranges
        .iter()
        .map(|r| {
            if r.start_line == r.end_line {
                r.start_line.to_string()
            } else {
                format!("{}-{}", r.start_line, r.end_line)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A write check (roadmap B26). Paths, names and signatures are quoted:
/// repository text, shown as data.
pub(super) fn print_write_check(check: &WriteCheck) -> Result<(), crate::Error> {
    println!("{}", langspan_core::WRITE_CHECK_LABEL);
    let seconds = |age_ms: u64| format!("{}s ago", age_ms / 1000);
    let q = |text: &str| serde_json::to_string(text);
    for path in &check.paths {
        let mut parts = vec![
            match &path.held_by {
                Some(holder) => format!("held by {holder}"),
                None => "not held".to_owned(),
            },
            match path.stale {
                Some(true) => "changed since this session last read it",
                Some(false) => "as this session last read it",
                None => "no read by this session recorded",
            }
            .to_owned(),
        ];
        for unread in &path.unread_lines {
            let lines = if unread.lines.is_empty() {
                "not known".to_owned()
            } else {
                line_ranges(&unread.lines)
            };
            parts.push(format!(
                "{} wrote lines {lines} {}",
                unread.session_id,
                seconds(unread.age_ms)
            ));
        }
        if path.omitted_writers > 0 {
            parts.push(format!("{} more writer(s) left out", path.omitted_writers));
        }
        println!("{}: {}.", q(&path.path)?, parts.join("; "));
    }
    if !check.index_ready {
        println!(
            "Symbols not checked: the source index has no complete scan of this workspace yet."
        );
        return Ok(());
    }
    for symbol in &check.symbols {
        let by = symbol.by_session.as_deref().unwrap_or("an unknown session");
        let age = symbol.age_ms.map(seconds).unwrap_or_default();
        let what = match symbol.change.as_str() {
            "signature" => format!(
                "signature changed by {by} {age}, from {} to {}",
                q(symbol.before.as_deref().unwrap_or_default())?,
                q(symbol.after.as_deref().unwrap_or_default())?
            ),
            "removed" => match &symbol.renamed_to {
                Some(new) => format!("renamed to {} by {by} {age}", q(new)?),
                None => format!("removed by {by} {age}"),
            },
            _ => format!(
                "body lines {} written by {by} {age}",
                line_ranges(&symbol.lines)
            ),
        };
        let intents = if symbol.intents.is_empty() {
            String::new()
        } else {
            format!("; intent of {} names it", symbol.intents.join(", "))
        };
        println!(
            "{} ({} in {}): {what}{intents}.",
            q(&symbol.name)?,
            symbol.kind,
            q(&symbol.path)?
        );
    }
    if check.symbols.is_empty() {
        println!("No recent change by another session to these symbols is recorded.");
    }
    if check.omitted_symbols > 0 {
        println!("{} more symbol change(s) left out.", check.omitted_symbols);
    }
    if check.unchecked_bodies > 0 {
        println!(
            "{} definition(s) not compared with recent writes: their file is not indexed at its current content, or another session's write changed lines the journal does not know.",
            check.unchecked_bodies
        );
    }
    if check.definitions_truncated {
        println!(
            "More definitions matched than one check compares ({}): body changes to the rest are not shown.",
            langspan_core::WRITE_CHECK_DEFINITIONS
        );
    }
    Ok(())
}

pub(super) fn print_graph_inflight(
    inflight: &[InflightNotice],
    coverage: &GraphCoverage,
    truncated: &bool,
) {
    if !coverage.scanned {
        println!("The index has no complete scan of this workspace yet.");
    } else if inflight.is_empty() {
        println!(
            "No other worktree of this repository has an uncommitted signature that this workspace mentions."
        );
    }
    for item in inflight {
        let session = item
            .session
            .as_deref()
            .map(|s| format!(", session {s}"))
            .unwrap_or_default();
        println!(
            "{} {} in {} (worktree {}{session}, not committed): {} — mentioned in {}",
            item.kind,
            item.name,
            item.path,
            item.worktree,
            item.signature,
            item.mentioned_in.join(", ")
        );
    }
    if *truncated {
        println!("More results exist than the limit allows.");
    }
    if !inflight.is_empty() {
        println!("Matches are by name, not resolved.");
    }
}

pub(super) fn print_graph_imported(
    workspace_id: &str,
    applied: &bool,
    loaded: &u32,
    different: &u32,
    kept: &u32,
    over_limits: &u32,
    malformed: &u32,
) {
    let head = if *applied {
        format!("Loaded {loaded} files into workspace {workspace_id}")
    } else {
        format!(
            "Dry run: {loaded} files have the same content here and can be loaded into workspace {workspace_id}"
        )
    };
    let mut parts = vec![
        head,
        format!("{different} differ or are missing here and are left to the indexer"),
    ];
    for (n, suffix) in [
        (*kept, "are already indexed here and are kept"),
        (*over_limits, "lines over a parse bound were skipped"),
        (*malformed, "malformed lines were skipped"),
    ] {
        if n > 0 {
            parts.push(format!("{n} {suffix}"));
        }
    }
    let tail = if *applied { "" } else { " Add --apply." };
    println!("{}.{tail}", parts.join("; "));
}

pub(super) fn print_graph(
    symbols: &[SymbolRef],
    references: &[NameRef],
    coverage: &GraphCoverage,
    truncated: &bool,
    levels: &Option<Vec<ImpactLevel>>,
    renamed: &Option<Vec<Rename>>,
) -> Result<(), crate::Error> {
    // Roadmap D7: the renames followed, names and path quoted.
    for hop in renamed.iter().flatten() {
        println!(
            "{} was renamed to {} in {}{}",
            serde_json::to_string(&hop.name)?,
            serde_json::to_string(&hop.after_name)?,
            serde_json::to_string(&hop.path)?,
            langspan_core::rename_evidence_words(hop.evidence.as_deref())
        );
    }
    for symbol in symbols {
        let exported = if symbol.exported { " (exported)" } else { "" };
        println!(
            "{}:{} {} {}{exported} — {}",
            symbol.path, symbol.line, symbol.kind, symbol.name, symbol.signature
        );
        print_symbol_rank(symbol);
        print_symbol_detail(symbol);
    }
    match levels {
        // Level 1 lists the files of `references`, once each.
        Some(levels) => print_impact_levels(levels, coverage),
        None => {
            for r in references {
                println!("{}:{} mentions {}", r.path, r.line, r.name);
            }
        }
    }
    if *truncated {
        println!("More results exist than the limit allows.");
    }
    if !coverage.scanned {
        println!("Nothing is indexed for this workspace yet; an empty answer means nothing.");
    } else {
        let lead = if levels.is_some() {
            "Found by name, not resolved; each level adds false positives"
        } else {
            "Matches are by name, not resolved uses"
        };
        let partial = if coverage.partial_files > 0 {
            format!(", {} only partly parsed", coverage.partial_files)
        } else {
            String::new()
        };
        println!(
            "{lead}. Index: {} of {} supported files at their current content{partial}.{}",
            coverage.current_files,
            coverage.indexable_files,
            scan_note(coverage)
        );
        if coverage.blind_in_scope > 0 {
            println!(
                "{} supported file(s) cannot be read in full, so an empty answer is weak; `langspan graph blind-spots` names them.",
                coverage.blind_in_scope
            );
        }
    }
    Ok(())
}

/// `plan`: each group on a line, why units are joined, and the files other
/// sessions hold now (roadmap B18).
pub(super) fn print_plan(
    groups: &[Vec<String>],
    edges: &[PlanEdge],
    live: &[PlanLive],
    coverage: &GraphCoverage,
    (by_files_only, truncated): (bool, bool),
) {
    for (n, group) in groups.iter().enumerate() {
        println!("Group {}: {}", n + 1, group.join(", "));
    }
    for edge in edges {
        println!(
            "{} -> {}: {:?} ({:?})",
            edge.from, edge.to, edge.name, edge.reason
        );
    }
    for held in live {
        println!(
            "{}: {:?} is held by {} now",
            held.unit, held.path, held.holder
        );
    }
    if by_files_only {
        println!(
            "The index has no complete scan of this workspace, so units are joined only by shared files."
        );
    } else {
        print_index_caveat(coverage);
    }
    if truncated {
        println!("Some mentions are left out by a bound; groups may be finer than they should be.");
    }
}
