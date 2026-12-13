use super::common::{
    Outcome, PatternRule, pattern_check, pattern_uses, regex_starts, tighten_pattern,
};
use crate::py::{self, is_digits, read_lossy, read_text, repr, write_text};
use crate::re;
use crate::source::Source;
use crate::tables::load_crate_rows;
use crate::ws::{ARCHITECTURE, NAMESPACES, Workspace};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const SRC_TOP_LEVEL: &str = "scripts/ratchets/src-top-level.tsv";
pub const LIB_ALIASES: &str = "scripts/ratchets/lib-aliases.tsv";
pub const SCRIPTS_OWNERS: &str = "scripts/ratchets/scripts-owners.tsv";
pub const WALL_CLOCK: &str = "scripts/ratchets/wall-clock.tsv";
pub const STDOUT: &str = "scripts/ratchets/stdout.tsv";
pub const STRING_ERRORS: &str = "scripts/ratchets/string-errors.tsv";
pub const STR_IDS: &str = "scripts/ratchets/str-ids.tsv";
const TOP_KEYS: [&str; 2] = ["src_top_level_modules", "namespace_rows"];

type Row = (String, Vec<String>, String);

fn tsv_rows(root: &str, table: &str) -> Result<Option<Vec<Row>>, String> {
    let path = py::join(root, table);
    if !path.is_file() {
        return Ok(None);
    }
    let text = read_text(&path)?;
    let mut rows = Vec::new();
    for (number, line) in text.split_inclusive('\n').enumerate() {
        if py::strip(line).is_empty() || py::strip(line).starts_with('#') {
            continue;
        }
        let fields = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .split('\t')
            .map(str::to_string)
            .collect();
        rows.push((
            format!("{table}:{}", number + 1),
            fields,
            py::strip_end(line).to_string(),
        ));
    }
    Ok(Some(rows))
}

fn load_top_caps(root: &str) -> Result<Option<BTreeMap<String, i64>>, String> {
    let Some(rows) = tsv_rows(root, SRC_TOP_LEVEL)? else {
        return Ok(None);
    };
    let mut caps = BTreeMap::new();
    for (at, fields, line) in rows {
        if fields.len() != 2 || !TOP_KEYS.contains(&fields[0].as_str()) || !is_digits(&fields[1]) {
            return Err(format!(
                "{at}: expected `({})\\tN`, tab-separated; got {}",
                TOP_KEYS.join("|"),
                repr(&line)
            ));
        }
        if caps.contains_key(&fields[0]) {
            return Err(format!("{at}: duplicate ceiling key {}", repr(&fields[0])));
        }
        caps.insert(fields[0].clone(), fields[1].parse().unwrap_or(0));
    }
    let missing: Vec<&str> = TOP_KEYS
        .into_iter()
        .filter(|k| !caps.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{SRC_TOP_LEVEL}: missing required ceiling key(s): {}",
            missing.join(", ")
        ));
    }
    Ok(Some(caps))
}

pub fn src_top_level(ws: &Workspace) -> Outcome {
    let Some(caps) = load_top_caps(&ws.root)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    let count = ws.src_top_levels().len() as i64;
    let cap = caps["src_top_level_modules"];
    let tighten = format!(
        "run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {SRC_TOP_LEVEL}`"
    );
    if count > cap {
        failures.push(format!(
            "src/ has {count} top-level modules, {cap} allowed; put the new module under its owning namespace ({ARCHITECTURE}), don't add a top-level one"
        ));
    } else if count < cap {
        improvements.push(format!(
            "{SRC_TOP_LEVEL}: src/ has {count} top-level modules, ceiling {cap}; {tighten}"
        ));
    }
    if let Some(ns) = &ws.ns {
        let (count, cap) = (ns.layer.len() as i64, caps["namespace_rows"]);
        if count > cap {
            failures.push(format!(
                "{NAMESPACES}: {count} namespace rows, {cap} allowed; put the new module under its owning namespace ({ARCHITECTURE}), don't add a top-level one"
            ));
        } else if count < cap {
            improvements.push(format!(
                "{SRC_TOP_LEVEL}: {NAMESPACES} has {count} namespace rows, ceiling {cap}; {tighten}"
            ));
        }
    }
    Ok((failures, improvements))
}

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

