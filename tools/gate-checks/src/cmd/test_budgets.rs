use super::fixed_sleeps::{read_source, walk};
use super::test_deadlines::{call_args, has_invariant, strip_rust};
use crate::paths::normpath;
use crate::{py, re};
use std::path::Path;

const USAGE: &str = "usage: gate-checks test-budgets DIR... [--nextest PATH]";
const ADVICE: &str =
    "lower the limit or give the test a nextest override that allows it";

#[derive(Clone, Copy)]
struct Timeout {
    period: u64,
    after: u64,
}

impl Timeout {
    fn kill_ms(self) -> u64 {
        self.period * self.after * 1000
    }
}

enum Term {
    Binary(String),
    TestExact(String),
    TestPattern(regex::Regex),
}

struct Override {
    alternatives: Vec<Vec<Term>>,
    timeout: Timeout,
}

struct Budgets {
    default: Timeout,
    overrides: Vec<Override>,
}

impl Budgets {
    fn for_test(&self, binary: &str, test: Option<&str>) -> Timeout {
        self.overrides
            .iter()
            .find(|o| {
                o.alternatives.iter().any(|terms| {
                    terms.iter().all(|term| match term {
                        Term::Binary(name) => name == binary,
                        Term::TestExact(name) => test == Some(name.as_str()),
                        Term::TestPattern(pattern) => test.is_some_and(|t| pattern.is_match(t)),
                    })
                })
            })
            .map_or(self.default, |o| o.timeout)
    }
}

fn quoted(value: &str) -> Option<&str> {
    value.trim().strip_prefix('"')?.strip_suffix('"')
}

