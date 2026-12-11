use crate::paths::normpath;
use crate::{py, re};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const CATALOG: &str = "docs/engineering/catalog.md";
const SOURCES: &str = "docs/engineering/sources.md";
const COVERAGE: &str = "docs/engineering/coverage.md";
const SKILLS: &str = ".agents/skills";
const CLAUDE_SKILLS: &str = ".claude/skills";
const CASES: &str = "benchmarks/skills/cases.json";
const EXAMPLES: &str = "docs/engineering/examples.md";
const SECTIONS: [&str; 8] = [
    "## Load",
    "## Protect first",
    "## Method",
    "## Tools",
    "## Examples",
    "## Evidence and acceptance",
    "## Continue, stop or escalate",
    "## Failure modes",
];
const REQUIRED: &str = "
    UX-001 UX-002 UX-003 UX-004 UX-005 UX-006 UX-007 UX-008 SYS-001 SYS-002
    SYS-003 VER-001 EXE-001 EXE-002 EXE-003 EXE-004 EXE-005 EXE-006 EXE-007 EXE-008
    EXE-009 EXE-010 EXE-011 EXE-012 EXE-013 VER-002 VER-003 VER-004 VER-005 VER-006
    VER-007 VER-008 VER-009 VER-010 VER-011 VER-012 DES-001 DES-002 DES-003 DES-004
    DES-005 DES-006 DES-007 DES-008 DES-009 DES-010 DES-011 DES-012 DES-013 DES-014
    DES-015 DES-016 DES-017 DES-018 DES-019 DES-020 REV-001 REV-002 REV-003 REV-004
    REV-005 REV-006 REV-007 REV-008 REV-009 REV-010 TUI-001 TUI-002 TUI-003 TUI-004
    TUI-005 TUI-006 STO-001 PAR-001 PAR-002 PAR-003 PAR-004 PAR-005 PAR-006 PAR-007
    PAR-008 PAR-009 PAR-010 PAR-011 PAR-012 PAR-013 PAR-014 PAR-015 PAR-016 ORG-001
    ORG-002 ORG-003 ORG-004 ORG-005 ORG-006 ORG-007 ORG-008 ORG-009 ORG-010 ORG-011
    ORG-012 ORG-013 ORG-014 ORG-015 ORG-016
";
const PLAYBOOKS: [&str; 13] = [
    "PB-PERF",
    "PB-SIMPLIFY",
    "PB-REGRESS",
    "PB-CONCUR",
    "PB-EQUIV",
    "PB-ASSURE",
    "PB-DELIVERY",
    "PB-TUI",
    "PB-UX",
    "PB-WEB",
    "PB-STORY",
    "PB-VALUE",
    "PB-SCALE",
];
const SPEC_KEYS: [&str; 6] = [
    "name",
    "description",
    "license",
    "compatibility",
    "metadata",
    "allowed-tools",
];
const MAX_SKILL_BYTES: usize = 20000;
const MAX_SKILL_LINES: usize = 500;
const HERE: &str = "tools/gate-checks/src/cmd/knowledge_check.rs";

fn read(root: &str, rel: &str) -> Result<String, String> {
    py::read_text(&py::join(root, rel))
}

fn cells_of(line: &str) -> Vec<String> {
    py::strip(line)
        .trim_matches('|')
        .split(" | ")
        .map(|c| py::strip(c).to_string())
        .collect()
}

fn table(text: &str, heading: &str) -> Vec<Vec<String>> {
    let lines = py::splitlines(text);
    let Some(start) = lines.iter().position(|l| *l == heading) else {
        return Vec::new();
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in &lines[start + 1..] {
        if line.starts_with("## ") {
            break;
        }
        if !line.starts_with("| ") {
            if !rows.is_empty() {
                break;
            }
            continue;
        }
        let cells = cells_of(line);
        if cells[0].chars().all(|c| c == '-' || c == ' ') {
            continue;
        }
        rows.push(cells);
    }
    rows.into_iter().skip(1).collect()
}

fn slug(heading: &str) -> String {
    let lowered = py::strip(heading).to_lowercase();
    lowered
        .chars()
        .filter(|&c| py::is_word(c) || c == '-' || c == ' ')
        .collect::<String>()
        .replace(' ', "-")
}

fn anchors(text: &str) -> BTreeSet<String> {
    py::splitlines(text)
        .into_iter()
        .filter(|l| l.starts_with('#'))
        .map(|l| slug(l.trim_start_matches('#')))
        .collect()
}

fn ids_in(text: &str) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = py::finds(re!(r"\b([A-Z]{2,3}-\d{3})\b"), text, 0)
        .iter()
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect();
    for c in py::finds(
        re!(r"\b([A-Z]{2,3})-(\d{3}) to ([A-Z]{2,3})-(\d{3})\b"),
        text,
        0,
    ) {
        let group = |i: usize| c.get(i).map_or("", |m| m.as_str());
        if group(1) != group(3) {
            continue;
        }
        let (Ok(a), Ok(b)) = (group(2).parse::<u32>(), group(4).parse::<u32>()) else {
            continue;
        };
        for n in a..=b {
            found.insert(format!("{}-{n:03}", group(1)));
        }
    }
    found
}