pub fn tighten_src_top_level(root: &str) -> Result<(), String> {
    let Some(caps) = load_top_caps(root)? else {
        return Err(format!("{SRC_TOP_LEVEL}: file not found"));
    };
    let ws = Workspace::new(root)?;
    let mut measured = HashMap::new();
    measured.insert("src_top_level_modules", ws.src_top_levels().len() as i64);
    measured.insert(
        "namespace_rows",
        ws.ns
            .as_ref()
            .map_or(caps["namespace_rows"], |ns| ns.layer.len() as i64),
    );
    rewrite_rows(root, SRC_TOP_LEVEL, |row| {
        let key = row.split('\t').next().unwrap_or("");
        let (Some(cap), Some(now)) = (caps.get(key), measured.get(key)) else {
            return Err(key_error(key));
        };
        Ok(format!("{key}\t{}", cap.min(now)))
    })
}

fn load_lib_aliases(root: &str) -> Result<Option<BTreeMap<String, String>>, String> {
    let path = py::join(root, LIB_ALIASES);
    if !path.is_file() {
        return Ok(None);
    }
    let text = read_text(&path)?;
    let mut rows = BTreeMap::new();
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let stripped = py::strip(line);
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .split('\t')
            .collect();
        let at = format!("{LIB_ALIASES}:{}", number + 1);
        if fields.len() != 2
            || !fields[0].starts_with("use ")
            || !fields[0].ends_with(';')
            || py::strip(fields[1]).is_empty()
        {
            return Err(format!(
                "{at}: expected `use OWNER::MODULE;\\tREASON`, tab-separated; got {}",
                repr(py::strip_end(line))
            ));
        }
        let stmt = py::words(fields[0]).join(" ");
        if rows.contains_key(&stmt) {
            return Err(format!("{at}: duplicate allowlist entry {}", repr(&stmt)));
        }
        rows.insert(stmt, py::strip(fields[1]).to_string());
    }
    Ok(Some(rows))
}

fn lib_uses(text: &str) -> Vec<(String, usize)> {
    let lib_use = re!(r"(?m)^[ \t]*(?:#\[[^\]]*\]\s*)*((?:pub(?:\([^)]*\))?\s+)?use\s+[^;]+;)");
    py::finds(lib_use, text, 0)
        .iter()
        .map(|m| {
            let g = m.get(1).map_or(0..0, |x| x.range());
            (py::words(&text[g.clone()]).join(" "), g.start)
        })
        .collect()
}

pub fn lib_aliases(ws: &Workspace) -> Outcome {
    let allowed = load_lib_aliases(&ws.root)?;
    let (Some(allowed), Some(lib)) = (allowed, ws.sources.get("src/lib.rs")) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let (mut failures, mut improvements, mut found) = (Vec::new(), Vec::new(), BTreeSet::new());
    for (stmt, start) in lib_uses(&lib.text) {
        let line = py::count_nl(&lib.text, start) + 1;
        if !allowed.contains_key(&stmt) {
            failures.push(format!(
                "src/lib.rs:{line}: compatibility alias `{stmt}` is disallowed; import the real path crate::<owner>::<module>; lib.rs re-exports no compatibility aliases"
            ));
        }
        found.insert(stmt);
    }
    for stmt in allowed.keys().filter(|s| !found.contains(*s)) {
        improvements.push(format!(
            "{LIB_ALIASES}: allowlisted alias `{stmt}` is no longer in src/lib.rs; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {LIB_ALIASES}`"
        ));
    }
    Ok((failures, improvements))
}

