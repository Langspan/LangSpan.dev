use super::filters::{self, NEXTEST_CONFIG};
use super::git::{self, Fail, R};
use super::literals::{self, LiteralUpdate};
use super::model::{Func, Guard, Hit, Model, Side, cfg_value};
use crate::py;
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum RemovedFunction {
    Test(std::sync::Arc<str>),
    Helper,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub line: String,
    pub kind: String,
    pub path: String,
    pub detail: String,
    pub literal_update: Option<LiteralUpdate>,
    pub removed_function: Option<RemovedFunction>,
}

pub fn finding(kind: &str, path: &str, detail: &str) -> Finding {
    let line = match kind {
        "removed_test" => format!("removed test in {path}: {detail}"),
        "removed_assertion" => format!("removed assertion in {path}: {detail}"),
        "new_ignore_marker" => format!("new ignore marker in {path}"),
        "new_cfg_gate" => format!("new cfg gate on test in {path}: {detail}"),
        "renamed_into_quarantine" => {
            format!("renamed test in {path} is listed in the quarantine {detail}")
        }
        "renamed_into_filter" => {
            format!("renamed test in {path} matches a name filter in {NEXTEST_CONFIG}: {detail}")
        }
        _ => detail.to_string(),
    };
    Finding {
        line,
        kind: kind.into(),
        path: path.into(),
        detail: detail.into(),
        literal_update: None,
        removed_function: None,
    }
}

fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("{e}"))
}

pub(super) static TEST_PATH: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(^|/)(tests/|fuzz/)|(^|/)tests?\.rs$|_tests?\.rs$"));
static GOLDEN: LazyLock<Regex> = LazyLock::new(|| rx(r"(^|/)tests/golden/"));
static SELECTION: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"^(\.github/workflows/|\.config/nextest\.toml$|scripts/check\.sh$",
        r"|scripts/ci-test-times\.tsv$|scripts/ci-changes\.sh$|(.+/)?\.gitattributes$)"
    ))
});
static CRATE_DIR: LazyLock<Regex> =
    LazyLock::new(|| rx(r"^(?:.*?/)?(?:src|tests|benches|examples)/"));

pub fn file_findings(since: &str, head: Option<&str>) -> R<Vec<Finding>> {
    let mut args = vec![
        "diff",
        "--name-status",
        "-z",
        "-M",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        since,
    ];
    args.extend(head);
    let raw = git::git(&args)?;
    let tokens: Vec<&str> = raw.split('\0').collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < tokens.len() && !tokens[index].is_empty() {
        let status = tokens[index];
        index += 1;
        let paths: Vec<&str> = if status.starts_with('R') || status.starts_with('C') {
            if index + 1 >= tokens.len() {
                break;
            }
            index += 2;
            vec![tokens[index - 2], tokens[index - 1]]
        } else {
            if index >= tokens.len() {
                break;
            }
            index += 1;
            vec![tokens[index - 1]]
        };
        let path = paths[paths.len() - 1];
        let first = paths[0];
        if status.starts_with('D') && TEST_PATH.is_match(first) {
            out.push(finding(
                "deleted_test_file",
                first,
                &format!("deleted test file: {first}"),
            ));
        } else if status.starts_with('R') && TEST_PATH.is_match(first) {
            let detail = format!("{first} -> {path}");
            out.push(Finding {
                line: format!("renamed test file: {detail}"),
                kind: "renamed_test_file".into(),
                path: first.into(),
                detail,
                literal_update: None,
                removed_function: None,
            });
        }
        if GOLDEN.is_match(path) && !status.starts_with('A') {
            out.push(finding(
                "changed_golden_file",
                path,
                &format!("changed golden file: {path}"),
            ));
        }
        if SELECTION.is_match(path) {
            out.push(finding(
                "changed_ci_or_selection",
                path,
                &format!("changed CI or test selection: {path}"),
            ));
        } else if SELECTION.is_match(first) {
            out.push(finding(
                "changed_ci_or_selection",
                first,
                &format!("changed CI or test selection: {first}"),
            ));
        }
    }
    Ok(out)
}

fn subset(small: &[Guard], big: &[Guard]) -> bool {
    small.iter().all(|g| big.contains(g))
}

fn sig_name(sig: &str) -> &str {
    let s = sig.trim_start_matches('.');
    s.rsplit_once('/').map_or(s, |p| p.0)
}