fn parse_timeout(value: &str) -> Option<Timeout> {
    let caps = re!(r#"period\s*=\s*"(\d+)s"\s*,\s*terminate-after\s*=\s*(\d+)"#).captures(value)?;
    Some(Timeout {
        period: caps.get(1)?.as_str().parse().ok()?,
        after: caps.get(2)?.as_str().parse().ok()?,
    })
}

fn parse_term(term: &str) -> Option<Term> {
    let term = term.trim();
    if let Some(inner) = term.strip_prefix("binary(").and_then(|t| t.strip_suffix(')')) {
        return Some(Term::Binary(inner.trim_start_matches('=').to_owned()));
    }
    if let Some(inner) = term.strip_prefix("binary_id(").and_then(|t| t.strip_suffix(')')) {
        let name = inner.trim_start_matches('=').rsplit("::").next()?;
        return Some(Term::Binary(name.to_owned()));
    }
    let inner = term.strip_prefix("test(").and_then(|t| t.strip_suffix(')'))?;
    if let Some(name) = inner.strip_prefix('=') {
        return Some(Term::TestExact(name.to_owned()));
    }
    let pattern = inner.strip_prefix('/')?.strip_suffix('/')?;
    regex::Regex::new(pattern).ok().map(Term::TestPattern)
}

fn parse_nextest(text: &str) -> Result<Budgets, String> {
    let mut default = None;
    let mut overrides = Vec::new();
    let mut section = String::new();
    let mut filter: Option<String> = None;
    let mut timeout: Option<Timeout> = None;
    let finish = |filter: &mut Option<String>,
                      timeout: &mut Option<Timeout>,
                      overrides: &mut Vec<Override>|
     -> Result<(), String> {
        if let (Some(f), Some(t)) = (filter.take(), timeout.take()) {
            let alternatives: Option<Vec<Vec<Term>>> = f
                .split('|')
                .map(|alternative| alternative.split('&').map(parse_term).collect())
                .collect();
            let alternatives = alternatives.ok_or_else(|| {
                format!("test-budgets: can't tell which tests the override filter {f:?} covers")
            })?;
            overrides.push(Override {
                alternatives,
                timeout: t,
            });
        }
        *filter = None;
        *timeout = None;
        Ok(())
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            if section == "[[profile.default.overrides]]" {
                finish(&mut filter, &mut timeout, &mut overrides)?;
            }
            line.clone_into(&mut section);
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match (section.as_str(), key.trim()) {
            ("[profile.default]", "slow-timeout") => default = parse_timeout(value),
            ("[[profile.default.overrides]]", "filter") => {
                filter = quoted(value).map(str::to_owned);
            }
            ("[[profile.default.overrides]]", "slow-timeout") => timeout = parse_timeout(value),
            _ => {}
        }
    }
    if section == "[[profile.default.overrides]]" {
        finish(&mut filter, &mut timeout, &mut overrides)?;
    }
    let default = default.ok_or(
        "test-budgets: [profile.default] sets no slow-timeout = { period = \"Ns\", terminate-after = N }",
    )?;
    Ok(Budgets { default, overrides })
}

struct Function {
    name: String,
    first: usize,
    last: usize,
    test: bool,
    time_params: Vec<(usize, u64)>,
}

fn time_param_unit(name: &str) -> Option<u64> {
    let name = name.to_ascii_lowercase();
    if re!(r"(^|_)(ms|millis)(_|$)").is_match(&name) {
        return Some(1);
    }
    re!(r"(^|_)(secs|seconds|timeout|deadline|budget)(_|$)")
        .is_match(&name)
        .then_some(1000)
}

fn functions(code: &str) -> Vec<Function> {
    let line_at = |at: usize| py::count_nl(code, at) + 1;
    let mut found = Vec::new();
    for caps in py::finds(re!(r"\bfn\s+(\w+)\s*(?:<[^>{]*>)?\s*\("), code, 0) {
        let (Some(whole), Some(name)) = (caps.get(0), caps.get(1)) else {
            continue;
        };
        let params: Vec<String> = call_args(code, whole.end() - 1)
            .into_iter()
            .filter_map(|(start, end)| code.get(start..end))
            .map(str::trim)
            .filter(|param| !param.is_empty() && !param.ends_with("self"))
            .map(str::to_owned)
            .collect();
        let time_params = params
            .iter()
            .enumerate()
            .filter_map(|(index, param)| {
                let name = param.split(':').next()?.trim().trim_start_matches("mut ");
                time_param_unit(name).map(|unit| (index, unit))
            })
            .collect();
        let Some(open) = py::find_from(code, "{", whole.end()) else {
            continue;
        };
        if code.get(whole.end()..open).is_some_and(|between| between.contains(';')) {
            continue;
        }
        let mut depth = 0usize;
        let mut close = code.len();
        for (offset, byte) in code.bytes().enumerate().skip(open) {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        close = offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        let before = code.get(..whole.start()).unwrap_or("");
        let test = re!(r"#\[test\]\s*(?:#\[[^\]]*\]\s*)*(?:pub\s+)?(?:async\s+)?\z").is_match(before);
        found.push(Function {
            name: name.as_str().to_owned(),
            first: line_at(whole.start()),
            last: line_at(close),
            test,
            time_params,
        });
    }
    found
}

fn enclosing_test(functions: &[Function], line: usize) -> Option<&str> {
    functions
        .iter()
        .filter(|f| f.test && f.first <= line && line <= f.last)
        .max_by_key(|f| f.first)
        .map(|f| f.name.as_str())
}

fn duration_ms(unit: &str, raw: &str) -> Option<u64> {
    let value: u64 = raw.replace('_', "").parse().ok()?;
    match unit {
        "secs" => value.checked_mul(1000),
        "millis" => Some(value),
        _ => None,
    }
}

fn shown(ms: u64) -> String {
    if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

fn binary_of(dir: &str, path: &str, declared: &[String]) -> String {
    let rel = path
        .strip_prefix(dir)
        .map_or(path, |rest| rest.trim_start_matches('/'));
    let stem = |p: &str| {
        Path::new(p)
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned())
    };
    match rel.split_once('/') {
        None => stem(rel),
        Some(_) if declared.iter().any(|d| d == path) => stem(rel),
        Some((first, _)) => first.to_owned(),
    }
}

fn declared_tests(dir: &str) -> Vec<String> {
    let manifest = Path::new(dir)
        .parent()
        .map_or_else(|| Path::new("Cargo.toml").to_path_buf(), |p| p.join("Cargo.toml"));
    let base = Path::new(dir).parent().unwrap_or(Path::new(""));
    std::fs::read_to_string(manifest)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("path = "))
        .filter_map(quoted)
        .map(|p| normpath(&base.join(p).to_string_lossy()))
        .collect()
}

struct Checked<'a> {
    budgets: &'a Budgets,
    path: &'a str,
    binary: &'a str,
    raw_lines: Vec<&'a str>,
    functions: Vec<Function>,
    found: Vec<(usize, String)>,
}

