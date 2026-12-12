use super::fixed_sleeps::{read_source, walk};
use super::test_deadlines::{call_args, has_invariant, strip_rust};
use crate::paths::normpath;
use crate::rules::comments::rust_comments;
use crate::{py, re};
use std::collections::BTreeMap;
use std::path::Path;

const USAGE: &str = "usage: gate-checks test-budgets DIR... [--nextest PATH]";
const ADVICE: &str = "lower the limit or give the test a nextest override that allows it";
const NS_PER_S: u128 = 1_000_000_000;
const NS_PER_MS: u128 = 1_000_000;

#[derive(Clone, Copy)]
struct Timeout {
    period_s: u64,
    after: Option<u64>,
}

impl Timeout {
    fn kill_ns(self) -> Option<u128> {
        self.after
            .map(|after| u128::from(self.period_s) * u128::from(after) * NS_PER_S)
    }
}

enum Matcher {
    Equal(String),
    Contains(String),
    Pattern(regex::Regex),
}

impl Matcher {
    fn matches(&self, text: &str) -> bool {
        match self {
            Matcher::Equal(want) => text == want,
            Matcher::Contains(want) => text.contains(want.as_str()),
            Matcher::Pattern(pattern) => pattern.is_match(text),
        }
    }
}

enum Term {
    Binary(Matcher),
    BinaryId(Matcher),
    Test(Matcher),
}

struct Override {
    alternatives: Vec<Vec<Term>>,
    timeout: Timeout,
}

struct Budgets {
    default: Timeout,
    overrides: Vec<Override>,
}

struct Identity<'a> {
    package: &'a str,
    binary: &'a str,
    test: Option<&'a str>,
}

impl Budgets {
    fn for_test(&self, who: &Identity) -> Timeout {
        let binary_id = format!("{}::{}", who.package, who.binary);
        self.overrides
            .iter()
            .find(|o| {
                o.alternatives.iter().any(|terms| {
                    terms.iter().all(|term| match term {
                        Term::Binary(m) => m.matches(who.binary),
                        Term::BinaryId(m) => m.matches(&binary_id),
                        Term::Test(m) => who.test.is_some_and(|t| m.matches(t)),
                    })
                })
            })
            .map_or(self.default, |o| o.timeout)
    }
}

fn matcher(raw: &str, glob_default: bool) -> Option<Matcher> {
    if let Some(rest) = raw.strip_prefix('=') {
        return Some(Matcher::Equal(rest.to_owned()));
    }
    if let Some(rest) = raw.strip_prefix('~') {
        return Some(Matcher::Contains(rest.to_owned()));
    }
    if let Some(pattern) = raw
        .strip_prefix('/')
        .and_then(|rest| rest.strip_suffix('/'))
    {
        return regex::Regex::new(pattern).ok().map(Matcher::Pattern);
    }
    let raw = raw.strip_prefix('#').unwrap_or(raw);
    if raw.is_empty() || raw.contains(['*', '?', '[', ']', '{', '}', '/', '(', ')']) {
        return None;
    }
    Some(if glob_default {
        Matcher::Equal(raw.to_owned())
    } else {
        Matcher::Contains(raw.to_owned())
    })
}

fn parse_filter(filter: &str) -> Option<Vec<Vec<Term>>> {
    let bytes = filter.as_bytes();
    let mut alternatives = vec![Vec::new()];
    let mut index = 0;
    loop {
        while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
            index += 1;
        }
        let name_end = index
            + bytes
                .get(index..)?
                .iter()
                .take_while(|b| b.is_ascii_lowercase() || **b == b'_')
                .count();
        let name = filter.get(index..name_end)?;
        if bytes.get(name_end) != Some(&b'(') {
            return None;
        }
        let open = name_end + 1;
        let prefix = usize::from(matches!(bytes.get(open), Some(b'=' | b'~' | b'#')));
        let close = if bytes.get(open + prefix) == Some(&b'/') {
            let mut at = open + prefix + 1;
            while bytes.get(at).is_some_and(|b| *b != b'/') {
                at += if bytes.get(at) == Some(&b'\\') { 2 } else { 1 };
            }
            at + 1
        } else {
            open + bytes.get(open..)?.iter().position(|b| *b == b')')?
        };
        if bytes.get(close) != Some(&b')') {
            return None;
        }
        let argument = filter.get(open..close)?;
        let term = match name {
            "binary" => Term::Binary(matcher(argument, true)?),
            "binary_id" => Term::BinaryId(matcher(argument, true)?),
            "test" => Term::Test(matcher(argument, false)?),
            _ => return None,
        };
        alternatives.last_mut()?.push(term);
        index = close + 1;
        while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
            index += 1;
        }
        match bytes.get(index) {
            None => return Some(alternatives),
            Some(b'&') => index += 1,
            Some(b'|') => {
                alternatives.push(Vec::new());
                index += 1;
            }
            Some(_) => return None,
        }
    }
}

