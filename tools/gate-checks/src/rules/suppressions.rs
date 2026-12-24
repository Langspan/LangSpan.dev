use crate::py::{self, read_text};
use crate::ratchets::Counts;
use crate::source::Source;
use crate::ws::{Workspace, join_rel, list_crates, walk};
use std::collections::BTreeMap;
use std::path::Path;

pub const FIX: &str = "Fix the warning instead of adding #[allow]/#[expect]; in test code use the helper, remove it, or move it where every test that loads it uses it";
const UNCOUNTED: [&str; 4] = ["fixtures", "corpus", "vendor", "node_modules"];

fn both(source: &Source) -> Vec<usize> {
    let mut lines = source.suppression_lines();
    lines.extend(source.test_suppression_lines());
    lines.sort_unstable();
    lines
}

pub fn count_tests(ws: &Workspace, counts: &mut Counts) -> Result<(), String> {
    let mut out: BTreeMap<String, Vec<usize>> = ws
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
    for (path, lines) in &out {
        counts.add("suppression", "tests", path, lines);
    }
    Ok(())
}