fn frontmatter(text: &str) -> Option<(Vec<(String, String)>, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---\n")?;
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in py::splitlines(&rest[..end]) {
        if line.contains(':') && !line.starts_with(' ') {
            let (key, value) = line.split_once(':').unwrap_or((line, ""));
            let (key, value) = (py::strip(key).to_string(), py::strip(value).to_string());
            match fields.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => fields.push((key, value)),
            }
        }
    }
    Some((fields, &rest[end + 5..]))
}

fn principle_rows(text: &str) -> BTreeMap<String, String> {
    let mut rows = BTreeMap::new();
    for line in py::splitlines(text) {
        if line.starts_with("| ") && !line.starts_with("| ---") {
            let cells = cells_of(line);
            let last = cells.last().cloned().unwrap_or_default();
            rows.entry(cells[0].clone()).or_insert(last);
        }
    }
    rows
}

fn code_spans(cell: &str) -> impl Iterator<Item = &str> {
    cell.split('`').skip(1).step_by(2)
}

fn checks_named(root: &str, cell: &str) -> Vec<String> {
    if cell.starts_with("Convention:") {
        return Vec::new();
    }
    code_spans(cell)
        .filter(|s| {
            !s.contains(' ')
                && re!(r"(^|/)tests/.*\.rs$").is_match(s)
                && py::join(root, s).is_file()
        })
        .map(str::to_string)
        .collect()
}

fn criterion_is_valid(root: &str, cell: &str) -> bool {
    if let Some(rest) = cell.strip_prefix("Convention:") {
        return !py::strip(rest).is_empty();
    }
    for token in code_spans(cell) {
        if token.is_empty() || token.contains(' ') || token.starts_with('/') {
            continue;
        }
        let norm = normpath(token);
        if norm == "." || norm.starts_with("..") || norm == ".git" || norm.starts_with(".git/") {
            continue;
        }
        if py::join(root, &norm).is_file() {
            return true;
        }
    }
    false
}

fn repr_list(items: &[String]) -> String {
    let shown: Vec<String> = items.iter().map(|s| py::repr(s)).collect();
    format!("[{}]", shown.join(", "))
}

fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn relpath(path: &str, start: &str) -> String {
    let path = normpath(path);
    let start = normpath(start);
    let path: Vec<&str> = path.split('/').collect();
    let start: Vec<&str> = start.split('/').collect();
    let common = path.iter().zip(&start).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; start.len() - common];
    parts.extend(&path[common..]);
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

struct Principle {
    id: String,
    name: String,
    page: String,
    anchor: String,
}

