use super::common::{
    Outcome, PatternRule, pattern_check, pattern_uses, regex_starts, tighten_pattern,
};
use crate::py::{self, read_text, repr, write_text};
use crate::re;
use crate::tables::load_crate_rows;
use crate::ws::Workspace;
use std::collections::BTreeMap;

pub const WALL_CLOCK: &str = "scripts/ratchets/wall-clock.tsv";
pub const STDOUT: &str = "scripts/ratchets/stdout.tsv";
pub const STRING_ERRORS: &str = "scripts/ratchets/string-errors.tsv";
fn rewrite_rows(
    root: &str,
    table: &str,
    mut each: impl FnMut(&str) -> Result<String, String>,
) -> Result<(), String> {
    let full = py::join(root, table);
    let text = read_text(&full)?;
    let mut rows = Vec::new();
    for row in text.split('\n') {
        if py::strip(row).is_empty() || row.starts_with('#') {
            rows.push(row.to_string());
        } else {
            rows.push(each(row)?);
        }
    }
    write_text(&full, &rows.join("\n"))
}

fn key_error(key: &str) -> String {
    repr(key)
}

pub const WALL_CLOCK_RULE: PatternRule = PatternRule {
    owners: &["src/store.rs"],
    table: Some(WALL_CLOCK),
    label: "SystemTime::now",
    fix: "Use Instant or crate::time::clock::now_ms for deadlines, and crate::store::wall_now_ms for ages shown to people",
};

pub const STDOUT_RULE: PatternRule = PatternRule {
    owners: &["src/cli/"],
    table: Some(STDOUT),
    label: "stdout output",
    fix: "Write logs to stderr with crate::text::log_line::log_json for a JSON record or log_text for a plain line, and keep stdout for CLI and protocol output under src/cli/",
};

fn wall_clock_re() -> &'static crate::py::Re {
    re!(r"\bSystemTime\s*::\s*now\s*\(")
}

fn stdout_re() -> &'static crate::py::Re {
    re!(r"\b(?:print|println)\s*!|\bstdout\s*\(\s*\)")
}

pub fn wall_clock(ws: &Workspace) -> Outcome {
    let uses = pattern_uses(
        ws.iter(),
        &regex_starts(wall_clock_re()),
        WALL_CLOCK_RULE.owners,
    );
    pattern_check(&ws.root, &uses, &WALL_CLOCK_RULE)
}

pub fn tighten_wall_clock(root: &str) -> Result<(), String> {
    tighten_pattern(
        root,
        &regex_starts(wall_clock_re()),
        WALL_CLOCK_RULE.owners,
        WALL_CLOCK,
    )
}

pub fn stdout(ws: &Workspace) -> Outcome {
    let uses = pattern_uses(ws.iter(), &regex_starts(stdout_re()), STDOUT_RULE.owners);
    pattern_check(&ws.root, &uses, &STDOUT_RULE)
}

pub fn tighten_stdout(root: &str) -> Result<(), String> {
    tighten_pattern(root, &regex_starts(stdout_re()), STDOUT_RULE.owners, STDOUT)
}

pub fn network(ws: &Workspace) -> Outcome {
    let sockets = re!(r"\b(?:TcpListener|TcpStream|UdpSocket|ToSocketAddrs)\b");
    let rule = PatternRule {
        owners: &[],
        table: None,
        label: "network socket API",
        fix: "LangSpan opens no network socket: serve the owner-only endpoint (src/daemon/endpoint.rs) and make no network call",
    };
    let uses = pattern_uses(ws.iter(), &regex_starts(sockets), rule.owners);
    pattern_check(&ws.root, &uses, &rule)
}

pub fn ceilings(ws: &Workspace) -> Outcome {
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    let allowed = load_crate_rows(&ws.root, STRING_ERRORS)?;
    let mut totals: BTreeMap<&str, Vec<(&String, usize)>> = BTreeMap::new();
    for (path, source) in ws.sorted() {
        totals
            .entry(ws.crate_of(path))
            .or_default()
            .push((path, source.string_errors()));
    }
    for (krate, counts) in totals {
        let actual: usize = counts.iter().map(|c| c.1).sum();
        let (actual, base) = (actual as i64, allowed.get(krate).copied().unwrap_or(0));
        if actual > base {
            let files: Vec<String> = counts
                .iter()
                .filter(|c| c.1 > 0)
                .map(|(p, n)| format!("{p} {n}"))
                .collect();
            failures.push(format!(
                    "crate {krate}: {actual} `Result<_, String>` signatures, baseline {base}, {} more; in: {}. Return a typed error instead of String",
                    actual - base,
                    files.join(", ")
                ));
        } else if actual < base {
            improvements.push(format!(
                    "crate {krate}: {actual} `Result<_, String>` signatures, baseline {base}; set its row in {STRING_ERRORS} to {actual} or run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {STRING_ERRORS}`"
                ));
        }
    }
    Ok((failures, improvements))
}

pub fn tighten_string_errors(root: &str) -> Result<(), String> {
    if !py::join(root, STRING_ERRORS).is_file() {
        return Err(format!("{STRING_ERRORS}: file not found"));
    }
    let caps = load_crate_rows(root, STRING_ERRORS)?;
    let ws = Workspace::new(root)?;
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for (path, source) in ws.iter() {
        *counts.entry(ws.crate_of(path).to_string()).or_default() += source.string_errors() as i64;
    }
    rewrite_rows(root, STRING_ERRORS, |row| {
        let krate = row.split('\t').next().unwrap_or("");
        let cap = caps.get(krate).ok_or_else(|| key_error(krate))?;
        Ok(format!(
            "{krate}\t{}",
            cap.min(counts.get(krate).unwrap_or(&0))
        ))
    })
}
