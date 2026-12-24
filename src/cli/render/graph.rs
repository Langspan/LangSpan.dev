//! The source graph.

use langspan_core::{
    GraphCoverage, ImpactLevel, InflightNotice, NameRef, PlanEdge, PlanLive, RankReason, Rename,
    SymbolRef,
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

/// The closing line of a `plan` answer when the index
/// cannot vouch for it: no complete scan, or files it cannot read in full.
fn print_index_caveat(coverage: &GraphCoverage) {
    if !coverage.scanned {
        println!("Nothing is indexed for this workspace yet; an empty answer means nothing.");
    } else if index_incomplete(coverage) {
        println!(
            "Index: {} of {} supported files at their current content.{}",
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

pub(super) fn print_graph(
    symbols: &[SymbolRef],
    references: &[NameRef],
    coverage: &GraphCoverage,
    truncated: &bool,
    levels: &Option<Vec<ImpactLevel>>,
    renamed: &Option<Vec<Rename>>,
) -> Result<(), crate::Error> {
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
                "{} supported file(s) cannot be read in full, so an empty answer is weak.",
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