fn without_comment(value: &str) -> &str {
    let mut quoted = false;
    for (at, ch) in value.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '#' if !quoted => return value.get(..at).unwrap_or(value).trim(),
            _ => {}
        }
    }
    value.trim()
}

fn quoted(value: &str) -> Option<&str> {
    let value = value.trim();
    if value.starts_with("\"\"\"") {
        return None;
    }
    value.strip_prefix('"')?.strip_suffix('"')
}

fn seconds(text: &str) -> Option<u64> {
    let text = quoted(text)?;
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let value: u64 = text.get(..digits)?.parse().ok()?;
    match text.get(digits..)? {
        "s" => Some(value),
        "m" => value.checked_mul(60),
        "h" => value.checked_mul(3600),
        _ => None,
    }
}

fn parse_timeout(value: &str) -> Option<Timeout> {
    if let Some(period_s) = seconds(value) {
        return Some(Timeout {
            period_s,
            after: None,
        });
    }
    let inner = value.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut period_s = None;
    let mut after = None;
    for pair in inner.split(',').filter(|pair| !pair.trim().is_empty()) {
        let (key, item) = pair.split_once('=')?;
        match key.trim() {
            "period" => period_s = Some(seconds(item)?),
            "terminate-after" => after = Some(item.trim().parse().ok()?),
            _ => {}
        }
    }
    Some(Timeout {
        period_s: period_s?,
        after,
    })
}

#[derive(Default)]
struct Table {
    filter: Option<Result<String, ()>>,
    timeout: Option<Option<Timeout>>,
    platform: bool,
}

fn unreadable(what: &str) -> String {
    format!("test-budgets: can't tell which tests the override filter {what} covers")
}

fn parse_nextest(text: &str) -> Result<Budgets, String> {
    let mut default = None;
    let mut tables: Vec<(String, Table)> = Vec::new();
    let mut section = String::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = without_comment(line);
        if line.starts_with('[') {
            line.clone_into(&mut section);
            if let Some(profile) = section
                .strip_prefix("[[profile.")
                .and_then(|rest| rest.strip_suffix(".overrides]]"))
            {
                tables.push((profile.to_owned(), Table::default()));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let multiline = value.starts_with("\"\"\"") && value.matches("\"\"\"").count() < 2;
        if multiline {
            for rest in lines.by_ref() {
                if rest.contains("\"\"\"") {
                    break;
                }
            }
        }
        if section == "[profile.default]" && key == "slow-timeout" {
            default = Some(parse_timeout(value).ok_or_else(|| {
                format!("test-budgets: can't read [profile.default] slow-timeout = {value}")
            })?);
            continue;
        }
        let Some((_, table)) = tables.last_mut().filter(|_| section.ends_with(".overrides]]")) else {
            continue;
        };
        match key {
            "filter" => table.filter = Some(quoted(value).map(str::to_owned).ok_or(())),
            "slow-timeout" => table.timeout = Some(parse_timeout(value)),
            "platform" => table.platform = true,
            _ => {}
        }
    }
    let default = default.ok_or(
        "test-budgets: [profile.default] sets no slow-timeout = { period = \"Ns\", terminate-after = N }",
    )?;
    let mut overrides = Vec::new();
    for (profile, table) in tables {
        let Some(timeout) = table.timeout else {
            continue;
        };
        if profile != "default" {
            return Err(format!(
                "test-budgets: an override in profile.{profile} sets slow-timeout; only profile.default's are read"
            ));
        }
        let timeout = timeout.ok_or("test-budgets: can't read an override's slow-timeout")?;
        let filter = match table.filter {
            Some(Ok(filter)) => filter,
            _ => return Err(unreadable("(missing or multi-line)")),
        };
        if table.platform {
            return Err(unreadable(&format!("{filter:?} (it has a platform condition)")));
        }
        let alternatives = parse_filter(&filter).ok_or_else(|| unreadable(&format!("{filter:?}")))?;
        overrides.push(Override {
            alternatives,
            timeout,
        });
    }
    Ok(Budgets { default, overrides })
}

struct Function {
    name: String,
    first: usize,
    last: usize,
    test: bool,
    time_params: Vec<(usize, Unit)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Seconds,
    Millis,
    Duration,
}

fn time_param(param: &str) -> Option<Unit> {
    let (name, ty) = param.split_once(':')?;
    let name = name.trim().trim_start_matches("mut ").to_ascii_lowercase();
    let ty = ty.trim();
    if ty.ends_with("Duration") {
        return re!(r"(^|_)(timeout|deadline|limit|budget|bound|wait|hang|within)(_|$)")
            .is_match(&name)
            .then_some(Unit::Duration);
    }
    if !re!(r"^(u|i)(8|16|32|64|128|size)$").is_match(ty) {
        return None;
    }
    if re!(r"(^|_)(ms|millis)$").is_match(&name) {
        return Some(Unit::Millis);
    }
    re!(r"(^|_)(s|secs|seconds)$")
        .is_match(&name)
        .then_some(Unit::Seconds)
}

fn block_end(code: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (offset, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return offset;
                }
            }
            _ => {}
        }
    }
    code.len()
}