pub fn tighten_lib_aliases(root: &str) -> Result<(), String> {
    let path = py::join(root, LIB_ALIASES);
    if !path.is_file() {
        return Err(format!("{LIB_ALIASES}: file not found"));
    }
    load_lib_aliases(root)?;
    let ws = Workspace::new(root)?;
    let found: BTreeSet<String> = ws
        .sources
        .get("src/lib.rs")
        .map(|lib| lib_uses(&lib.text).into_iter().map(|u| u.0).collect())
        .unwrap_or_default();
    let raw = read_text(&path)?;
    let mut out = String::new();
    for line in py::splitlines(&raw) {
        let stripped = py::strip(line);
        let keep = stripped.is_empty()
            || stripped.starts_with('#')
            || found.contains(&py::words(line.split('\t').next().unwrap_or("")).join(" "));
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    write_text(&path, &out)
}

type OwnerRows = (i64, BTreeMap<String, (String, Option<String>)>);

fn load_scripts_owners(root: &str) -> Result<Option<OwnerRows>, String> {
    let Some(rows) = tsv_rows(root, SCRIPTS_OWNERS)? else {
        return Ok(None);
    };
    let mut ceiling: Option<i64> = None;
    let mut out = BTreeMap::new();
    for (at, fields, line) in rows {
        if fields[0] == "ceiling" {
            if fields.len() != 2 || !is_digits(&fields[1]) {
                return Err(format!(
                    "{at}: expected `ceiling\\tN`, tab-separated; got {}",
                    repr(&line)
                ));
            }
            if ceiling.is_some() {
                return Err(format!("{at}: duplicate ceiling row"));
            }
            ceiling = Some(fields[1].parse().unwrap_or(0));
            continue;
        }
        if fields.len() == 3 && py::strip(&fields[2]) == "manual" {
            return Err(format!(
                "{at}: {} is run by hand; name the doc that tells a person to run it: `scripts/NAME\\tOWNER\\tmanual\\tDOC`",
                fields[0]
            ));
        }
        let (path, owner, consumer, doc) = match fields.len() {
            3 => (&fields[0], &fields[1], &fields[2], None),
            4 if fields[2] == "manual" => (&fields[0], &fields[1], &fields[2], Some(&fields[3])),
            _ => {
                return Err(format!(
                    "{at}: expected `scripts/NAME\\tOWNER\\tCONSUMER` or `scripts/NAME\\tOWNER\\tmanual\\tDOC`, tab-separated; got {}",
                    repr(&line)
                ));
            }
        };
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() != 2
            || parts[0] != "scripts"
            || parts[1].is_empty()
            || parts[1].starts_with('.')
        {
            return Err(format!(
                "{at}: expected a direct child of scripts/ (scripts/NAME); got {}",
                repr(path)
            ));
        }
        let (owner, consumer) = (py::strip(owner), py::strip(consumer));
        let doc = doc.map(|d| py::strip(d));
        if owner.is_empty() || consumer.is_empty() || doc.is_some_and(str::is_empty) {
            return Err(format!(
                "{at}: owner and consumer must be non-empty; got {}",
                repr(&line)
            ));
        }
        let consumer_file = if consumer == "manual" {
            doc.map(str::to_string)
        } else {
            Some(consumer.to_string())
        };
        if let Some(file) = &consumer_file
            && (file.starts_with('/') || file.split('/').any(|p| p == ".."))
        {
            return Err(format!(
                "{at}: consumer must be a repository-relative path; got {}",
                repr(file)
            ));
        }
        if out.contains_key(path) {
            return Err(format!("{at}: duplicate scripts/ owner row {}", repr(path)));
        }
        out.insert(path.clone(), (owner.to_string(), consumer_file));
    }
    match ceiling {
        Some(c) => Ok(Some((c, out))),
        None => Err(format!(
            "{SCRIPTS_OWNERS}: missing required `ceiling\\tN` row"
        )),
    }
}

fn scripts_entries(root: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Ok(entries) = std::fs::read_dir(py::join(root, "scripts")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with('.') && name != "__pycache__" {
                out.insert(format!("scripts/{name}"), name);
            }
        }
    }
    out
}

