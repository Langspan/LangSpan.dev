use crate::py::{self, read_text, write_text};
use crate::rules::common::{Added, Outcome};
use crate::rules::{bin_writes, comments, files, orphans, patterns, suppressions, test_waits};
use crate::source::Source;
use crate::ws::Workspace;
use std::collections::BTreeMap;

const COUNTERS: &str = "scripts/ratchets/counters.tsv";
const USAGE: &str = "usage: gate-checks ratchets (--check | --tighten) [ROOT]";
const SHOWN: usize = 10;
const MAY_GROW: [&str; 6] = ["lines", "fn", "pub", "index", "slice", "edge"];

struct Rule {
    what: &'static str,
    label: &'static str,
    floor: usize,
    fix: &'static str,
}

const fn rule(what: &'static str, label: &'static str, floor: usize, fix: &'static str) -> Rule {
    Rule {
        what,
        label,
        floor,
        fix,
    }
}

const RULES: [Rule; 14] = [
    rule("lines", "production lines", 1500, "Split the file"),
    rule("fn", "lines in one function", 150, "Split the function"),
    rule(
        "pub",
        "pub items",
        0,
        "Make the new items pub(crate) or private",
    ),
    rule(
        "index",
        "index expressions",
        0,
        "Use `.get(i)` and handle the missing element",
    ),
    rule(
        "slice",
        "slice expressions",
        0,
        "Use `.get(a..b)` and handle the missing range",
    ),
    rule(
        "string-error",
        "`Result<_, String>` signatures",
        0,
        "Return a typed error instead of String",
    ),
    rule("suppression", "lint suppressions", 0, suppressions::FIX),
    rule("comment", "comment lines", 0, comments::FIX),
    rule(
        "wait",
        "raw sleeps or waits shorter than 5 s",
        0,
        test_waits::FIX,
    ),
    rule(
        "program-time",
        "limits under 30 s on a program's whole run",
        0,
        test_waits::PROGRAM_FIX,
    ),
    rule("process", "direct process starts", 0, patterns::PROCESS),
    rule(
        "sleep",
        "sleeps",
        0,
        "Wait on an observed event or a caller-owned deadline",
    ),
    rule("clock", "reads of SystemTime::now", 0, patterns::CLOCK),
    rule(
        "edge",
        "module edges",
        0,
        "Move the shared item to a lower module",
    ),
];

type Sites = Vec<(String, usize)>;