fn json_list(case: &serde_json::Value, key: &str) -> Vec<String> {
    case.get(key)
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn islink_to(path: &Path, target: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
        && std::fs::read_link(path).is_ok_and(|t| t.to_string_lossy() == target)
}

fn listdir(path: &Path) -> Vec<String> {
    std::fs::read_dir(path)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn run(root: &str, write: bool) -> Result<Vec<String>, String> {
    let mut errors: Vec<String> = Vec::new();
    let catalog = read(root, CATALOG)?;
    let sources = read(root, SOURCES)?;
    let examples: BTreeSet<String> = table(&read(root, EXAMPLES)?, "## Good and bad examples")
        .into_iter()
        .filter(|cells| cells.len() == 3 && !cells[1].is_empty() && !cells[2].is_empty())
        .map(|cells| cells[0].clone())
        .collect();

    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let mut by_id: Vec<Principle> = Vec::new();
    let mut retired: Vec<(String, String)> = Vec::new();
    for cells in table(&catalog, "## Principles") {
        if cells.len() != 4 {
            errors.push(format!(
                "{CATALOG}: a principle row needs 4 cells: {}",
                repr_list(&cells)
            ));
            continue;
        }
        let (pid, name, defined, source) = (&cells[0], &cells[1], &cells[2], &cells[3]);
        if !re!(r"^[A-Z]{2,3}-\d{3}\z").is_match(pid) {
            errors.push(format!("{CATALOG}: malformed ID {}", py::repr(pid)));
        }
        if seen_ids.contains(pid) {
            errors.push(format!("{CATALOG}: duplicate ID {pid}"));
        }
        if seen_names.contains(name) {
            errors.push(format!(
                "{CATALOG}: duplicate principle name {}",
                py::repr(name)
            ));
        }
        seen_ids.insert(pid.clone());
        seen_names.insert(name.clone());
        if defined.to_lowercase().starts_with("superseded") {
            match re!(r"^Superseded by ([A-Z]{2,3}-\d{3})\z").captures(defined) {
                Some(found) => {
                    let to = found.get(1).map_or("", |m| m.as_str()).to_string();
                    match retired.iter_mut().find(|(p, _)| p == pid) {
                        Some(slot) => slot.1 = to,
                        None => retired.push((pid.clone(), to)),
                    }
                }
                None => errors.push(format!(
                    "{CATALOG}: {pid} is superseded and must name its replacement ID as 'Superseded by ID'; update the row in {CATALOG}"
                )),
            }
            continue;
        }
        if !examples.contains(pid) {
            errors.push(format!("{EXAMPLES}: {pid} needs a good and a bad example"));
        }
        let Some(link) = re!(r"\[([^\]]+)\]\(([^)]+)\)").captures(defined) else {
            errors.push(format!("{CATALOG}: {pid} has no link to its definition"));
            continue;
        };
        let target = link.get(2).map_or("", |m| m.as_str());
        let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
        let rel = normpath(&format!("{}/{path}", dirname(CATALOG)));
        if !py::join(root, &rel).is_file() {
            errors.push(format!("{CATALOG}: {pid} links to a missing file {rel}"));
            continue;
        }
        let page = read(root, &rel)?;
        if !anchor.is_empty() && !anchors(&page).contains(anchor) {
            errors.push(format!(
                "{CATALOG}: {pid} links to a missing heading {rel}#{anchor}"
            ));
        }
        if !(page.contains(&format!("| {name} |"))
            || page.contains(&format!("**{name}.**"))
            || page.contains(&format!("**{name}**")))
        {
            errors.push(format!(
                "{CATALOG}: {pid} {} isn't defined in {rel}",
                py::repr(name)
            ));
        }
        if !sources.contains(&format!("| {source} |")) {
            errors.push(format!(
                "{CATALOG}: {pid} cites {source}, which isn't in {SOURCES}"
            ));
        }
        let principle = Principle {
            id: pid.clone(),
            name: name.clone(),
            page: rel,
            anchor: anchor.to_string(),
        };
        match by_id.iter_mut().find(|p| p.id == *pid) {
            Some(slot) => *slot = principle,
            None => by_id.push(principle),
        }
    }
    let active: BTreeSet<&str> = by_id.iter().map(|p| p.id.as_str()).collect();
    let retired_map: BTreeMap<&str, &str> = retired
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();

    for (pid, to) in &retired {
        let mut visited = BTreeSet::new();
        let mut target = pid.as_str();
        while let Some(next) = retired_map.get(target) {
            if !visited.insert(target) {
                break;
            }
            target = next;
        }
        if !active.contains(target) {
            errors.push(format!(
                "{CATALOG}: {pid} is superseded by {to}, whose replacement chain does not end at an active principle (stopped at {target}); point it to an active ID in {CATALOG}"
            ));
        }
    }

    let required: Vec<&str> = REQUIRED.split_whitespace().collect();
    for pid in &required {
        if !seen_ids.contains(*pid) {
            errors.push(format!("{CATALOG}: principle {pid} disappeared; IDs are never deleted or reused, so restore its row and mark it superseded instead"));
        }
    }
    for pid in &seen_ids {
        if !required.contains(&pid.as_str()) {
            errors.push(format!("{CATALOG}: principle {pid} isn't in REQUIRED in {HERE}; append it there so it can't be deleted later"));
        }
    }

    let mut listed: Vec<(String, String)> = Vec::new();
    for cells in table(&catalog, "## Skills")
        .into_iter()
        .filter(|c| c.len() >= 2)
    {
        match listed.iter_mut().find(|(k, _)| *k == cells[0]) {
            Some(slot) => slot.1 = cells[1].clone(),
            None => listed.push((cells[0].clone(), cells[1].clone())),
        }
    }
    for pb in PLAYBOOKS {
        if !listed.iter().any(|(_, v)| v == pb) {
            errors.push(format!("{CATALOG}: playbook {pb} has no skill"));
        }
    }
    let listed_names: BTreeSet<&str> = listed.iter().map(|(k, _)| k.as_str()).collect();

    let skill_dir = py::join(root, SKILLS);
    let mut present: Vec<String> = if skill_dir.is_dir() {
        listdir(&skill_dir)
            .into_iter()
            .filter(|d| skill_dir.join(d).is_dir())
            .collect()
    } else {
        Vec::new()
    };
    present.sort();
    let present_set: BTreeSet<&str> = present.iter().map(String::as_str).collect();
    for name in present_set.difference(&listed_names) {
        errors.push(format!(
            "{SKILLS}/{name}: not in the catalog's skills table"
        ));
    }
    for name in listed_names.difference(&present_set) {
        errors.push(format!("catalog names skill {name} but {SKILLS}/{name}/SKILL.md is missing; add the skill or remove it from the catalog"));
    }

    let mut carried: BTreeMap<String, Vec<String>> =
        by_id.iter().map(|p| (p.id.clone(), Vec::new())).collect();
    for name in &present {
        let rel = format!("{SKILLS}/{name}/SKILL.md");
        let path = py::join(root, &rel);
        if !path.is_file() {
            errors.push(format!("{rel}: missing"));
            continue;
        }
        let text = read(root, &rel)?;
        let Some((fields, body)) = frontmatter(&text) else {
            errors.push(format!("{rel}: no frontmatter"));
            continue;
        };
        let field = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        let mut unknown: Vec<String> = fields
            .iter()
            .map(|(k, _)| k.clone())
            .filter(|k| !SPEC_KEYS.contains(&k.as_str()))
            .collect();
        unknown.sort();
        if !unknown.is_empty() {
            errors.push(format!(
                "{rel}: keys outside the Agent Skills specification: {}",
                repr_list(&unknown)
            ));
        }
        if field("name") != Some(name.as_str())
            || !re!(r"^[a-z0-9]+(-[a-z0-9]+)*\z").is_match(name)
            || name.chars().count() > 64
        {
            errors.push(format!("{rel}: name must be lowercase-hyphenated, at most 64 characters and match its directory"));
        }
        if name.contains("claude") || name.contains("anthropic") {
            errors.push(format!(
                "{rel}: a name may not contain a host's reserved word"
            ));
        }
        let desc = field("description").unwrap_or("");
        let length = desc.chars().count();
        if !(1..=1024).contains(&length) || desc.contains('<') || desc.contains('>') {
            errors.push(format!(
                "{rel}: description must be 1-1024 characters with no angle brackets"
            ));
        }
        if desc.contains(": ")
            || desc.contains(" #")
            || desc.ends_with(':')
            || desc
                .chars()
                .next()
                .is_some_and(|c| "!&*-?{}[],#|>@`\"'%".contains(c))
        {
            errors.push(format!("{rel}: description must be a plain YAML scalar on one line, without \": \" or \" #\""));
        }
        if !desc.contains("Use when") {
            errors.push(format!(
                "{rel}: description must say when to use the skill (\"Use when ...\")"
            ));
        }
        for section in SECTIONS {
            if !body.contains(&format!("\n{section}\n")) {
                errors.push(format!("{rel}: missing the section \"{}\"", &section[3..]));
            }
        }
        if text.len() > MAX_SKILL_BYTES || text.matches('\n').count() > MAX_SKILL_LINES {
            errors.push(format!("{rel}: over {MAX_SKILL_BYTES} bytes or {MAX_SKILL_LINES} lines; move detail to references/"));
        }
        for link in py::finds(re!(r"\[([^\]]+)\]\(([^)]+)\)"), body, 0) {
            let target = link.get(2).map_or("", |m| m.as_str());
            if target.contains("://") {
                continue;
            }
            let tpath = target.split('#').next().unwrap_or("");
            let base = path.parent().unwrap_or(Path::new(""));
            if !tpath.is_empty() && !base.join(tpath).exists() {
                errors.push(format!("{rel}: broken link {target}"));
            }
        }
        let named = ids_in(body);
        for pid in named.difference(&seen_ids) {
            errors.push(format!("{rel}: names {pid}, which isn't in the catalog"));
        }
        for pid in &named {
            if let Some(list) = carried.get_mut(pid) {
                list.push(name.clone());
            }
        }
        let link = py::join(root, CLAUDE_SKILLS).join(name);
        if !islink_to(&link, &format!("../../{SKILLS}/{name}")) {
            errors.push(format!(
                "{CLAUDE_SKILLS}/{name}: must be a link to ../../{SKILLS}/{name}"
            ));
        }
    }
    let claude_dir = py::join(root, CLAUDE_SKILLS);
    if claude_dir.is_dir() {
        let mut extra: Vec<String> = listdir(&claude_dir)
            .into_iter()
            .filter(|n| !present_set.contains(n.as_str()))
            .collect();
        extra.sort();
        for name in extra {
            errors.push(format!(
                "{CLAUDE_SKILLS}/{name}: no skill of that name in {SKILLS}"
            ));
        }
    }

    for cells in table(&catalog, "## Routing") {
        if cells.len() != 3 {
            errors.push(format!(
                "{CATALOG}: a routing row needs 3 cells: {}",
                repr_list(&cells)
            ));
            continue;
        }
        let mut skills = vec![cells[1].clone()];
        skills.extend(cells[2].split(',').map(|s| py::strip(s).to_string()));
        for skill in skills {
            if !skill.is_empty() && !present_set.contains(skill.as_str()) {
                errors.push(format!("{CATALOG}: routing names a missing skill {skill}; add the skill or change the routing row"));
            }
        }
    }

    for p in &by_id {
        if carried.get(&p.id).is_none_or(Vec::is_empty) {
            errors.push(format!("{}: no skill carries this principle", p.id));
        }
    }

    let mut routed: BTreeMap<String, Vec<String>> =
        by_id.iter().map(|p| (p.id.clone(), Vec::new())).collect();
    let mut evaluated = routed.clone();
    let cases: serde_json::Value =
        serde_json::from_str(&read(root, CASES)?).map_err(|e| format!("{CASES}: {e}"))?;
    let mut case_ids = BTreeSet::new();
    let empty = Vec::new();
    for case in cases
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .unwrap_or(&empty)
    {
        let cid = case.get("id").map_or_else(String::new, |v| {
            v.as_str().map_or_else(|| v.to_string(), str::to_string)
        });
        if !case_ids.insert(cid.clone()) {
            errors.push(format!("{CASES}: duplicate case {cid}"));
        }
        let mut skills = json_list(case, "expect");
        skills.extend(json_list(case, "also"));
        for skill in skills {
            if !present_set.contains(skill.as_str()) {
                errors.push(format!("{CASES}: {cid} names a missing skill {skill}"));
            }
        }
        let behavior = case.get("kind").and_then(serde_json::Value::as_str) == Some("behavior");
        for pid in json_list(case, "principles") {
            if retired_map.contains_key(pid.as_str()) {
                continue;
            }
            if !active.contains(pid.as_str()) {
                errors.push(format!(
                    "{CASES}: {cid} names {pid}, which isn't in the catalog"
                ));
            } else if behavior {
                evaluated.entry(pid).or_default().push(cid.clone());
            } else {
                routed.entry(pid).or_default().push(cid.clone());
            }
        }
    }

    let mut lines: Vec<String> = [
        "# Coverage of the engineering knowledge",
        "",
        "Generated by `python3 -I -B scripts/knowledge-check.py` from the",
        "[catalog](catalog.md), the principles' pages, the skills and the",
        "[evaluation cases](../../benchmarks/skills/README.md). Don't edit it by hand.",
        "",
        "For each principle the matrix shows where it is defined, which skills",
        "carry it, where its acceptance criterion runs and which evaluation cases",
        "exercise it. \"Test\" names the suite where the criterion can be exercised;",
        "the suite doesn't necessarily enforce the whole principle. \"Review\" means",
        "a person or an independent agent holds it, for the reason its definition",
        "gives. A routing case checks that an objective loads the skill; a",
        "behavior case grades what the agent then did.",
        "",
        "| ID | Principle | Skills | Acceptance criterion runs in | Routing cases | Behavior cases |",
        "| --- | --- | --- | --- | --- | --- |",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let mut pages: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let (mut checked, mut evaluated_count, mut routed_count) = (0, 0, 0);
    for p in &by_id {
        if !pages.contains_key(&p.page) {
            pages.insert(p.page.clone(), principle_rows(&read(root, &p.page)?));
        }
        let row_map = &pages[&p.page];
        let cell = row_map.get(&p.name).cloned().unwrap_or_default();
        if row_map.contains_key(&p.name) && !criterion_is_valid(root, &cell) {
            errors.push(format!(
                "{}: {}: its criterion names no existing check and isn't marked Convention:; name the file that enforces it or start with \"Convention: <why a person must judge it>\"",
                p.page, p.name
            ));
        }
        let named = checks_named(root, &cell);
        let enforced = if named.is_empty() {
            "review".to_string()
        } else {
            checked += 1;
            let shown: Vec<String> = named.iter().map(|c| format!("`{c}`")).collect();
            format!("test: {}", shown.join(", "))
        };
        let evaluated_here = &evaluated[&p.id];
        let routed_here = &routed[&p.id];
        if !evaluated_here.is_empty() {
            evaluated_count += 1;
        }
        if !routed_here.is_empty() {
            routed_count += 1;
        }
        let skills: BTreeSet<&String> = carried[&p.id].iter().collect();
        let skills: Vec<&str> = skills.into_iter().map(String::as_str).collect();
        let or_none = |items: Vec<&str>| {
            if items.is_empty() {
                "none".to_string()
            } else {
                items.join(", ")
            }
        };
        lines.push(format!(
            "| {} | [{}]({}#{}) | {} | {enforced} | {} | {} |",
            p.id,
            p.name,
            relpath(&p.page, "docs/engineering"),
            p.anchor,
            or_none(skills),
            or_none(routed_here.iter().map(String::as_str).collect()),
            or_none(evaluated_here.iter().map(String::as_str).collect()),
        ));
    }
    let total = by_id.len();
    let carried_count = carried.values().filter(|v| !v.is_empty()).count();
    lines.push(String::new());
    lines.push(format!(
        "Of {total} principles, {total} are defined with examples, {carried_count} are carried by a skill, {checked} have an acceptance criterion that runs in a test suite, {routed_count} are named by a routing case and {evaluated_count} by a behavior case."
    ));
    lines.push(String::new());
    let generated = lines.join("\n");
    let out = py::join(root, COVERAGE);
    let current = if out.exists() {
        py::read_text(&out)?
    } else {
        String::new()
    };
    if generated != current {
        if write {
            py::write_text(&out, &generated)?;
        } else {
            errors.push(format!(
                "{COVERAGE}: out of date; run bash scripts/gate-checks.sh knowledge-check"
            ));
        }
    }
    Ok(errors)
}

pub fn main(args: &[String]) -> i32 {
    let write = !args.iter().any(|a| a == "--check");
    let rest: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let root = rest.first().map_or(".", |r| r.as_str());
    if !Path::new(root).is_dir() {
        eprintln!("knowledge-check: {root} is not a directory; pass the repository root");
        return 2;
    }
    if !py::join(root, CATALOG).is_file() {
        if std::fs::symlink_metadata(py::join(root, SKILLS)).is_ok() {
            eprintln!(
                "knowledge-check: {SKILLS} exists but {CATALOG} is missing; restore the catalog or remove the skills"
            );
            return 1;
        }
        println!(
            "knowledge-check: no {CATALOG} and no {SKILLS}, so no engineering knowledge to check"
        );
        return 0;
    }
    match run(root, write) {
        Ok(errors) if errors.is_empty() => {
            println!("knowledge-check: clean");
            0
        }
        Ok(errors) => {
            for e in errors {
                eprintln!("knowledge-check: {e}");
            }
            1
        }
        Err(e) => {
            eprintln!("knowledge-check: {e}");
            1
        }
    }
}
