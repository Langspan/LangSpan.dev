use crate::py::{self, read_text, repr};
use crate::rules;
use crate::ws::{Debt, Workspace, walk};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MAX_FILE_LINES: i64 = 1500;
const MAX_FN_LINES: i64 = 150;
const BASELINE_DIR: &str = "scripts/ratchets/baseline";
const METRICS: [(&str, &str, &str); 3] = [
    (
        "pub",
        "pub items",
        "Make the new items pub(crate) or private",
    ),
    (
        "index",
        "index expressions",
        "Use `.get(i)` and handle the missing element",
    ),
    (
        "slice",
        "slice expressions",
        "Use `.get(a..b)` and handle the missing range",
    ),
];
const USAGE: &str = "    gate-checks ratchets --check [ROOT]\n    gate-checks ratchets --tighten (FILE... | --all) [--root ROOT]\n    gate-checks ratchets --record FILE... [--root ROOT]";

#[derive(Default, Clone)]
struct Baseline {
    lines: Option<i64>,
    counts: BTreeMap<&'static str, i64>,
    fns: BTreeMap<String, i64>,
    fields: BTreeMap<String, i64>,
    edges: BTreeSet<String>,
}

fn fix(path: &str) -> String {
    format!(
        "split it, or justify the growth in the pull request and run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --record {path}`"
    )
}

fn tighten_hint(path: &str) -> String {
    format!(
        "run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {path}`"
    )
}

fn py_int(s: &str) -> Option<i64> {
    let t = py::strip(s);
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
    {
        return None;
    }
    let clean: String = digits.chars().filter(|c| *c != '_').collect();
    if !clean.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    clean.parse::<i64>().ok().map(|v| if neg { -v } else { v })
}

impl Baseline {
    fn count(&self, metric: &str) -> i64 {
        self.counts.get(metric).copied().unwrap_or(0)
    }

    fn empty(&self) -> bool {
        self.lines.is_none()
            && self.counts.values().all(|v| *v == 0)
            && self.fns.is_empty()
            && self.edges.is_empty()
            && self.fields.is_empty()
    }

    fn dump(&self) -> String {
        let mut rows = Vec::new();
        if let Some(lines) = self.lines {
            rows.push(format!("lines\t{lines}"));
        }
        for (metric, _, _) in METRICS {
            let v = self.count(metric);
            if v != 0 {
                rows.push(format!("{metric}\t{v}"));
            }
        }
        rows.extend(self.fns.iter().map(|(n, v)| format!("fn\t{n}\t{v}")));
        rows.extend(self.fields.iter().map(|(n, v)| format!("fields\t{n}\t{v}")));
        rows.extend(self.edges.iter().map(|m| format!("edge\t{m}")));
        rows.iter().map(|r| format!("{r}\n")).collect()
    }

    fn parse(text: &str, place: &str) -> Result<Baseline, String> {
        let mut b = Baseline::default();
        for (number, line) in text.split('\n').enumerate() {
            if py::strip(line).is_empty() || line.starts_with('#') {
                continue;
            }
            let row: Vec<&str> = line.split('\t').collect();
            let int = |s: &str| py_int(s);
            let ok = match (row[0], row.len()) {
                ("lines", 2) => int(row[1]).map(|v| b.lines = Some(v)),
                (m @ ("pub" | "index" | "slice"), 2) => int(row[1]).map(|v| {
                    let key = METRICS.iter().find(|x| x.0 == m).map_or("pub", |x| x.0);
                    b.counts.insert(key, v);
                }),
                ("fn", 3) => int(row[2]).map(|v| {
                    b.fns.insert(row[1].to_string(), v);
                }),
                ("fields", 3) => int(row[2]).map(|v| {
                    b.fields.insert(row[1].to_string(), v);
                }),
                ("edge", 2) => {
                    b.edges.insert(row[1].to_string());
                    Some(())
                }
                _ => None,
            };
            if ok.is_none() {
                return Err(format!(
                    "{place}:{}: expected `lines N`, `pub N`, `index N`, `slice N`, `fn NAME N`, `fields STRUCT N` or `edge MODULE`, tab-separated; got {}",
                    number + 1,
                    repr(line)
                ));
            }
        }
        Ok(b)
    }
}

type Baselines = BTreeMap<String, Baseline>;