pub fn scripts_owners(root: &str) -> Outcome {
    let Some((ceiling, rows)) = load_scripts_owners(root)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let entries = scripts_entries(root);
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    let count = entries.len() as i64;
    if count > ceiling {
        failures.push(format!(
            "scripts/ has {count} entries, {ceiling} allowed; fold new tooling into an existing script or retire one before adding to scripts/"
        ));
    } else if count < ceiling {
        improvements.push(format!(
            "{SCRIPTS_OWNERS}: scripts/ has {count} entries, ceiling {ceiling}; run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {SCRIPTS_OWNERS}`"
        ));
    }
    for path in entries.keys().filter(|p| !rows.contains_key(*p)) {
        failures.push(format!("{path}: no owner row; add it to {SCRIPTS_OWNERS} with its owner and the file that runs it"));
    }
    for path in rows.keys().filter(|p| !entries.contains_key(*p)) {
        failures.push(format!(
            "{SCRIPTS_OWNERS}: {path} does not exist; remove its row and lower the ceiling"
        ));
    }
    let mut cache: HashMap<String, String> = HashMap::new();
    for (path, name) in entries.iter().filter(|e| rows.contains_key(e.0)) {
        let Some(consumer) = &rows[path].1 else {
            continue;
        };
        let fix =
            format!("point {SCRIPTS_OWNERS} to the file that runs it or delete the unused script");
        if consumer == path || consumer.starts_with(&format!("{path}/")) {
            failures.push(format!(
                "{path}: consumer {consumer} cannot be inside {path}; point {SCRIPTS_OWNERS} to an external caller"
            ));
            continue;
        }
        let full = py::join(root, consumer);
        if !full.is_file() {
            failures.push(format!("{path}: consumer {consumer} does not exist; {fix}"));
            continue;
        }
        if !cache.contains_key(consumer) {
            cache.insert(consumer.clone(), read_lossy(&full)?);
        }
        if !cache[consumer].contains(name.as_str()) {
            failures.push(format!(
                "{path}: consumer {consumer} does not mention {name}; {fix}"
            ));
        }
    }
    Ok((failures, improvements))
}

pub fn tighten_scripts_owners(root: &str) -> Result<(), String> {
    let Some((ceiling, _)) = load_scripts_owners(root)? else {
        return Err(format!("{SCRIPTS_OWNERS}: file not found"));
    };
    let new = ceiling.min(scripts_entries(root).len() as i64);
    rewrite_rows(root, SCRIPTS_OWNERS, |row| {
        Ok(if row.split('\t').next() == Some("ceiling") {
            format!("ceiling\t{new}")
        } else {
            row.to_string()
        })
    })
}

pub const WALL_CLOCK_RULE: PatternRule = PatternRule {
    owners: &["src/time/"],
    table: Some(WALL_CLOCK),
    label: "wall-clock call",
    fix: "Use langspan::time::clock::BootMs::now() for deadlines and elapsed time on this machine, UnixMs::now() for Unix time shown to people or persisted, and Store::anchored_now_ms to compare with event times",
};

pub const STDOUT_RULE: PatternRule = PatternRule {
    owners: &["src/cli/"],
    table: Some(STDOUT),
    label: "stdout output",
    fix: "Write logs to stderr with crate::text::log_line::log_json for a JSON record or log_text for a plain line, and keep stdout for CLI and protocol output under src/cli/",
};