fn line_of(code: &str, at: usize) -> usize {
    py::count_nl(code, at) + 1
}

fn modules(code: &str) -> Vec<(String, usize, usize)> {
    py::finds(re!(r"\bmod\s+(\w+)\s*\{"), code, 0)
        .into_iter()
        .filter_map(|caps| {
            let (whole, name) = (caps.get(0)?, caps.get(1)?);
            let close = block_end(code, whole.end() - 1);
            Some((
                name.as_str().to_owned(),
                line_of(code, whole.start()),
                line_of(code, close),
            ))
        })
        .collect()
}

fn functions(code: &str, prefix: &str) -> Vec<Function> {
    let inline = modules(code);
    let mut found = Vec::new();
    for caps in py::finds(re!(r"\bfn\s+(\w+)\s*(?:<[^>{]*>)?\s*\("), code, 0) {
        let (Some(whole), Some(name)) = (caps.get(0), caps.get(1)) else {
            continue;
        };
        let time_params = call_args(code, whole.end() - 1)
            .into_iter()
            .filter_map(|(start, end)| code.get(start..end))
            .map(str::trim)
            .filter(|param| !param.is_empty() && !param.ends_with("self"))
            .enumerate()
            .filter_map(|(index, param)| time_param(param).map(|unit| (index, unit)))
            .collect();
        let Some(open) = py::find_from(code, "{", whole.end()) else {
            continue;
        };
        if code
            .get(whole.end()..open)
            .is_some_and(|between| between.contains(';'))
        {
            continue;
        }
        let first = line_of(code, whole.start());
        let before = code.get(..whole.start()).unwrap_or("");
        let attributes = re!(
            r"((?:#\[[^\]]*\]\s*)+)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?\z"
        )
        .captures(before)
        .and_then(|c| c.get(1))
        .map_or("", |m| m.as_str());
        let test = re!(r"#\[\s*(?:\w+::)*test\b").is_match(attributes);
        let mut path: Vec<&str> = inline
            .iter()
            .filter(|(_, start, end)| *start <= first && first <= *end)
            .map(|(module, _, _)| module.as_str())
            .collect();
        path.push(name.as_str());
        let local = path.join("::");
        found.push(Function {
            name: if prefix.is_empty() {
                local
            } else {
                format!("{prefix}::{local}")
            },
            first,
            last: line_of(code, block_end(code, open)),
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

fn duration_ns(unit: &str, raw: &str) -> Option<u128> {
    let value: u128 = raw.replace('_', "").parse().ok()?;
    let per = match unit {
        "secs" => NS_PER_S,
        "millis" => NS_PER_MS,
        "micros" => 1_000,
        "nanos" => 1,
        _ => return None,
    };
    value.checked_mul(per)
}

fn shown(ns: u128) -> String {
    if ns.is_multiple_of(NS_PER_S) {
        format!("{} s", ns / NS_PER_S)
    } else {
        format!("{} ms", ns / NS_PER_MS)
    }
}

struct Layout {
    package: String,
    declared: BTreeMap<String, String>,
    path_modules: BTreeMap<String, String>,
}

fn manifest_value(line: &str, key: &str) -> Option<String> {
    let (left, right) = line.split_once('=')?;
    (left.trim() == key)
        .then(|| quoted(without_comment(right)).map(str::to_owned))
        .flatten()
}

fn layout(dir: &str) -> Layout {
    let base = Path::new(dir).parent().unwrap_or(Path::new(""));
    let text = std::fs::read_to_string(base.join("Cargo.toml")).unwrap_or_default();
    let mut package = String::new();
    let mut section = String::new();
    let mut name = None;
    let mut declared = BTreeMap::new();
    for line in text.lines() {
        let line = without_comment(line);
        if line.starts_with('[') {
            line.clone_into(&mut section);
            name = None;
            continue;
        }
        if section == "[package]"
            && package.is_empty()
            && let Some(value) = manifest_value(line, "name")
        {
            package = value;
        }
        if section == "[[test]]" {
            if let Some(value) = manifest_value(line, "name") {
                name = Some(value);
            }
            if let (Some(test), Some(path)) = (&name, manifest_value(line, "path")) {
                declared.insert(normpath(&base.join(path).to_string_lossy()), test.clone());
            }
        }
    }
    Layout {
        package,
        declared,
        path_modules: BTreeMap::new(),
    }
}

fn record_path_modules(layout: &mut Layout, root_file: &str, text: &str) {
    let dir = Path::new(root_file).parent().unwrap_or(Path::new(""));
    for caps in py::finds(
        re!(r#"#\[path\s*=\s*"([^"]+)"\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;"#),
        text,
        0,
    ) {
        if let (Some(path), Some(module)) = (caps.get(1), caps.get(2)) {
            layout.path_modules.insert(
                normpath(&dir.join(path.as_str()).to_string_lossy()),
                module.as_str().to_owned(),
            );
        }
    }
}

fn place(dir: &str, path: &str, layout: &Layout) -> (String, String) {
    if let Some(name) = layout.declared.get(path) {
        return (name.clone(), String::new());
    }
    let rel = path
        .strip_prefix(dir)
        .map_or(path, |rest| rest.trim_start_matches('/'));
    let stem = |p: &str| {
        Path::new(p)
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned())
    };
    let Some((binary, inner)) = rel.split_once('/') else {
        return (stem(rel), String::new());
    };
    if let Some(module) = layout.path_modules.get(path) {
        return (binary.to_owned(), module.clone());
    }
    let mut parts: Vec<String> = inner.split('/').map(str::to_owned).collect();
    if let Some(last) = parts.last_mut() {
        *last = stem(last);
    }
    if parts.last().is_some_and(|last| last == "mod") {
        parts.pop();
    }
    (binary.to_owned(), parts.join("::"))
}

struct Checked<'a> {
    budgets: &'a Budgets,
    path: &'a str,
    package: &'a str,
    binary: &'a str,
    raw_lines: Vec<&'a str>,
    functions: Vec<Function>,
    found: Vec<(usize, String)>,
}

impl Checked<'_> {
    fn tightest(&self, line: usize) -> (Option<String>, Timeout) {
        let at = |test: Option<&str>| {
            self.budgets.for_test(&Identity {
                package: self.package,
                binary: self.binary,
                test,
            })
        };
        if let Some(owner) = enclosing_test(&self.functions, line) {
            return (Some(owner.to_owned()), at(Some(owner)));
        }
        let mut tightest = at(None);
        for f in self.functions.iter().filter(|f| f.test) {
            let timeout = at(Some(&f.name));
            if timeout.kill_ns().unwrap_or(u128::MAX) < tightest.kill_ns().unwrap_or(u128::MAX) {
                tightest = timeout;
            }
        }
        (None, tightest)
    }

    fn limit(&mut self, line: usize, ns: u128) {
        let (owner, timeout) = self.tightest(line);
        let Some(kill) = timeout.kill_ns() else {
            return;
        };
        if ns < kill || has_invariant(&self.raw_lines, &[line]) {
            return;
        }
        let label = owner.unwrap_or_else(|| self.binary.to_owned());
        self.found.push((
            line,
            format!(
                "{}:{line}: {label}: a {} limit, but nextest kills it at {} ({} s x {}); {ADVICE}",
                self.path,
                shown(ns),
                shown(kill),
                timeout.period_s,
                timeout.after.unwrap_or(0)
            ),
        ));
    }
}

fn helper_params(functions: &[Function]) -> Vec<(String, Vec<(usize, Unit)>)> {
    let mut defined: BTreeMap<&str, (usize, &Function)> = BTreeMap::new();
    for f in functions {
        let short = f.name.rsplit("::").next().unwrap_or(&f.name);
        defined.entry(short).or_insert((0, f)).0 += 1;
    }
    defined
        .into_iter()
        .filter(|(_, (count, f))| *count == 1 && !f.time_params.is_empty())
        .map(|(name, (_, f))| (name.to_owned(), f.time_params.clone()))
        .collect()
}

fn check_file(
    budgets: &Budgets,
    path: &str,
    package: &str,
    binary: &str,
    prefix: &str,
    text: &str,
) -> Vec<(usize, String)> {
    let code = strip_rust(text);
    let mut checked = Checked {
        budgets,
        path,
        package,
        binary,
        raw_lines: py::splitlines(text),
        functions: functions(&code, prefix),
        found: Vec::new(),
    };
    let floor_ns = u128::from(budgets.default.period_s) * NS_PER_S;
    let comments = rust_comments(text);
    for caps in py::finds(
        re!(r#""--deadline"\s*,\s*&?"([0-9.]+)"|"--deadline=([0-9.]+)""#),
        text,
        0,
    ) {
        let (Some(whole), Some(value)) = (caps.get(0), caps.get(1).or_else(|| caps.get(2))) else {
            continue;
        };
        if comments
            .iter()
            .any(|(start, end)| *start <= whole.start() && whole.start() < *end)
        {
            continue;
        }
        let line = py::count_nl(text, value.start()) + 1;
        let seconds: f64 = value.as_str().parse().unwrap_or(0.0);
        if seconds == 0.0 || seconds * 1e9 >= floor_ns as f64 || has_invariant(&checked.raw_lines, &[line]) {
            continue;
        }
        let label = enclosing_test(&checked.functions, line).map_or_else(|| binary.to_owned(), str::to_owned);
        checked.found.push((
            line,
            format!(
                "{path}:{line}: {label}: --deadline {} s is under the {} slow-timeout period a loaded runner may need; pass at least {}, or 0 to test a missed deadline",
                value.as_str(),
                shown(floor_ns),
                budgets.default.period_s
            ),
        ));
    }
    let duration =
        re!(r"(?:std::time::)?Duration::from_(secs|millis|micros|nanos)\(\s*([0-9_]+)\s*\)");
    for caps in py::finds(duration, &code, 0) {
        let (Some(whole), Some(unit), Some(value)) = (caps.get(0), caps.get(1), caps.get(2)) else {
            continue;
        };
        let Some(ns) = duration_ns(unit.as_str(), value.as_str()) else {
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
        let field =
            re!(r"(?i)\b\w*(?:timeout|deadline|limit|budget|bound)\w*\s*:\s*\z").is_match(statement);
        let waited =
            re!(r"\b(?:wait_\w+|poll_\w+|recv_timeout|with_timeout|timeout|settles)\s*\([^;]*\z")
                .is_match(statement);
        if (named || field || waited) && !statement.contains(" - ") {
            checked.limit(line_of(&code, whole.start()), ns);
        }
    }
    for (name, params) in helper_params(&checked.functions) {
        let Ok(call) = regex::Regex::new(&format!(r"\b{name}\s*\(")) else {
            continue;
        };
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
                let ns = match (unit, arg.replace('_', "").parse::<u128>()) {
                    (Unit::Seconds, Ok(value)) => value.saturating_mul(NS_PER_S),
                    (Unit::Millis, Ok(value)) => value.saturating_mul(NS_PER_MS),
                    _ => match duration.captures(arg).and_then(|c| {
                        duration_ns(c.get(1)?.as_str(), c.get(2)?.as_str())
                    }) {
                        Some(ns) => ns,
                        None => continue,
                    },
                };
                checked.limit(line_of(&code, at), ns);
            }
        }
    }
    checked.found
}

fn sources(dir: &str) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    walk(dir, &mut |directory, name| {
        if name.ends_with(".rs") {
            paths.push(normpath(&format!("{directory}/{name}")));
        }
        Ok(())
    })?;
    paths.sort();
    Ok(paths)
}

fn check_dir(budgets: &Budgets, dir: &str) -> Result<Vec<(String, usize, String)>, String> {
    let dir = normpath(dir);
    if !Path::new(&dir).is_dir() {
        return Err(format!("{dir} is not a directory"));
    }
    let mut layout = layout(&dir);
    let paths = sources(&dir)?;
    let mut texts = Vec::new();
    for path in paths {
        let text = read_source(&path)?;
        let top = path
            .strip_prefix(&dir)
            .is_some_and(|rel| !rel.trim_start_matches('/').contains('/'));
        if top || layout.declared.contains_key(&path) {
            record_path_modules(&mut layout, &path, &text);
        }
        texts.push((path, text));
    }
    let mut found = Vec::new();
    for (path, text) in &texts {
        let (binary, prefix) = place(&dir, path, &layout);
        for (line, message) in check_file(budgets, path, &layout.package, &binary, &prefix, text) {
            found.push((path.clone(), line, message));
        }
    }
    Ok(found)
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
        match check_dir(&budgets, dir) {
            Ok(more) => found.extend(more),
            Err(message) => {
                eprintln!("test-budgets: {message}");
                return 2;
            }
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