fn load_baselines(root: &str) -> Result<Baselines, String> {
    let mut files = Vec::new();
    walk(Path::new(root), BASELINE_DIR, &|_, _| false, &mut files);
    let mut out = Baselines::new();
    for full in files.into_iter().filter(|f| f.ends_with(".tsv")) {
        let rel = &full[BASELINE_DIR.len() + 1..full.len() - 4];
        let text = read_text(&py::join(root, &full))?;
        out.insert(rel.to_string(), Baseline::parse(&text, &full)?);
    }
    Ok(out)
}

fn save_baseline(root: &str, path: &str, baseline: &Baseline) -> Result<(), String> {
    let target = py::join(root, &format!("{BASELINE_DIR}/{path}.tsv"));
    if baseline.empty() {
        if target.exists() {
            std::fs::remove_file(&target).map_err(|e| py::os_error(&e, &target))?;
        }
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| py::os_error(&e, parent))?;
    }
    py::write_text(&target, &baseline.dump())
}

fn totals(ws: &Workspace, baselines: &Baselines, metric: &str) -> BTreeMap<String, (i64, i64)> {
    let mut out: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for (path, source) in ws.iter() {
        let entry = out.entry(ws.crate_of(path).to_string()).or_default();
        entry.0 += source.count(metric) as i64;
        entry.1 += baselines.get(path).map_or(0, |b| b.count(metric));
    }
    out
}

fn file_checks(
    ws: &Workspace,
    baselines: &Baselines,
    failures: &mut Vec<String>,
    improvements: &mut Vec<String>,
) {
    let empty = Baseline::default();
    for (path, source) in ws.iter() {
        let b = baselines.get(path).unwrap_or(&empty);
        let (fix, tighten) = (fix(path), tighten_hint(path));
        let lines = source.production_lines();
        let limit = b.lines.unwrap_or(MAX_FILE_LINES);
        if lines > limit {
            let what = b
                .lines
                .map_or(format!("the {MAX_FILE_LINES}-line limit"), |l| {
                    format!("baseline {l}")
                });
            failures.push(format!(
                "{path}: {lines} production lines, over {what} by {}; {fix}",
                lines - limit
            ));
        } else if let Some(base) = b.lines
            && lines < base
        {
            improvements.push(format!(
                "{path}: {lines} production lines, baseline {base}; {tighten}"
            ));
        }
        let fns = source.functions();
        for (name, &length) in &fns {
            let limit = b.fns.get(name).copied().unwrap_or(0).max(MAX_FN_LINES);
            if length > limit {
                let what = b
                    .fns
                    .get(name)
                    .map_or(format!("the {MAX_FN_LINES}-line limit"), |v| {
                        format!("baseline {v}")
                    });
                failures.push(format!(
                    "{path}: fn {name} is {length} lines, over {what} by {}; {fix}",
                    length - limit
                ));
            }
        }
        for (name, &base) in &b.fns {
            let now = fns.get(name).copied().unwrap_or(0);
            if now < base {
                improvements.push(format!(
                    "{path}: fn {name} is {now} lines, baseline {base}; {tighten}"
                ));
            }
        }
        for (name, &base) in &b.fields {
            match source.pub_fields(name).map(|c| c as i64) {
                None => failures.push(format!(
                    "{path}: no struct {name}, which its `fields` row counts; move the row to the baseline of the file that defines it"
                )),
                Some(count) if count > base => failures.push(format!(
                    "{path}: struct {name} has {count} pub fields, baseline {base}; make the new fields pub(crate), with a read accessor where callers outside need one"
                )),
                Some(count) if count < base => {
                    improvements.push(format!("{path}: struct {name} has {count} pub fields, baseline {base}; {tighten}"))
                }
                _ => {}
            }
        }
    }
}

fn count_checks(
    ws: &Workspace,
    baselines: &Baselines,
    failures: &mut Vec<String>,
    improvements: &mut Vec<String>,
) {
    for (metric, what, how) in METRICS {
        let base = |p: &str| baselines.get(p).map_or(0, |b| b.count(metric));
        for (krate, (actual, allowed)) in totals(ws, baselines, metric) {
            if actual > allowed {
                let grown: Vec<String> = ws
                    .sorted()
                    .into_iter()
                    .filter(|(p, s)| ws.crate_of(p) == krate && s.count(metric) as i64 > base(p))
                    .map(|(p, s)| format!("{p} {} (baseline {})", s.count(metric), base(p)))
                    .collect();
                failures.push(format!(
                    "crate {krate}: {actual} {what}, baseline {allowed}, {} more; grown: {}. {how}, or justify them in the pull request and run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --record FILE` for each grown file",
                    actual - allowed,
                    grown.join(", ")
                ));
            } else if actual < allowed {
                improvements.push(format!(
                    "crate {krate}: {actual} {what}, baseline {allowed}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten FILE` for each file that lost {what}"
                ));
            }
        }
    }
}

