use super::common::{Outcome, git, new_sites};
use crate::py::{self, read_text, write_text};
use crate::source::Source;
use crate::tables::load_crate_rows;
use crate::ws::{Workspace, join_rel, list_crates, walk};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

pub const SUPPRESSIONS: &str = "scripts/ratchets/suppressions.tsv";
const UNCOUNTED: [&str; 4] = ["fixtures", "corpus", "vendor", "node_modules"];

type Sites = BTreeMap<String, Vec<usize>>;

fn new_or_untracked(root: &str, files: &Sites) -> Vec<String> {
    let mut out = new_sites(root, files);
    if let Some(untracked) = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])
        && !untracked.is_empty()
    {
        let fresh: HashSet<&str> = untracked.split('\0').filter(|p| !p.is_empty()).collect();
        let before: HashSet<String> = out.iter().cloned().collect();
        for (p, lines) in files.iter().filter(|f| fresh.contains(f.0.as_str())) {
            for n in lines {
                let site = format!("{p}:{n}");
                if !before.contains(&site) {
                    out.push(site);
                }
            }
        }
    }
    out
}

fn both(source: &Source) -> Vec<usize> {
    let mut lines = source.suppression_lines();
    lines.extend(source.test_suppression_lines());
    lines.sort_unstable();
    lines
}

pub fn test_sites(ws: &Workspace) -> Result<Sites, String> {
    let mut out: Sites = ws
        .iter()
        .map(|(p, s)| (p.clone(), s.test_suppression_lines()))
        .collect();
    for (path, source) in &ws.test_sources {
        out.insert(path.clone(), both(source));
    }
    let mut bases = vec![String::new()];
    bases.extend(
        list_crates(&ws.root)
            .into_iter()
            .map(|d| format!("crates/{d}")),
    );
    let skip = |_: &str, name: &str| UNCOUNTED.contains(&name);
    for base in bases {
        for top in ["tests", "benches"] {
            let mut files = Vec::new();
            walk(
                Path::new(&ws.root),
                &join_rel(&base, top),
                &skip,
                &mut files,
            );
            for path in files.into_iter().filter(|f| f.ends_with(".rs")) {
                let source = Source::new(&read_text(&py::join(&ws.root, &path))?);
                out.insert(path, both(&source));
            }
        }
    }
    out.retain(|_, lines| !lines.is_empty());
    Ok(out)
}

fn top_files(files: &Sites, n: usize) -> String {
    let mut top: Vec<(&String, &Vec<usize>)> = files.iter().collect();
    top.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
    top.iter()
        .take(n)
        .map(|(p, l)| format!("{p} ({})", l.len()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn check(ws: &Workspace) -> Outcome {
    let allowed = load_crate_rows(&ws.root, SUPPRESSIONS)?;
    let mut by_crate: BTreeMap<&str, Sites> = BTreeMap::new();
    for (path, source) in ws.sorted() {
        by_crate
            .entry(ws.crate_of(path))
            .or_default()
            .insert(path.clone(), source.suppression_lines());
    }
    let tighten = format!(
        "run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {SUPPRESSIONS}`"
    );
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for (krate, files) in by_crate {
        let actual = files.values().map(Vec::len).sum::<usize>() as i64;
        let cap = allowed.get(krate).copied().unwrap_or(0);
        if actual > cap {
            let non_empty: Sites = files.into_iter().filter(|f| !f.1.is_empty()).collect();
            let new = new_or_untracked(&ws.root, &non_empty);
            let place = if !new.is_empty() {
                format!(
                    "new: {}",
                    new.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
                )
            } else if actual <= 10 {
                let sites: Vec<String> = non_empty
                    .iter()
                    .flat_map(|(p, ls)| ls.iter().map(move |n| format!("{p}:{n}")))
                    .collect();
                format!("in: {}", sites.join(", "))
            } else {
                format!("in: {}", top_files(&non_empty, 5))
            };
            failures.push(format!(
                "crate {krate}: {actual} lint suppressions, cap {cap}, {} more; {place}. Fix the warning instead of adding #[allow]/#[expect]",
                actual - cap
            ));
        } else if actual < cap {
            improvements.push(format!(
                "crate {krate}: {actual} lint suppressions, cap {cap}; {tighten}"
            ));
        }
    }
    let tests = test_sites(ws)?;
    let actual = tests.values().map(Vec::len).sum::<usize>() as i64;
    let cap = allowed.get("tests").copied().unwrap_or(0);
    if actual > cap {
        let new = new_or_untracked(&ws.root, &tests);
        let place = if new.is_empty() {
            format!("in: {}", top_files(&tests, 5))
        } else {
            format!(
                "new: {}",
                new.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
            )
        };
        failures.push(format!(
            "test code: {actual} lint suppressions, cap {cap}, {} more; {place}. Use the helper, remove it, or move it where every test that loads it uses it, instead of adding #[allow]/#[expect]",
            actual - cap
        ));
    } else if actual < cap {
        improvements.push(format!(
            "test code: {actual} lint suppressions, cap {cap}; {tighten}"
        ));
    }
    Ok((failures, improvements))
}

pub fn tighten(root: &str) -> Result<(), String> {
    let ws = Workspace::new(root)?;
    let full = py::join(root, SUPPRESSIONS);
    let caps = load_crate_rows(root, SUPPRESSIONS)?;
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    counts.insert(
        "tests".into(),
        test_sites(&ws)?.values().map(Vec::len).sum::<usize>() as i64,
    );
    for (path, source) in ws.iter() {
        *counts.entry(ws.crate_of(path).to_string()).or_default() +=
            source.suppression_lines().len() as i64;
    }
    let text = read_text(&full)?;
    let mut rows = Vec::new();
    for row in text.split('\n') {
        let krate = row.split('\t').next().unwrap_or("");
        if py::strip(row).is_empty() || row.starts_with('#') {
            rows.push(row.to_string());
            continue;
        }
        let cap = caps.get(krate).ok_or_else(|| py::repr(krate))?;
        rows.push(format!(
            "{krate}\t{}",
            cap.min(counts.get(krate).unwrap_or(&0))
        ));
    }
    write_text(&full, &rows.join("\n"))
}
