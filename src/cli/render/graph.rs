//! The source graph.

use langspan_core::{GraphCoverage, NameRef, RankReason, Rename, SymbolRef};

/// What follows a coverage line while the coordinator's first scan since it
/// started has not checked the files, so the line claims none as current.
fn scan_note(coverage: &GraphCoverage) -> &'static str {
    if coverage.scan_running {
        " The startup scan is still running; ask again once it has finished."
    } else {
        ""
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

pub(super) fn print_graph(
    symbols: &[SymbolRef],
    references: &[NameRef],
    coverage: &GraphCoverage,
    truncated: &bool,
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
    for r in references {
        println!("{}:{} mentions {}", r.path, r.line, r.name);
    }
    if *truncated {
        println!("More results exist than the limit allows.");
    }
    if !coverage.scanned {
        println!("Nothing is indexed for this workspace yet; an empty answer means nothing.");
    } else {
        let partial = if coverage.partial_files > 0 {
            format!(", {} only partly parsed", coverage.partial_files)
        } else {
            String::new()
        };
        println!(
            "Matches are by name, not resolved uses. Index: {} of {} supported files at their current content{partial}.{}",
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