fn wall_clock_re() -> &'static crate::py::Re {
    re!(r"\b(?:SystemTime\s*::\s*now\s*\(|UNIX_EPOCH\b|wall_now_ms\s*\(|clock\s*::\s*now_ms\s*\()")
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
    let outbound =
        re!(r"\bTcpStream\s*::\s*connect(?:_timeout)?\s*\(|\bUdpSocket\b|\bToSocketAddrs\b");
    let server = re!(r"\b(?:TcpListener|TcpStream)\b");
    let first = PatternRule {
        owners: &[],
        table: None,
        label: "outbound network socket API",
        fix: "Remove outbound network or datagram socket calls; LangSpan makes no telemetry or undocumented network calls",
    };
    let second = PatternRule {
        owners: &["src/dashboard.rs", "src/daemon/websocket.rs"],
        table: None,
        label: "network socket API",
        fix: "Keep TCP listeners inside the documented loopback servers (src/dashboard.rs, src/daemon/websocket.rs)",
    };
    let mut failures = Vec::new();
    for (re, rule) in [(outbound, first), (server, second)] {
        let uses = pattern_uses(ws.iter(), &regex_starts(re), rule.owners);
        failures.extend(pattern_check(&ws.root, &uses, &rule)?.0);
    }
    Ok((failures, Vec::new()))
}

type Method = fn(&Source) -> usize;

const CEILINGS: [(&str, Method, &str, &str, bool); 2] = [
    (
        STRING_ERRORS,
        Source::string_errors,
        "`Result<_, String>` signatures",
        "Return a typed error instead of String",
        true,
    ),
    (
        STR_IDS,
        Source::str_ids,
        "signatures with a `&str` ID parameter",
        "Take &WorkspaceId or &SessionId instead",
        false,
    ),
];

pub fn ceilings(ws: &Workspace) -> Outcome {
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for (name, method, what, how, all_crates) in CEILINGS {
        let allowed = load_crate_rows(&ws.root, name)?;
        let mut totals: BTreeMap<&str, Vec<(&String, usize)>> = BTreeMap::new();
        for (path, source) in ws.sorted() {
            totals
                .entry(ws.crate_of(path))
                .or_default()
                .push((path, method(source)));
        }
        for (krate, counts) in totals {
            if !all_crates && !allowed.contains_key(krate) {
                continue;
            }
            let actual: usize = counts.iter().map(|c| c.1).sum();
            let (actual, base) = (actual as i64, allowed.get(krate).copied().unwrap_or(0));
            if actual > base {
                let files: Vec<String> = counts
                    .iter()
                    .filter(|c| c.1 > 0)
                    .map(|(p, n)| format!("{p} {n}"))
                    .collect();
                failures.push(format!(
                    "crate {krate}: {actual} {what}, baseline {base}, {} more; in: {}. {how}",
                    actual - base,
                    files.join(", ")
                ));
            } else if actual < base {
                improvements.push(format!(
                    "crate {krate}: {actual} {what}, baseline {base}; set its row in {name} to {actual} or run `cargo run --release --locked --manifest-path tools/gate-checks/Cargo.toml -- ratchets --tighten {name}`"
                ));
            }
        }
    }
    Ok((failures, improvements))
}

pub fn tighten_ceiling(root: &str, name: &str) -> Result<(), String> {
    let full = py::join(root, name);
    if !full.is_file() {
        return Err(format!("{name}: file not found"));
    }
    let caps = load_crate_rows(root, name)?;
    let ws = Workspace::new(root)?;
    let method = CEILINGS
        .iter()
        .find(|c| c.0 == name)
        .map_or(Source::string_errors as Method, |c| c.1);
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for (path, source) in ws.iter() {
        *counts.entry(ws.crate_of(path).to_string()).or_default() += method(source) as i64;
    }
    rewrite_rows(root, name, |row| {
        let krate = row.split('\t').next().unwrap_or("");
        let cap = caps.get(krate).ok_or_else(|| key_error(krate))?;
        Ok(format!(
            "{krate}\t{}",
            cap.min(counts.get(krate).unwrap_or(&0))
        ))
    })
}