impl Checked<'_> {
    fn limit(&mut self, line: usize, ms: u64) {
        let owner = enclosing_test(&self.functions, line);
        let timeout = self.budgets.for_test(self.binary, owner);
        if ms < timeout.kill_ms() || has_invariant(&self.raw_lines, &[line]) {
            return;
        }
        let label = owner.unwrap_or(self.binary);
        self.found.push((
            line,
            format!(
                "{}:{line}: {label}: a {} limit, but nextest kills it at {} ({} s x {}); {ADVICE}",
                self.path,
                shown(ms),
                shown(timeout.kill_ms()),
                timeout.period,
                timeout.after
            ),
        ));
    }
}

fn check_file(budgets: &Budgets, path: &str, binary: &str, text: &str) -> Vec<(usize, String)> {
    let code = strip_rust(text);
    let line_at = |at: usize| py::count_nl(&code, at) + 1;
    let mut checked = Checked {
        budgets,
        path,
        binary,
        raw_lines: py::splitlines(text),
        functions: functions(&code),
        found: Vec::new(),
    };
    let floor_ms = budgets.default.period * 1000;
    for caps in py::finds(re!(r#""--deadline"\s*,\s*&?"([0-9.]+)""#), text, 0) {
        let (Some(whole), Some(value)) = (caps.get(0), caps.get(1)) else {
            continue;
        };
        let line = py::count_nl(text, whole.start()) + 1;
        let commented = checked
            .raw_lines
            .get(line - 1)
            .is_some_and(|l| l.trim_start().starts_with("//"));
        let seconds: f64 = value.as_str().parse().unwrap_or(0.0);
        if commented || seconds == 0.0 || seconds * 1000.0 >= floor_ms as f64 {
            continue;
        }
        if has_invariant(&checked.raw_lines, &[line]) {
            continue;
        }
        let label = enclosing_test(&checked.functions, line).unwrap_or(binary);
        checked.found.push((
            line,
            format!(
                "{path}:{line}: {label}: --deadline {} s is under the {} slow-timeout period a loaded runner may need; pass at least {}, or 0 to test a missed deadline",
                value.as_str(),
                shown(floor_ms),
                budgets.default.period
            ),
        ));
    }
    let duration = re!(r"(?:std::time::)?Duration::from_(secs|millis)\(\s*([0-9_]+)\s*\)");
    for caps in py::finds(duration, &code, 0) {
        let (Some(whole), Some(unit), Some(value)) = (caps.get(0), caps.get(1), caps.get(2)) else {
            continue;
        };
        let Some(ms) = duration_ms(unit.as_str(), value.as_str()) else {
            continue;
        };
        let start = code
            .get(..whole.start())
            .and_then(|before| before.rfind([';', '{', '}']).map(|at| at + 1))
            .unwrap_or(0);
        let statement = code.get(start..whole.start()).unwrap_or("");
        let named = re!(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const|static|let)\s+(?:mut\s+)?(\w+)")
            .captures(statement)
            .and_then(|c| c.get(1))
            .is_some_and(|name| {
                re!(r"(?i)hang|timeout|deadline|limit|budget|bound|until").is_match(name.as_str())
            });
        let field = re!(r"(?i)\b\w*(?:timeout|deadline|limit|budget|bound)\w*\s*:\s*\z").is_match(statement);
        let waited = re!(r"\b(?:wait_\w+|poll_\w+|recv_timeout|with_timeout|timeout|settles)\s*\([^;]*\z")
            .is_match(statement);
        let subtracted = statement.contains(" - ");
        if (named || field || waited) && !subtracted {
            checked.limit(line_at(whole.start()), ms);
        }
    }
    let helpers: Vec<(String, Vec<(usize, u64)>)> = checked
        .functions
        .iter()
        .filter(|f| !f.time_params.is_empty())
        .map(|f| (f.name.clone(), f.time_params.clone()))
        .collect();
    for (name, params) in helpers {
        let call = regex::Regex::new(&format!(r"\b{name}\s*\(")).map_err(|e| e.to_string());
        let Ok(call) = call else { continue };
        for found in call.find_iter(&code) {
            if code
                .get(..found.start())
                .is_some_and(|before| re!(r"\bfn\s+\z").is_match(before))
            {
                continue;
            }
            let args = call_args(&code, found.end() - 1);
            for &(index, unit) in &params {
                let Some(&(start, end)) = args.get(index) else {
                    continue;
                };
                let raw = code.get(start..end).unwrap_or("");
                let arg = raw.trim();
                let at = start + (raw.len() - raw.trim_start().len());
                let ms = if let Ok(value) = arg.replace('_', "").parse::<u64>() {
                    value.saturating_mul(unit)
                } else if let Some(caps) = duration.captures(arg) {
                    match (caps.get(1), caps.get(2)) {
                        (Some(u), Some(v)) => duration_ms(u.as_str(), v.as_str()).unwrap_or(0),
                        _ => 0,
                    }
                } else {
                    continue;
                };
                checked.limit(line_at(at), ms);
            }
        }
    }
    checked.found
}

pub fn main(args: &[String]) -> i32 {
    let mut dirs = Vec::new();
    let mut nextest = ".config/nextest.toml".to_owned();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--nextest" => match rest.next() {
                Some(path) => path.clone_into(&mut nextest),
                None => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            },
            flag if flag.starts_with('-') => {
                eprintln!("{USAGE}");
                return 2;
            }
            dir => dirs.push(dir.to_owned()),
        }
    }
    if dirs.is_empty() {
        eprintln!("{USAGE}");
        return 2;
    }
    let budgets = match std::fs::read_to_string(&nextest)
        .map_err(|e| format!("test-budgets: {nextest}: {e}"))
        .and_then(|text| parse_nextest(&text))
    {
        Ok(budgets) => budgets,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };
    let mut found = Vec::new();
    for dir in &dirs {
        let declared = declared_tests(dir);
        let result = walk(dir, &mut |directory, name| {
            if !name.ends_with(".rs") {
                return Ok(());
            }
            let path = normpath(&format!("{directory}/{name}"));
            let binary = binary_of(dir, &path, &declared);
            let text = read_source(&path)?;
            for (line, message) in check_file(&budgets, &path, &binary, &text) {
                found.push((path.clone(), line, message));
            }
            Ok(())
        });
        if let Err(message) = result {
            eprintln!("test-budgets: {message}");
            return 2;
        }
    }
    if found.is_empty() {
        println!(
            "test-budgets: every test time limit in {} fits nextest's budget",
            dirs.join(", ")
        );
        return 0;
    }
    found.sort();
    for (_, _, message) in &found {
        eprintln!("{message}");
    }
    eprintln!(
        "test-budgets: {} test time limit(s) don't fit nextest's budget",
        found.len()
    );
    1
}
