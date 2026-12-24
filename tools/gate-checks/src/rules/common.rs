use crate::py::{self, read_text, repr, write_text};
use crate::re;
use crate::source::Source;
use crate::tables::load_crate_rows;
use crate::ws::Workspace;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::process::Command;

pub type Outcome = Result<(Vec<String>, Vec<String>), String>;
pub type Uses = BTreeMap<String, Vec<usize>>;

pub fn is_owner(path: &str, owners: &[&str]) -> bool {
    owners.iter().any(|o| {
        if o.ends_with('/') {
            path.starts_with(o)
        } else {
            path == *o
        }
    })
}

pub fn regex_starts(re: &crate::py::Re) -> impl Fn(&Source) -> Vec<usize> + '_ {
    move |s: &Source| {
        py::finds(re, &s.text, 0)
            .iter()
            .map(|m| m.get(0).map_or(0, |x| x.start()))
            .collect()
    }
}

pub fn pattern_uses<'a>(
    sources: impl Iterator<Item = (&'a String, &'a Source)>,
    pattern: &dyn Fn(&Source) -> Vec<usize>,
    owners: &[&str],
) -> Uses {
    let mut uses = Uses::new();
    for (path, source) in sources {
        if is_owner(path, owners) {
            continue;
        }
        let lines: Vec<usize> = pattern(source)
            .iter()
            .map(|&at| py::count_nl(&source.text, at) + 1)
            .collect();
        if !lines.is_empty() {
            uses.insert(path.clone(), lines);
        }
    }
    uses
}

pub struct PatternRule<'a> {
    pub owners: &'a [&'a str],
    pub table: Option<&'a str>,
    pub label: &'a str,
    pub fix: &'a str,
}

pub fn pattern_check(root: &str, uses: &Uses, rule: &PatternRule) -> Outcome {
    let rows = match rule.table {
        Some(table) => load_crate_rows(root, table)?,
        None => BTreeMap::new(),
    };
    let keys: BTreeSet<&String> = uses.keys().chain(rows.keys()).collect();
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for path in keys {
        let lines = uses.get(path).map_or(&[][..], Vec::as_slice);
        let allowed = rows.get(path).copied().unwrap_or(0);
        let count = lines.len() as i64;
        if count > allowed {
            let sites: Vec<String> = lines.iter().map(|l| format!("{path}:{l}")).collect();
            let detail = match rule.table {
                Some(_) => format!("{} count {count} exceeds allowlist {allowed}", rule.label),
                None => format!("forbidden {}", rule.label),
            };
            failures.push(format!("{}: {detail}. {}", sites.join(", "), rule.fix));
        } else if count < allowed {
            let table = rule.table.unwrap_or("None");
            improvements.push(format!(
                "{table}: {path} has {count} {} uses, allowlist {allowed}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {table}`",
                rule.label
            ));
        }
    }
    Ok((failures, improvements))
}