pub fn settle(f: &mut Func, user: &HashSet<String>, side: &HashSet<String>) {
    let fix = |guards: &[Guard]| -> Vec<Guard> {
        guards
            .iter()
            .filter(|g| {
                let k = g[0].as_str();
                !(k == "runs" || k == "eager")
                    || g[1..].iter().any(|s| user.contains(s))
                    || (k == "eager" && side.contains(&format!("{}!", g[1])))
            })
            .map(|g| match g[0].as_str() {
                "runs" => {
                    let mut out = vec!["closure".to_string()];
                    out.extend(g[1..].iter().cloned());
                    out
                }
                "eager" => vec!["macro".into(), g[1].clone()],
                _ => g.clone(),
            })
            .collect()
    };
    for h in f.asserts.iter_mut().chain(f.calls.iter_mut()) {
        h.guards = fix(&h.guards);
    }
}

#[derive(Clone, Copy)]
enum DefRef {
    Old(usize),
    Extra(usize),
}

struct Defs {
    rev: String,
    compiled: HashSet<String>,
    side: Side,
    changed: HashSet<String>,
    scopes: Vec<String>,
    by_name: HashMap<String, Vec<DefRef>>,
    extra: Vec<Func>,
    searched: HashSet<String>,
    failed: BTreeSet<String>,
    user: Option<HashSet<String>>,
    macros: HashSet<String>,
}

impl Defs {
    fn new(
        rev: &str,
        old: &[Func],
        compiled: &HashSet<String>,
        side: &Side,
        changed: &[String],
    ) -> Defs {
        let scopes: BTreeSet<String> = changed
            .iter()
            .filter_map(|c| CRATE_DIR.find(c).map(|m| m.as_str().to_string()))
            .collect();
        let mut d = Defs {
            rev: rev.into(),
            compiled: compiled.clone(),
            side: side.clone(),
            changed: changed.iter().cloned().collect(),
            scopes: scopes.into_iter().collect(),
            by_name: HashMap::new(),
            extra: Vec::new(),
            searched: HashSet::new(),
            failed: BTreeSet::new(),
            user: None,
            macros: HashSet::new(),
        };
        for (i, f) in old.iter().enumerate() {
            if f.on && !f.test && !f.method {
                d.by_name
                    .entry(f.name.clone())
                    .or_default()
                    .push(DefRef::Old(i));
            }
        }
        d
    }

    fn get<'a>(&'a self, r: DefRef, old: &'a [Func]) -> &'a Func {
        match r {
            DefRef::Old(i) => &old[i],
            DefRef::Extra(i) => &self.extra[i],
        }
    }

    fn named<'a>(&'a self, name: &str, old: &'a [Func]) -> Vec<&'a Func> {
        self.by_name
            .get(name)
            .map(|refs| refs.iter().map(|r| self.get(*r, old)).collect())
            .unwrap_or_default()
    }

