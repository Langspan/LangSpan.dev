//! The source graph.

use langspan_core::{GraphCoverage, NameRef, SymbolRef};

/// What follows a coverage line while the coordinator's first scan since it
/// started has not checked the files, so the line claims none as current.
fn scan_note(coverage: &GraphCoverage) -> &'static str {
    if coverage.scan_running {
        " The startup scan is still running; ask again once it has finished."
    } else {
        ""
    }
}

pub(super) fn print_graph(
    symbols: &[SymbolRef],
    references: &[NameRef],
    coverage: &GraphCoverage,
    truncated: &bool,
) {
    for symbol in symbols {
        let exported = if symbol.exported { " (exported)" } else { "" };
        println!(
            "{}:{} {} {}{exported} — {}",
            symbol.path, symbol.line, symbol.kind, symbol.name, symbol.signature
        );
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
}