#[derive(Default)]
pub struct Counts(BTreeMap<(&'static str, String), (usize, Sites)>);

impl Counts {
    pub fn add(&mut self, what: &'static str, scope: &str, path: &str, lines: &[usize]) {
        let entry = self.0.entry((what, scope.to_string())).or_default();
        entry.0 += lines.len();
        entry
            .1
            .extend(lines.iter().map(|line| (path.to_string(), *line)));
    }

    fn size(&mut self, what: &'static str, scope: String, size: usize, path: &str, line: usize) {
        let kept = self.0.entry((what, scope)).or_default();
        if size > kept.0 {
            *kept = (size, vec![(path.to_string(), line)]);
        }
    }

    fn source(&mut self, krate: &str, path: &str, source: &Source) {
        self.size(
            "lines",
            path.to_string(),
            source.production_lines(),
            path,
            1,
        );
        for (name, line, length) in source.functions() {
            self.size("fn", format!("{path} {name}"), length, path, line);
        }
        let (index, slice) = source.indexing();
        self.add("pub", krate, path, &source.pub_items());
        self.add("index", krate, path, &index);
        self.add("slice", krate, path, &slice);
        self.add("string-error", krate, path, &source.string_errors());
        self.add("suppression", krate, path, &source.suppression_lines());
    }
}

fn measure(root: &str) -> Result<(Counts, Vec<String>), String> {
    let ws = Workspace::new(root)?;
    let mut counts = Counts::default();
    let mut refused = ws.layout()?;
    for (path, source) in ws.iter() {
        counts.source(ws.crate_of(path), path, source);
    }
    for (from, to, reason, (path, line)) in ws.debt()? {
        counts.add("edge", &format!("{from} {to} ({reason})"), &path, &[line]);
    }
    refused.extend(patterns::count(&ws, &mut counts));
    suppressions::count_tests(&ws, &mut counts)?;
    comments::count(root, &mut counts)?;
    refused.extend(test_waits::count(root, &mut counts)?);
    refused.extend(bin_writes::check(root)?);
    refused.extend(files::check(root)?);
    refused.extend(orphans::check(root)?);
    Ok((counts, refused))
}

type Rows = BTreeMap<(&'static str, String), usize>;

fn load(root: &str) -> Result<Rows, String> {
    let path = py::join(root, COUNTERS);
    let mut rows = Rows::new();
    if !path.is_file() {
        return Ok(rows);
    }
    for (number, line) in read_text(&path)?.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let row = match fields[..] {
            [what, scope, count] => RULES
                .iter()
                .find(|rule| rule.what == what)
                .zip(count.parse().ok())
                .map(|(rule, count): (_, usize)| ((rule.what, scope.to_string()), count)),
            _ => None,
        };
        let fresh = row.is_some_and(|(key, count)| rows.insert(key, count).is_none());
        if !fresh {
            let known = RULES.map(|rule| rule.what).join(", ");
            return Err(format!(
                "{COUNTERS}:{}: expected one `COUNTER\\tWHERE\\tN` row, tab-separated, with COUNTER in {known}; got {line:?}",
                number + 1
            ));
        }
    }
    Ok(rows)
}

fn place(sites: &Sites, added: &Added) -> String {
    let new: Vec<&(String, usize)> = sites.iter().filter(|site| added.has(site)).collect();
    let named = if new.is_empty() {
        sites.iter().collect()
    } else {
        new
    };
    let shown: Vec<String> = named
        .iter()
        .take(SHOWN)
        .map(|(path, line)| format!("{path}:{line}"))
        .collect();
    let more = match named.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let unknown = if added.has_base || sites.len() <= SHOWN {
        ""
    } else {
        " (no base to tell which are new: fetch the landing branch or set LANGSPAN_GATE_BASE)"
    };
    format!("{}{more}{unknown}", shown.join(", "))
}

pub fn check(root: &str) -> Outcome {
    let mut rows = load(root)?;
    let (counts, mut failures) = measure(root)?;
    let added = Added::since_base(root);
    let mut lower = Vec::new();
    for ((what, scope), (count, sites)) in counts.0 {
        let Some(rule) = RULES.iter().find(|rule| rule.what == what) else {
            continue;
        };
        let row = rows.remove(&(what, scope.clone()));
        let allowed = row.unwrap_or(0).max(rule.floor);
        if count > allowed {
            let grow = if MAY_GROW.contains(&what) {
                format!(
                    ", or justify the growth in the pull request and set the row `{what}\t{scope}\t{count}` in {COUNTERS}"
                )
            } else {
                String::new()
            };
            let (place, Rule { label, fix, .. }) = (place(&sites, &added), rule);
            failures.push(format!(
                "{place}: {scope}: {count} {label}, {allowed} allowed. {fix}{grow}"
            ));
        } else if row.is_some_and(|row| row > count) {
            lower.push(format!("{what} {scope}: {count}, {allowed} allowed"));
        }
    }
    lower.extend(
        rows.into_keys()
            .map(|(what, scope)| format!("{what} {scope}: gone")),
    );
    Ok((failures, lower))
}

fn tighten(root: &str) -> Result<(), String> {
    let rows = load(root)?;
    let (counts, _) = measure(root)?;
    let mut text: String = read_text(&py::join(root, COUNTERS))?
        .lines()
        .filter(|line| line.starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect();
    for ((what, scope), row) in rows {
        let count = counts
            .0
            .get(&(what, scope.clone()))
            .map_or(0, |count| count.0);
        let floor = RULES
            .iter()
            .find(|rule| rule.what == what)
            .map_or(0, |rule| rule.floor);
        if row.min(count) > floor {
            text.push_str(&format!("{what}\t{scope}\t{}\n", row.min(count)));
        }
    }
    write_text(&py::join(root, COUNTERS), &text)
}

pub fn main(argv: &[String]) -> i32 {
    let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
    let (mode, root) = match args[..] {
        [mode] => (mode, "."),
        [mode, root] => (mode, root),
        _ => ("", ""),
    };
    let result = match mode {
        "--check" => check(root),
        "--tighten" => tighten(root).map(|()| (Vec::new(), Vec::new())),
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    match result {
        Err(error) => {
            eprintln!("ratchets: {error}");
            2
        }
        Ok((failures, lower)) => {
            for line in &lower {
                println!("improved: {line}; run `bash scripts/gate-checks.sh ratchets --tighten`");
            }
            for line in &failures {
                println!("FAILED: {line}");
            }
            if mode == "--check" {
                println!(
                    "ratchets: {} failed, {} can be tightened",
                    failures.len(),
                    lower.len()
                );
            }
            i32::from(!failures.is_empty())
        }
    }
}