pub(crate) fn has_embedded_line_break(line: &str) -> bool {
    line.chars().any(|c| {
        matches!(
            c,
            '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    })
}

fn bad_two_col_row(table: &str, line_number: usize, line: &str) -> String {
    format!(
        "{table}:{line_number}: expected `PATH\\tN`, tab-separated (use tabs, not spaces); got {}",
        repr(line)
    )
}

fn rewrite_two_col(
    table: &str,
    raw: &str,
    counts: &BTreeMap<String, usize>,
) -> Result<String, String> {
    let mut out = String::new();
    for (number, raw_line) in raw.split_inclusive('\n').enumerate() {
        let line = raw_line.strip_suffix('\n').unwrap_or(raw_line);
        if py::strip(line).is_empty() || line.starts_with('#') {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [path, cap] = fields[..] else {
            return Err(bad_two_col_row(table, number + 1, line));
        };
        if !py::is_digits(cap) || has_embedded_line_break(line) {
            return Err(bad_two_col_row(table, number + 1, line));
        }
        let new = cap
            .parse::<usize>()
            .unwrap_or(0)
            .min(counts.get(path).copied().unwrap_or(0));
        if new > 0 {
            out.push_str(&format!("{path}\t{new}\n"));
        }
    }
    Ok(out)
}

pub fn tighten_two_col(
    root: &str,
    table: &str,
    counts: &BTreeMap<String, usize>,
) -> Result<(), String> {
    let full = py::join(root, table);
    if !full.is_file() {
        return Err(format!("{table}: file not found"));
    }
    let raw = read_text(&full)?;
    let out = rewrite_two_col(table, &raw, counts)?;
    write_text(&full, &out)
}

pub fn tighten_pattern(
    root: &str,
    pattern: &dyn Fn(&Source) -> Vec<usize>,
    owners: &[&str],
    table: &str,
) -> Result<(), String> {
    let ws = Workspace::new(root)?;
    let counts = pattern_uses(ws.iter(), pattern, owners)
        .into_iter()
        .map(|(p, l)| (p, l.len()))
        .collect();
    tighten_two_col(root, table, &counts)
}

pub fn git(root: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotePath=false"])
        .args(["-c", "diff.autoRefreshIndex=false"])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| py::universal_newlines(String::from_utf8_lossy(&out.stdout).into_owned()))
}

pub fn land_target(root: &str) -> (String, String) {
    let config =
        read_text(&std::path::Path::new(root).join(".langspan/land.json")).unwrap_or_default();
    let field = |name: &str, default: &str| {
        config
            .split_once(&format!("\"{name}\""))
            .and_then(|(_, after)| after.trim_start().strip_prefix(':'))
            .and_then(|after| after.trim_start().strip_prefix('"'))
            .and_then(|after| after.split_once('"'))
            .map(|(value, _)| value)
            .filter(|value| !value.is_empty() && !value.contains('\\'))
            .unwrap_or(default)
            .to_string()
    };
    (field("remote", "origin"), field("onto", "main"))
}

pub fn land_refs(root: &str) -> [String; 2] {
    let (remote, onto) = land_target(root);
    [
        format!("refs/langspan/land/{remote}/{onto}"),
        format!("refs/remotes/{remote}/{onto}"),
    ]
}

fn added_lines(root: &str, base: &str) -> BTreeMap<String, HashSet<usize>> {
    let diff = git(
        root,
        &[
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            base,
            "--",
        ],
    )
    .unwrap_or_default();
    let mut added: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
    let mut path: Option<String> = None;
    for line in diff.split('\n') {
        if line.starts_with("+++ ") {
            path = line.strip_prefix("+++ b/").map(str::to_string);
        } else if line.starts_with("@@")
            && let Some(p) = &path
            && let Some(m) = re!(r"^@@ -\S+ \+(\d+)(?:,(\d+))? @@").captures(line)
        {
            let first: usize = m[1].parse().unwrap_or(0);
            let count: usize = m.get(2).map_or(1, |c| c.as_str().parse().unwrap_or(0));
            added
                .entry(p.clone())
                .or_default()
                .extend(first..first + count);
        }
    }
    added
}

fn resolve_base(root: &str, target: &str) -> Option<String> {
    git(root, &["merge-base", "HEAD", target])
        .or_else(|| {
            git(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "-q",
                    &format!("{target}^{{commit}}"),
                ],
            )
        })
        .map(|b| py::strip(&b).to_string())
        .filter(|b| !b.is_empty())
}

fn comparison_base(root: &str) -> Option<String> {
    if let Some(explicit) = std::env::var("LANGSPAN_GATE_BASE")
        .ok()
        .filter(|base| !base.is_empty())
    {
        return resolve_base(root, &explicit);
    }
    let mut targets = Vec::new();
    if let Some(upstream) = git(root, &["rev-parse", "--verify", "-q", "@{upstream}"])
        .map(|u| py::strip(&u).to_string())
        .filter(|u| !u.is_empty())
    {
        targets.push(upstream);
    }
    targets.extend(land_refs(root));
    targets
        .into_iter()
        .find_map(|target| resolve_base(root, &target))
}

pub fn new_sites_with_base(
    root: &str,
    files: &BTreeMap<String, Vec<usize>>,
) -> (Vec<String>, bool) {
    let base = comparison_base(root);
    let has_base = base.is_some();
    let mut since = vec!["HEAD".to_string()];
    if let Some(base) = base {
        since.push(base);
    }
    let mut out: Vec<String> = Vec::new();
    for rev in since {
        let added = added_lines(root, &rev);
        let before: HashSet<String> = out.iter().cloned().collect();
        for (p, lines) in files {
            for n in lines {
                let site = format!("{p}:{n}");
                if added.get(p).is_some_and(|a| a.contains(n)) && !before.contains(&site) {
                    out.push(site);
                }
            }
        }
    }
    (out, has_base)
}

pub fn new_sites(root: &str, files: &BTreeMap<String, Vec<usize>>) -> Vec<String> {
    new_sites_with_base(root, files).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_two_col_rejects_malformed_rows_with_file_line_shape_and_tab_hint() {
        let err = rewrite_two_col(
            "scripts/ratchets/stdout.tsv",
            "# c\nsrc/a.rs 2\n",
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(
            err,
            "scripts/ratchets/stdout.tsv:2: expected `PATH\\tN`, tab-separated (use tabs, not spaces); got 'src/a.rs 2'"
        );
        let extra = rewrite_two_col(
            "scripts/ratchets/stdout.tsv",
            "src/a.rs\t2\textra\n",
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert_eq!(
            extra,
            "scripts/ratchets/stdout.tsv:1: expected `PATH\\tN`, tab-separated (use tabs, not spaces); got 'src/a.rs\\t2\\textra'"
        );
    }
}