    fn find(&mut self, model: &mut Model, names: &HashSet<String>) -> R<()> {
        let names: BTreeSet<String> = names
            .iter()
            .filter(|n| {
                !self.by_name.contains_key(*n)
                    && !self.searched.contains(*n)
                    && !n.is_empty()
                    && n.chars().all(py::is_word)
            })
            .cloned()
            .collect();
        self.searched.extend(names.iter().cloned());
        if names.is_empty() || self.scopes.is_empty() {
            return Ok(());
        }
        let alternatives: Vec<&str> = names.iter().map(String::as_str).collect();
        let pattern = format!(
            "fn[[:space:]]+({})([^A-Za-z0-9_]|$)",
            alternatives.join("|")
        );
        let mut argv: Vec<String> = ["git", "--no-optional-locks", "grep", "-l", "-E"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        argv.push(pattern);
        argv.push(self.rev.clone());
        argv.push("--".into());
        argv.extend(self.scopes.iter().cloned());
        let result = git::run(&argv, None)?;
        if result.code != 0 && result.code != 1 {
            self.failed.extend(names);
            return Ok(());
        }
        let stdout = String::from_utf8_lossy(&result.stdout);
        let paths: BTreeSet<String> = py::splitlines(&stdout)
            .into_iter()
            .filter_map(|line| line.split_once(':').map(|p| p.1.to_string()))
            .filter(|p| !self.changed.contains(p))
            .collect();
        let wanted: Vec<String> = paths
            .into_iter()
            .filter(|p| p.ends_with(".rs") && self.compiled.contains(p))
            .collect();
        for mut f in model.summaries(&self.rev, &wanted)? {
            if names.contains(&f.name) {
                let on = self.side.state(&f.cfgs, false) != Some(false);
                if let Some(user) = &self.user {
                    settle(&mut f, user, &self.macros);
                }
                if on && !f.test && !f.method {
                    let name = f.name.clone();
                    self.extra.push(f);
                    self.by_name
                        .entry(name)
                        .or_default()
                        .push(DefRef::Extra(self.extra.len() - 1));
                }
            }
        }
        Ok(())
    }

    fn bearing(
        &mut self,
        model: &mut Model,
        old: &[Func],
        names: &HashSet<String>,
    ) -> R<HashSet<String>> {
        let mut graph: HashSet<String> = HashSet::new();
        let mut frontier: HashSet<String> = names.clone();
        for _ in 0..4 {
            self.find(model, &frontier)?;
            graph.extend(frontier.iter().cloned());
            let mut next = HashSet::new();
            for name in &frontier {
                for f in self.named(name, old) {
                    if f.asserts.is_empty() {
                        next.extend(f.calls.iter().map(|c| c.text.clone()));
                    }
                }
            }
            frontier = next.into_iter().filter(|n| !graph.contains(n)).collect();
            if frontier.is_empty() {
                break;
            }
        }
        let mut found: HashSet<String> = graph
            .iter()
            .filter(|n| self.named(n, old).iter().any(|f| !f.asserts.is_empty()))
            .cloned()
            .collect();
        loop {
            let grown: Vec<String> = graph
                .iter()
                .filter(|n| {
                    !found.contains(*n)
                        && self
                            .named(n, old)
                            .iter()
                            .any(|f| f.calls.iter().any(|c| found.contains(&c.text)))
                })
                .cloned()
                .collect();
            if grown.is_empty() {
                break;
            }
            found.extend(grown);
        }
        Ok(found.intersection(names).cloned().collect())
    }
}

fn same_test(f: &Func, g: &Func) -> bool {
    let ignored = |x: &Func| x.ignore.as_ref().is_some_and(|s| !s.is_empty());
    let panic = |x: &Func| x.panic.as_ref().map(|p| p.0.clone());
    f.file == g.file
        && f.module == g.module
        && f.body == g.body
        && f.cfgs == g.cfgs
        && ignored(f) == ignored(g)
        && panic(f) == panic(g)
}

type Pairing = (Vec<(usize, usize)>, Vec<usize>, Vec<usize>);

fn pair(old: &[Func], new: &[Func]) -> Pairing {
    let mut pairs = Vec::new();
    let mut left: Vec<usize> = (0..new.len()).collect();
    let mut rest: Vec<usize> = (0..old.len()).collect();
    for pass in 0..2 {
        let mut unmatched = Vec::new();
        for &fi in &rest {
            let f = &old[fi];
            let hit = left.iter().position(|&gi| {
                let g = &new[gi];
                if pass == 0 {
                    g.file == f.file && g.module == f.module && g.name == f.name
                } else {
                    f.name != "<const>"
                        && g.name != "<const>"
                        && g.name == f.name
                        && g.test == f.test
                }
            });
            match hit {
                Some(at) => pairs.push((fi, left.remove(at))),
                None => unmatched.push(fi),
            }
        }
        rest = unmatched;
    }
    (pairs, rest, left)
}

fn inlined(asserts: &[Hit], guards: &[Guard], extras: &mut Vec<Hit>) -> bool {
    let mut pool = extras.clone();
    for a in asserts {
        let Some(at) = pool.iter().position(|e| {
            e.text == a.text
                && e.guards
                    .iter()
                    .all(|g| guards.contains(g) || a.guards.contains(g))
        }) else {
            return false;
        };
        pool.remove(at);
    }
    if asserts.is_empty() {
        return false;
    }
    *extras = pool;
    true
}

pub type Renamed = (String, String, String);

struct Dropped {
    path: String,
    name: String,
    line: String,
    guards: Vec<Guard>,
    extras: usize,
}

fn compare(
    model: &mut Model,
    old: &[Func],
    new: &[Func],
    revs: (&str, &str),
    head_side: &Side,
    defs: &mut Defs,
) -> R<(Vec<Finding>, Vec<Renamed>)> {
    let (pairs, mut old_left, mut left) = pair(old, new);
    let mut renamed: Vec<Renamed> = Vec::new();
    let mut renames: HashMap<String, String> = HashMap::new();
    for &(fi, gi) in &pairs {
        renames.insert(old[fi].name.clone(), new[gi].name.clone());
    }
    for fi in old_left.clone() {
        let f = &old[fi];
        if !f.on {
            continue;
        }
        let mut hit = left
            .iter()
            .position(|&gi| new[gi].on && new[gi].test == f.test && same_test(f, &new[gi]));
        if hit.is_none() && !f.asserts.is_empty() && !f.test {
            let mut texts: Vec<&String> = f.asserts.iter().map(|a| &a.text).collect();
            texts.sort();
            hit = left.iter().position(|&gi| {
                let g = &new[gi];
                let mut theirs: Vec<&String> = g.asserts.iter().map(|a| &a.text).collect();
                theirs.sort();
                g.on && !g.test && theirs == texts
            });
        }
        if let Some(at) = hit {
            let g = &new[left[at]];
            renames.insert(f.name.clone(), g.name.clone());
            if f.test {
                renamed.push((f.file.clone(), f.name.clone(), g.name.clone()));
                old_left.retain(|&x| x != fi);
                left.remove(at);
            }
        }
    }
    let mut out = Vec::new();
    if !renamed.is_empty() {
        let base = filters::name_filters(revs.0)?;
        let head = filters::name_filters(revs.1)?;
        let matchers = match (base, head) {
            (Some(mut a), Some(b)) => {
                a.extend(b);
                Some(a)
            }
            _ => None,
        };
        for item in renamed.clone() {
            let (path, old_name, new_name) = &item;
            let Some(f) = old.iter().find(|f| &f.file == path && &f.name == old_name) else {
                continue;
            };
            let source = [
                filters::filtered(matchers.as_ref(), path, &f.module, old_name)?,
                filters::filtered(matchers.as_ref(), path, &f.module, new_name)?,
            ];
            if source
                .iter()
                .any(|s| s.as_ref().is_none_or(|s| !s.is_empty()))
            {
                if let Some(at) = renamed.iter().position(|r| *r == item) {
                    renamed.remove(at);
                }
                let file = source.iter().flatten().find(|s| !s.is_empty()).cloned();
                let quarantine = file.as_ref().is_some_and(|f| f != NEXTEST_CONFIG);
                let detail = format!(
                    "{old_name} -> {new_name}{}",
                    if file.is_some() {
                        ""
                    } else {
                        " (a name filter file cannot be read)"
                    }
                );
                if quarantine {
                    let file = file.unwrap_or_default();
                    out.push(finding(
                        "renamed_into_quarantine",
                        path,
                        &format!("{file}: {detail}"),
                    ));
                } else {
                    out.push(finding("renamed_into_filter", path, &detail));
                }
            }
        }
    }
    let mut added: HashMap<String, usize> = HashMap::new();
    for &gi in &left {
        if new[gi].on {
            for a in &new[gi].asserts {
                *added.entry(a.text.clone()).or_default() += 1;
            }
        }
    }
    let base_counts = literals::assertion_counts(old);
    let head_counts = literals::assertion_counts(new);
    let mut remainings: Vec<Vec<Hit>> = Vec::new();
    let mut dropped: Vec<Dropped> = Vec::new();
    for &(fi, gi) in &pairs {
        let (f, g) = (&old[fi], &new[gi]);
        if !f.on {
            continue;
        }
        if !g.on || (f.test && !g.test) {
            if f.test {
                out.push(finding("removed_test", &f.file, &f.line));
            }
            if !g.on {
                if !f.test {
                    for a in &f.asserts {
                        out.push(finding("removed_assertion", &f.file, &a.line));
                    }
                }
                continue;
            }
        }
        let has = |x: &Option<String>| x.as_ref().is_some_and(|s| !s.is_empty());
        if has(&g.ignore) && !has(&f.ignore) {
            out.push(finding(
                "new_ignore_marker",
                &g.file,
                g.ignore.as_deref().unwrap_or(""),
            ));
        }
        if f.test && g.test {
            for cfg in &g.cfgs {
                if !f.cfgs.contains(cfg)
                    && cfg_value(cfg, &head_side.known, true, true) != Some(true)
                {
                    out.push(finding(
                        "new_cfg_gate",
                        &g.file,
                        &format!("#[cfg({cfg})] on {}", g.name),
                    ));
                }
            }
        }
        if let Some((args, line)) = &f.panic {
            let theirs = g.panic.as_ref().map_or("", |p| p.0.as_str());
            if theirs != args {
                out.push(finding("removed_assertion", &f.file, line));
            }
        }
        let mut missing = Vec::new();
        let mut remaining = g.asserts.clone();
        for a in &f.asserts {
            match remaining
                .iter()
                .position(|r| r.text == a.text && subset(&r.guards, &a.guards))
            {
                Some(at) => {
                    remaining.remove(at);
                }
                None => missing.push(a),
            }
        }
        let mut candidates = remaining.iter().collect::<Vec<_>>();
        for a in missing {
            let mut removed = finding("removed_assertion", &f.file, &a.line);
            removed.literal_update = literals::pair_update(
                a,
                &mut candidates,
                base_counts[&f.file[..]],
                head_counts.get(&f.file[..]).copied().unwrap_or(0),
            );
            out.push(removed);
        }
        for r in &remaining {
            *added.entry(r.text.clone()).or_default() += 1;
        }
        remainings.push(remaining);
        let extras = remainings.len() - 1;
        let mut head_calls = g.calls.clone();
        if f.test {
            for c in &f.calls {
                let target = renames.get(&c.text).unwrap_or(&c.text);
                match head_calls
                    .iter()
                    .position(|h| &h.text == target && subset(&h.guards, &c.guards))
                {
                    Some(at) => {
                        head_calls.remove(at);
                    }
                    None => dropped.push(Dropped {
                        path: f.file.clone(),
                        name: c.text.clone(),
                        line: c.line.clone(),
                        guards: c.guards.clone(),
                        extras,
                    }),
                }
            }
        }
    }
    for &fi in &old_left {
        let f = &old[fi];
        if !f.on {
            continue;
        }
        let first = out.len();
        if f.test {
            out.push(finding("removed_test", &f.file, &f.line));
        }
        for a in &f.asserts {
            match added.get_mut(&a.text) {
                Some(n) if *n > 0 => *n -= 1,
                _ => out.push(finding("removed_assertion", &f.file, &a.line)),
            }
        }
        if first < out.len() {
            let function = if f.test {
                RemovedFunction::Test(f.body.as_str().into())
            } else {
                RemovedFunction::Helper
            };
            for removed in &mut out[first..] {
                removed.removed_function = Some(function.clone());
            }
        }
    }
    let names: HashSet<String> = dropped.iter().map(|d| d.name.clone()).collect();
    let helpers = defs.bearing(model, old, &names)?;
    for d in &dropped {
        let flagged = defs.failed.contains(&d.name)
            || (helpers.contains(&d.name) && {
                let candidates: Vec<Vec<Hit>> = defs
                    .named(&d.name, old)
                    .iter()
                    .map(|h| h.asserts.clone())
                    .collect();
                !candidates
                    .iter()
                    .any(|asserts| inlined(asserts, &d.guards, &mut remainings[d.extras]))
            });
        if flagged {
            out.push(finding("removed_assertion", &d.path, &d.line));
        }
    }
    Ok((out, renamed))
}

fn compile_py(pattern: &str) -> R<crate::py::Re> {
    match py::translate(pattern) {
        Ok((translated, _)) if Regex::new(&translated).is_ok() => Ok(py::compile(pattern)),
        _ => Err(Fail::Failed(format!(
            "error: cannot compile the pattern {}",
            py::repr(pattern)
        ))),
    }
}

type Hits = Vec<(String, Vec<String>)>;

fn grep_definitions(rev: &str, fns: &[&str], macros: &[&str], words: &str) -> R<Option<Hits>> {
    let pattern = format!(
        "{}{words}([^A-Za-z0-9_]|$)",
        r"(^|[^A-Za-z0-9_])(fn[[:space:]]+|macro_rules[[:space:]]*![[:space:]]*(r#)?|as[[:space:]]+(r#)?|use[[:space:]].*)"
    );
    let argv = git::args(
        &["git", "--no-optional-locks", "grep", "-I", "-E"],
        &[&pattern, rev, "--", "*.rs"],
    );
    let result = git::run(&argv, None)?;
    if result.code != 0 && result.code != 1 {
        return Ok(None);
    }
    let fn_word = if fns.is_empty() {
        None
    } else {
        Some(compile_py(&format!(r"\bfn\s+({})\b", fns.join("|")))?)
    };
    let mac = (!macros.is_empty()).then(|| format!("(?:r#)?({})", macros.join("|")));
    let (defined, imported) = match &mac {
        Some(m) => (
            Some(compile_py(&format!(
                r"\bmacro_rules\s*!\s*{m}\b|\bas\s+{m}\b"
            ))?),
            Some(compile_py(&format!(r"(?:::|\{{|,)\s*{m}\s*([;,}}]|$)"))?),
        ),
        None => (None, None),
    };
    let stdout = String::from_utf8_lossy(&result.stdout);
    let mut hits: Vec<(String, BTreeSet<String>)> = Vec::new();
    for line in py::splitlines(&stdout) {
        let mut fields = line.splitn(3, ':');
        let (Some(_), Some(path), Some(text)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(Fail::Failed(
                "ValueError: not enough values to unpack (expected 3, got 2)".into(),
            ));
        };
        let mut got: BTreeSet<String> = BTreeSet::new();
        if let Some(re) = &fn_word {
            for m in py::finds(re, text, 0) {
                got.insert(m[1].to_string());
            }
        }
        if let (Some(defined), Some(imported)) = (&defined, &imported) {
            for m in py::finds(defined, text, 0) {
                for i in [1, 2] {
                    if let Some(a) = m.get(i).filter(|a| !a.is_empty()) {
                        got.insert(format!("{}!", a.as_str()));
                    }
                }
            }
            if uses_non_std(text) {
                let mut at = 0;
                while at <= text.len()
                    && let Some(m) = imported.captures_at(text, at)
                {
                    got.insert(format!("{}!", &m[1]));
                    at = m.get(2).map_or(text.len() + 1, |t| t.start());
                }
            }
        }
        if !got.is_empty() {
            match hits.iter_mut().find(|(p, _)| p == path) {
                Some(slot) => slot.1.extend(got),
                None => hits.push((path.to_string(), got)),
            }
        }
    }
    Ok(Some(
        hits.into_iter()
            .map(|(p, h)| (p, h.into_iter().collect()))
            .collect(),
    ))
}

fn defined_signatures(
    model: &mut Model,
    rev: &str,
    signatures: &HashSet<String>,
) -> R<Option<HashSet<String>>> {
    let names: BTreeSet<String> = signatures.iter().map(|s| sig_name(s).to_string()).collect();
    if names.is_empty() {
        return Ok(Some(HashSet::new()));
    }
    let fns: Vec<&str> = names
        .iter()
        .filter(|n| !n.ends_with('!'))
        .map(String::as_str)
        .collect();
    let macros: BTreeSet<&str> = names.iter().filter_map(|n| n.strip_suffix('!')).collect();
    let macros: Vec<&str> = macros.into_iter().collect();
    let words: BTreeSet<&str> = fns.iter().chain(&macros).copied().collect();
    let words = format!("({})", words.into_iter().collect::<Vec<_>>().join("|"));
    let tree = git::git(&["rev-parse", &format!("{rev}^{{tree}}")])?;
    let key = format!(
        "defs:{}:{}",
        py::strip(&tree),
        names.iter().cloned().collect::<Vec<_>>().join(",")
    );
    if !model.defs.contains_key(&key) {
        let Some(hits) = grep_definitions(rev, &fns, &macros, &words)? else {
            return Ok(None);
        };
        model.defs.insert(key.clone(), hits);
    }
    let hits = model.defs.get(&key).cloned().unwrap_or_default();
    let mut wanted: Vec<String> = hits
        .iter()
        .filter(|(_, hit)| hit.iter().any(|n| !n.ends_with('!')))
        .map(|(p, _)| p.clone())
        .collect();
    wanted.sort();
    let functions = model.summaries(rev, &wanted)?;
    let mut found: HashSet<String> = HashSet::new();
    for (path, hit) in &hits {
        let seen: HashSet<&str> = functions
            .iter()
            .filter(|f| &f.file == path)
            .map(|f| f.name.as_str())
            .collect();
        for name in hit.iter().filter(|n| !seen.contains(n.as_str())) {
            found.extend(signatures.iter().filter(|s| sig_name(s) == name).cloned());
        }
    }
    for f in &functions {
        let arity = f.params.len();
        if f.receiver {
            found.insert(format!(".{}/{arity}", f.name));
            found.insert(format!("{}/{}", f.name, arity + 1));
        } else {
            found.insert(format!("{}/{arity}", f.name));
        }
    }
    Ok(Some(found.intersection(signatures).cloned().collect()))
}

static STD_PATH: LazyLock<Regex> = LazyLock::new(|| rx(r"^(?:::)?(?:std|core|alloc)::"));

fn uses_non_std(text: &str) -> bool {
    let Some(m) = crate::re!(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use(\s+)").captures(text) else {
        return false;
    };
    let gap = m.get(1).map_or("", |g| g.as_str());
    let rest = &text[m.get(0).map_or(0, |g| g.end())..];
    gap.chars().count() >= 2 || !STD_PATH.is_match(rest)
}

pub struct Parsed {
    pub findings: Vec<Finding>,
    pub uncompiled: HashSet<String>,
    pub renamed: Vec<Renamed>,
    pub notes: Vec<String>,
}

pub fn worktree_rev() -> R<String> {
    let argv = git::args(
        &[
            "git",
            "--no-optional-locks",
            "-c",
            "user.name=test-integrity",
            "-c",
            "user.email=test-integrity@localhost",
            "stash",
            "create",
        ],
        &[],
    );
    let out = git::checked(&argv, None)?;
    let stash = py::strip(&String::from_utf8_lossy(&out)).to_string();
    Ok(if stash.is_empty() {
        "HEAD".into()
    } else {
        stash
    })
}

fn guard_names(fs: &[&Func], kind: &str) -> Vec<String> {
    fs.iter()
        .flat_map(|f| f.asserts.iter().chain(&f.calls))
        .flat_map(|h| &h.guards)
        .filter(|g| g[0] == kind)
        .flat_map(|g| g[1..].to_vec())
        .collect()
}

fn cache_path() -> Option<std::path::PathBuf> {
    let common = git::git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok()?;
    let common = py::strip(&common);
    (!common.is_empty()).then(|| {
        std::path::Path::new(common)
            .join("langspan")
            .join("test-integrity-cache.json")
    })
}

pub fn parse_rust_findings(since: &str, head: Option<&str>) -> R<Parsed> {
    let mut model = match cache_path() {
        Some(path) => Model::cached(path),
        None => Model::new(),
    };
    let result = parse_with(&mut model, since, head);
    model.save();
    result
}

fn parse_with(model: &mut Model, since: &str, head: Option<&str>) -> R<Parsed> {
    let head = match head {
        Some(h) => h.to_string(),
        None => worktree_rev()?,
    };
    let listing = git::git(&[
        "diff",
        "--name-only",
        "-z",
        "--no-renames",
        since,
        &head,
        "--",
        "*.rs",
    ])?;
    let changed: Vec<String> = listing
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    let mut base_side = Side::new(false);
    let mut head_side = Side::new(true);
    let (base_on, base_files) = model.compiled(since, &mut base_side)?;
    let (head_on, head_files) = model.compiled(&head, &mut head_side)?;
    let mut files: BTreeSet<String> = changed.iter().cloned().collect();
    files.extend(
        base_on
            .symmetric_difference(&head_on)
            .filter(|p| head_files.contains(*p))
            .cloned(),
    );
    let files: Vec<String> = files.into_iter().collect();
    let mut old = Vec::new();
    for (path, _, src) in git::blobs(since, &files)? {
        old.extend(model.functions(&path, &src, base_on.contains(&path), &base_side)?);
    }
    let mut new = Vec::new();
    for (path, _, src) in git::blobs(&head, &files)? {
        new.extend(model.functions(&path, &src, head_on.contains(&path), &head_side)?);
    }
    let mut defs = Defs::new(since, &old, &base_on, &base_side, &files);
    let all: Vec<&Func> = old.iter().chain(&new).collect();
    let mut invokers: HashSet<String> = guard_names(&all, "runs").into_iter().collect();
    invokers.remove("for");
    invokers.extend(
        guard_names(&all, "eager")
            .into_iter()
            .map(|n| format!("{n}!")),
    );
    let base_sigs = defined_signatures(model, since, &invokers)?;
    let head_sigs = defined_signatures(model, &head, &invokers)?;
    let user = match (&base_sigs, &head_sigs) {
        (Some(a), Some(b)) => Some(a.union(b).cloned().collect::<HashSet<String>>()),
        _ => None,
    };
    let user_set = user.clone().unwrap_or_else(|| invokers.clone());
    defs.user = Some(user_set.clone());
    defs.macros = base_sigs.clone().unwrap_or_else(|| invokers.clone());
    let base_side_sigs = base_sigs.unwrap_or_else(|| invokers.clone());
    let head_side_sigs = head_sigs.unwrap_or_else(|| invokers.clone());
    for f in &mut old {
        settle(f, &user_set, &base_side_sigs);
    }
    for f in &mut new {
        settle(f, &user_set, &head_side_sigs);
    }
    let (findings, renamed) = compare(model, &old, &new, (since, &head), &head_side, &mut defs)?;
    let mut notes = Vec::new();
    if !defs.failed.is_empty() {
        notes.push(format!(
            "helper lookup failed for {}; dropped calls to them are flagged",
            defs.failed.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if user.is_none() {
        let shown: BTreeSet<&str> = invokers
            .iter()
            .filter(|s| !s.ends_with('!'))
            .map(|s| sig_name(s))
            .collect();
        let macros: BTreeSet<&String> = invokers.iter().filter(|s| s.ends_with('!')).collect();
        let mut parts = Vec::new();
        if !shown.is_empty() {
            parts.push(format!(
                "closures passed to {} count as not run",
                shown.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        if !macros.is_empty() {
            parts.push(format!(
                "assertions inside {} count as not run",
                macros
                    .into_iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        notes.push(format!("invoker lookup failed; {}", parts.join("; ")));
    }
    let uncompiled = base_files.difference(&base_on).cloned().collect();
    Ok(Parsed {
        findings,
        uncompiled,
        renamed,
        notes,
    })
}

pub struct Evaluation {
    pub findings: Vec<Finding>,
    pub parse: Option<Vec<Finding>>,
    pub warning: Option<String>,
    pub renamed: Vec<Renamed>,
}

const DEADLINE_MARGIN: f64 = 0.25;

pub fn evaluate(
    since: &str,
    head: Option<&str>,
    deadline: Option<f64>,
    require_parse: bool,
    start: Instant,
) -> R<Evaluation> {
    let files = file_findings(since, head)?;
    let result = (|| {
        let _limit = match deadline {
            Some(d) => Some(git::Limit::start(
                d - start.elapsed().as_secs_f64() - DEADLINE_MARGIN,
            )?),
            None => None,
        };
        parse_rust_findings(since, head)
    })();
    Ok(combine(files, result, require_parse))
}

pub fn combine(files: Vec<Finding>, result: R<Parsed>, require_parse: bool) -> Evaluation {
    let mut parse = None;
    let mut warning: Option<String> = None;
    let mut renamed = Vec::new();
    let mut notes = Vec::new();
    match result {
        Ok(parsed) => {
            let mut kept: Vec<Finding> = files
                .iter()
                .filter(|f| {
                    !((f.kind == "deleted_test_file" || f.kind == "renamed_test_file")
                        && parsed.uncompiled.contains(&f.path))
                })
                .cloned()
                .collect();
            kept.extend(parsed.findings);
            parse = Some(kept);
            renamed = parsed.renamed;
            notes = parsed.notes;
        }
        Err(Fail::Timeout(message)) => warning = Some(format!("parse engine {message}")),
        Err(Fail::Failed(message)) => warning = Some(format!("parse engine failed: {message}")),
    }
    let mut findings = parse.clone().unwrap_or_else(|| files.clone());
    if let Some(w) = warning.as_mut() {
        if require_parse {
            findings.push(Finding {
                line: format!("parse engine incomplete: {w}"),
                kind: "parse_engine_incomplete".into(),
                path: "-".into(),
                detail: w.clone(),
                literal_update: None,
                removed_function: None,
            });
            w.push_str("; failing closed because the parse engine is required");
        } else {
            w.push_str("; file-level findings only");
        }
    }
    if !notes.is_empty() {
        let mut all: Vec<String> = warning.into_iter().collect();
        all.extend(notes);
        warning = Some(all.join("; "));
    }
    Evaluation {
        findings,
        parse,
        warning,
        renamed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<Finding> {
        vec![finding(
            "deleted_test_file",
            "tests/a.rs",
            "deleted test file: tests/a.rs",
        )]
    }

    #[test]
    fn a_failing_parse_engine_leaves_file_findings_and_a_null_verdict() {
        let failed = || Err(Fail::Failed("RuntimeError: boom".into()));
        let e = combine(files(), failed(), false);
        assert!(e.parse.is_none());
        assert_eq!(e.findings, files());
        assert_eq!(
            e.warning.as_deref(),
            Some("parse engine failed: RuntimeError: boom; file-level findings only")
        );
        let e = combine(files(), failed(), true);
        assert!(e.parse.is_none());
        assert_eq!(e.findings.len(), 2);
        assert_eq!(e.findings[1].kind, "parse_engine_incomplete");
        assert_eq!(
            e.findings[1].detail,
            "parse engine failed: RuntimeError: boom"
        );
        assert_eq!(
            e.warning.as_deref(),
            Some(
                "parse engine failed: RuntimeError: boom; failing closed because the parse engine is required"
            )
        );
    }

    #[test]
    fn a_timed_out_parse_engine_keeps_no_partial_result() {
        let e = combine(
            files(),
            Err(Fail::Timeout("timed out after 0.50s".into())),
            false,
        );
        assert!(e.parse.is_none());
        assert!(e.renamed.is_empty());
        assert_eq!(
            e.warning.as_deref(),
            Some("parse engine timed out after 0.50s; file-level findings only")
        );
        let limit = git::Limit::start(0.0);
        assert!(matches!(
            limit,
            Err(Fail::Timeout(m)) if m == "timed out: no time left before the deadline"
        ));
    }

    #[test]
    fn the_deadline_stops_a_running_pass() {
        let limit = git::Limit::start(0.3);
        assert!(limit.is_ok());
        assert!(git::tick().is_ok());
        let argv = git::args(&["sleep", "5"], &[]);
        let begun = Instant::now();
        assert!(matches!(
            git::run(&argv, None),
            Err(Fail::Timeout(m)) if m == "timed out after 0.30s"
        ));
        assert!(begun.elapsed().as_secs_f64() < 2.0);
        assert!(git::tick().is_err());
        drop(limit);
        assert!(git::tick().is_ok());
    }
}
