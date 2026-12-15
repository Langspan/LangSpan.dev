use super::common::{Outcome, has_embedded_line_break};
use crate::py::{self, read_text, repr, write_text};
use crate::source::Source;
use crate::ws::Workspace;
use crate::{re, re_at};
use std::collections::{BTreeMap, BTreeSet};

pub const RESTRICTED: &str = "scripts/ratchets/restricted-apis.tsv";
const HARD_BANS: [&str; 2] = ["sql", "git"];
const APIS: [&str; 4] = ["git", "process", "sql", "sleep"];

fn fix(api: &str) -> &'static str {
    match api {
        "git" => "start git through crate::git for a caller-owned deadline and bounded output",
        "process" => {
            "use the process adapter for the child's lifecycle (crate::process::bounded for short commands, crate::process::group for long-running agents, crate::process::terminal::open_dashboard for setup's dashboard handoff)"
        }
        "sql" => "use crate::store for persisted state or crate::graph for the source index",
        _ => {
            "wait on an observed event or a caller-owned deadline, or hold a setup animation frame with pace::hold_frame"
        }
    }
}

fn exceptions(api: &str) -> &'static [&'static str] {
    match api {
        "git" => &["src/git.rs"],
        "process" => &[
            "src/process/bounded.rs",
            "src/process/group.rs",
            "src/process/terminal.rs",
        ],
        "sql" => &[
            "src/store.rs",
            "src/store/",
            "src/graph.rs",
            "src/graph/compact.rs",
            "src/graph/head.rs",
            "src/graph/query.rs",
            "src/graph/write.rs",
            "src/hook/hermes/state.rs",
        ],
        _ => &[
            "src/process/bounded.rs",
            "crates/langspan-windows/src/pipe_client/deadline.rs",
            "src/cli/setup/pace.rs",
        ],
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c
            .to_uppercase()
            .chain(chars.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

fn sqlite_execute(text: &str, start: usize) -> bool {
    let (mut depth, mut commas) = (0i64, 0);
    for m in py::finds(re!(r"[\]\[(){},]"), text, start) {
        let token = &m[0];
        if token == ")" && depth == 0 {
            break;
        }
        if token == "," && depth == 0 {
            commas += 1;
            if commas == 3 {
                return false;
            }
        } else if "([{".contains(token) {
            depth += 1;
        } else if ")]}".contains(token) {
            depth -= 1;
        }
    }
    true
}

const SLEEP_PATH: &str = r"\b(?:thread|tokio\s*::\s*time)\s*::\s*sleep";

pub fn restricted_lines(source: &Source) -> BTreeMap<&'static str, Vec<usize>> {
    let text = &source.api_text;
    let mut hits: BTreeMap<&'static str, Vec<usize>> =
        APIS.iter().map(|a| (*a, Vec::new())).collect();
    let mut commands = vec!["Command".to_string()];
    commands.extend(
        py::finds(re!(r"\bCommand\s+as\s+(\w+)"), &source.text, 0)
            .iter()
            .map(|c| c[1].to_string()),
    );
    let constructor = py::compile(&format!(r"\b(?:{})\s*::\s*new\s*\(", commands.join("|")));
    let import = re!(&format!(
        r"\buse\s+(?:std\s*::\s*)?{SLEEP_PATH}(?:\s+as\s+(\w+))?\s*;"
    ));
    let mut names = vec![SLEEP_PATH.to_string()];
    for m in py::finds(import, &source.text, 0) {
        names.push(format!(r"\b{}", m.get(1).map_or("sleep", |g| g.as_str())));
    }
    let sleep = py::compile(&format!(r"(?:{})\s*\(", names.join("|")));
    let sql =
        re!(r"\brusqlite\b|\.\s*(execute|execute_batch|prepare|prepare_cached|query_row)\s*\(");
    for (api, pattern) in [("process", &constructor), ("sql", sql), ("sleep", &sleep)] {
        for m in py::finds(pattern, text, 0) {
            let whole = m.get(0).map_or(0..0, |x| x.range());
            let line = source.starts.partition_point(|&s| s <= whole.start);
            if source.excluded.contains(&(line - 1)) {
                continue;
            }
            if api == "sql"
                && m.get(1).is_some_and(|g| g.as_str() == "execute")
                && !sqlite_execute(text, whole.end)
            {
                continue;
            }
            let git = re_at!(r"\s*\x02\s*[,)]").is_match(&text[whole.end..]);
            let kind = if api == "process" && git { "git" } else { api };
            hits.entry(kind).or_default().push(line);
        }
    }
    hits
}

type Rows = BTreeMap<(String, String), (i64, String)>;

fn bad_row(line_number: usize, line: &str) -> String {
    format!(
        "{RESTRICTED}:{line_number}: expected `API\\tPATH\\tN`, tab-separated (use tabs, not spaces) with API in ({}); got {}",
        APIS.join(", "),
        repr(py::strip_end(line))
    )
}

fn load_counts(root: &str) -> Result<Rows, String> {
    let mut rows = Rows::new();
    let table = py::join(root, RESTRICTED);
    if !table.is_file() {
        return Ok(rows);
    }
    for (number, line) in read_text(&table)?.split_inclusive('\n').enumerate() {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let fields: Vec<&str> = body.split('\t').collect();
        let at = format!("{RESTRICTED}:{}", number + 1);
        if fields.len() != 3
            || !APIS.contains(&fields[0])
            || !py::is_digits(fields[2])
            || has_embedded_line_break(body)
        {
            return Err(bad_row(number + 1, line));
        }
        let (api, path, count) = (fields[0], fields[1], fields[2].parse::<i64>().unwrap_or(0));
        if HARD_BANS.contains(&api) {
            return Err(format!(
                "{at}: {api} does not allow a baseline. {} (ORG-003)",
                capitalize(fix(api))
            ));
        }
        let key = (api.to_string(), path.to_string());
        if count <= 0 || rows.contains_key(&key) {
            return Err(format!(
                "{at}: expected one positive count for {api} in {path}"
            ));
        }
        rows.insert(key, (count, at));
    }
    Ok(rows)
}

fn uses(ws: &Workspace) -> BTreeMap<(String, String), Vec<usize>> {
    let mut out = BTreeMap::new();
    for (path, source) in ws.iter() {
        for (api, lines) in restricted_lines(source) {
            let ex = exceptions(api);
            let owned = ex.contains(&path.as_str())
                || ex.iter().any(|p| p.ends_with('/') && path.starts_with(p));
            if !lines.is_empty() && !owned {
                out.insert((api.to_string(), path.clone()), lines);
            }
        }
    }
    out
}

pub fn check(ws: &Workspace) -> Outcome {
    let rows = load_counts(&ws.root)?;
    let found = uses(ws);
    let keys: BTreeSet<&(String, String)> = found.keys().chain(rows.keys()).collect();
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for key in keys {
        let (api, path) = key;
        let lines = found.get(key).map_or(&[][..], Vec::as_slice);
        let (allowed, at) = rows.get(key).map_or((0, "None"), |r| (r.0, r.1.as_str()));
        let count = lines.len() as i64;
        if count > allowed {
            let sites: Vec<String> = lines.iter().map(|l| format!("{path}:{l}")).collect();
            let rule = if HARD_BANS.contains(&api.as_str()) {
                format!("direct {api} outside its owner")
            } else {
                format!("{api} count {count} exceeds baseline {allowed}")
            };
            failures.push(format!(
                "{}: {rule}. {} (ORG-003)",
                sites.join(", "),
                capitalize(fix(api))
            ));
        } else if count < allowed {
            improvements.push(format!(
                "{at}: {path} has {count} direct {api} uses, baseline {allowed}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {RESTRICTED}`"
            ));
        }
    }
    Ok((failures, improvements))
}

fn rewrite_table(
    raw: &str,
    found: &BTreeMap<(String, String), Vec<usize>>,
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
        let [api, path, count] = fields[..] else {
            return Err(bad_row(number + 1, line));
        };
        if !APIS.contains(&api) || !py::is_digits(count) || has_embedded_line_break(line) {
            return Err(bad_row(number + 1, line));
        }
        let have = found
            .get(&(api.to_string(), path.to_string()))
            .map_or(0, Vec::len);
        let new = count.parse::<usize>().unwrap_or(0).min(have);
        if new > 0 {
            out.push_str(&format!("{api}\t{path}\t{new}\n"));
        }
    }
    Ok(out)
}

pub fn tighten(root: &str) -> Result<(), String> {
    let table = py::join(root, RESTRICTED);
    if !table.is_file() {
        return Err(format!("{RESTRICTED}: file not found"));
    }
    load_counts(root)?;
    let found = uses(&Workspace::new(root)?);
    let raw = read_text(&table)?;
    let out = rewrite_table(&raw, &found)?;
    write_text(&table, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_table_rejects_malformed_rows_with_file_line_shape_and_tab_hint() {
        let err =
            rewrite_table("sleep\tsrc/a.rs\t1\nsleep src/b.rs 1\n", &BTreeMap::new()).unwrap_err();
        assert_eq!(
            err,
            "scripts/ratchets/restricted-apis.tsv:2: expected `API\\tPATH\\tN`, tab-separated (use tabs, not spaces) with API in (git, process, sql, sleep); got 'sleep src/b.rs 1'"
        );
        let extra = rewrite_table("sleep\tsrc/b.rs\t1\textra\n", &BTreeMap::new()).unwrap_err();
        assert_eq!(
            extra,
            "scripts/ratchets/restricted-apis.tsv:1: expected `API\\tPATH\\tN`, tab-separated (use tabs, not spaces) with API in (git, process, sql, sleep); got 'sleep\\tsrc/b.rs\\t1\\textra'"
        );
    }

    #[test]
    fn sleep_exceptions_omit_deleted_setup_pace() {
        let paths = exceptions("sleep");
        assert!(!paths.contains(&"src/cli/setup/pace.rs"));
        assert!(paths.contains(&"src/process/bounded.rs"));
        assert!(paths.contains(&"crates/langspan-windows/src/pipe_client/deadline.rs"));
    }
}