fn edge_checks(
    ws: &Workspace,
    baselines: &Baselines,
    debt: &Debt,
    failures: &mut Vec<String>,
    improvements: &mut Vec<String>,
) {
    let none = BTreeMap::new();
    for module in ws.edges().keys() {
        let Some(path) = ws.module_root(module) else {
            continue;
        };
        let mut rows = BTreeSet::new();
        for (p, _) in ws.iter() {
            if ws.module_of(p).as_deref() == Some(module.as_str())
                && let Some(b) = baselines.get(p)
            {
                rows.extend(b.edges.iter().cloned());
            }
        }
        let allowed: BTreeMap<String, Option<String>> = rows
            .into_iter()
            .map(|r| {
                let segs: Vec<String> = r.split("::").map(str::to_string).collect();
                let node = ws.resolve(&segs, false);
                (r, node)
            })
            .collect();
        let owed = debt.get(module).unwrap_or(&none);
        for (target, reason) in owed {
            if !allowed
                .values()
                .any(|v| v.as_deref() == Some(target.as_str()))
            {
                failures.push(format!(
                    "{path}: module {module} now depends on {target}, a new {reason} edge. Move the shared item to a lower module, or justify the edge in the pull request and run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --record {path}`"
                ));
            }
        }
        for (row, node) in &allowed {
            if !node.as_ref().is_some_and(|n| owed.contains_key(n)) {
                improvements.push(format!(
                    "{path}: edge {module} -> {row} is no longer debt; {}",
                    tighten_hint(&path)
                ));
            }
        }
    }
}

pub fn check(root: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let ws = Workspace::new(root)?;
    let baselines = load_baselines(root)?;
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    file_checks(&ws, &baselines, &mut failures, &mut improvements);
    count_checks(&ws, &baselines, &mut failures, &mut improvements);
    let debt = ws.debt()?;
    edge_checks(&ws, &baselines, &debt, &mut failures, &mut improvements);
    failures.extend(ws.layout()?);
    let (f, i) = rules::run_all(&ws)?;
    failures.extend(f);
    improvements.extend(i);
    for path in baselines.keys().filter(|p| !ws.sources.contains_key(*p)) {
        improvements.push(format!(
            "{path}: no longer measured; {} to delete its baseline",
            tighten_hint(path)
        ));
    }
    Ok((failures, improvements))
}

fn tighten_baseline(
    root: &str,
    path: &str,
    ws: &Workspace,
    baselines: &mut Baselines,
) -> Result<(), String> {
    let Some(source) = ws.sources.get(path) else {
        return save_baseline(root, path, &Baseline::default());
    };
    let Some(mut b) = baselines.get(path).cloned() else {
        return Ok(());
    };
    let lines = source.production_lines();
    if let Some(base) = b.lines
        && lines < base
    {
        b.lines = (lines > MAX_FILE_LINES).then_some(lines);
    }
    let fns = source.functions();
    let names: Vec<String> = b.fns.keys().cloned().collect();
    for name in names {
        let v = b.fns[&name].min(fns.get(&name).copied().unwrap_or(0));
        if v <= MAX_FN_LINES {
            b.fns.remove(&name);
        } else {
            b.fns.insert(name, v);
        }
    }
    let names: Vec<String> = b.fields.keys().cloned().collect();
    for name in names {
        if let Some(count) = source.pub_fields(&name) {
            let v = b.fields[&name].min(count as i64);
            b.fields.insert(name, v);
        }
    }
    let krate = ws.crate_of(path).to_string();
    for (metric, _, _) in METRICS {
        let (actual, allowed) = totals(ws, baselines, metric)
            .get(&krate)
            .copied()
            .unwrap_or((0, 0));
        let mine = b.count(metric);
        let lowered = mine - 0.max((mine - source.count(metric) as i64).min(allowed - actual));
        b.counts.insert(metric, lowered);
        if let Some(stored) = baselines.get_mut(path) {
            stored.counts.insert(metric, lowered);
        }
    }
    let debt = match ws.module_of(path) {
        Some(module) => ws.debt()?.remove(&module).unwrap_or_default(),
        None => BTreeMap::new(),
    };
    b.edges.retain(|r| {
        let segs: Vec<String> = r.split("::").map(str::to_string).collect();
        ws.resolve(&segs, false)
            .is_some_and(|n| debt.contains_key(&n))
    });
    save_baseline(root, path, &b)?;
    baselines.insert(path.to_string(), b);
    Ok(())
}

fn tighten(root: &str, path: &str) -> Result<(), String> {
    if let Some((_, run)) = rules::TIGHTEN.iter().find(|t| t.0 == path) {
        return run(root);
    }
    let ws = Workspace::new(root)?;
    let mut baselines = load_baselines(root)?;
    tighten_baseline(root, path, &ws, &mut baselines)
}

fn tighten_all(root: &str) -> Result<(), String> {
    for (path, run) in rules::TIGHTEN {
        if py::join(root, path).is_file() {
            run(root)?;
        }
    }
    let ws = Workspace::new(root)?;
    let mut baselines = load_baselines(root)?;
    let paths: Vec<String> = baselines.keys().cloned().collect();
    for path in paths {
        tighten_baseline(root, &path, &ws, &mut baselines)?;
    }
    Ok(())
}

fn record(root: &str, path: &str) -> Result<(), String> {
    let ws = Workspace::new(root)?;
    let Some(source) = ws.sources.get(path) else {
        return Err(format!(
            "{path}: not a measured source file; give a path under src/ or crates/*/src/"
        ));
    };
    let lines = source.production_lines();
    let module = ws.module_of(path);
    let kept = load_baselines(root)?
        .remove(path)
        .unwrap_or_default()
        .fields;
    let mut b = Baseline {
        lines: (lines > MAX_FILE_LINES).then_some(lines),
        fns: source
            .functions()
            .into_iter()
            .filter(|f| f.1 > MAX_FN_LINES)
            .collect(),
        fields: kept
            .iter()
            .map(|(n, v)| (n.clone(), source.pub_fields(n).map_or(*v, |c| c as i64)))
            .collect(),
        ..Baseline::default()
    };
    b.counts.insert("pub", source.pub_items() as i64);
    b.counts.insert("index", source.count("index") as i64);
    b.counts.insert("slice", source.count("slice") as i64);
    if let Some(module) = module
        && ws.module_root(&module).as_deref() == Some(path)
    {
        b.edges = ws
            .debt()?
            .remove(&module)
            .unwrap_or_default()
            .into_keys()
            .collect();
    }
    save_baseline(root, path, &b)
}

pub fn main(argv: &[String]) -> i32 {
    let usage = || {
        eprintln!("usage:\n{USAGE}");
        2
    };
    let mode = argv.get(1).map_or("", String::as_str);
    if !["--check", "--tighten", "--record"].contains(&mode) {
        return usage();
    }
    let mut args: Vec<String> = argv[2..].to_vec();
    let mut root = ".".to_string();
    if let Some(at) = args.iter().position(|a| a == "--root") {
        let Some(dir) = args.get(at + 1).cloned() else {
            eprintln!("--root needs a directory");
            return 2;
        };
        root = dir;
        args.drain(at..at + 2);
    }
    let result = (|| -> Result<i32, String> {
        if mode == "--check" {
            if args.len() > 1 {
                return Ok(usage());
            }
            let (failures, improvements) = check(args.first().unwrap_or(&root))?;
            let mut out = String::new();
            for line in &improvements {
                out.push_str(&format!("improved: {line}\n"));
            }
            for line in &failures {
                out.push_str(&format!("FAILED: {line}\n"));
            }
            out.push_str(&format!(
                "ratchets: {} failed, {} can be tightened\n",
                failures.len(),
                improvements.len()
            ));
            print!("{out}");
            return Ok(if failures.is_empty() { 0 } else { 1 });
        }
        if args.is_empty() {
            eprintln!("{mode} needs at least one FILE");
            return Ok(2);
        }
        if args.iter().any(|a| a == "--all") {
            if mode != "--tighten" || args != ["--all"] {
                return Ok(usage());
            }
            tighten_all(&root)?;
            return Ok(0);
        }
        for path in &args {
            if mode == "--tighten" {
                tighten(&root, path)?
            } else {
                record(&root, path)?
            }
        }
        Ok(0)
    })();
    result.unwrap_or_else(|e| {
        eprintln!("ratchets: {e}");
        2
    })
}
