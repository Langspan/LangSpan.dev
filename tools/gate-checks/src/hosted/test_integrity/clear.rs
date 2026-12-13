use super::engine::{Finding, RemovedFunction, TEST_PATH};
use super::git::{self, Fail, R};
use super::json::J;
use super::literals::Production;
use crate::ws::{dirname, join_rel};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub(super) struct Cleared {
    finding: Finding,
    reason: String,
    what: &'static str,
}

impl Cleared {
    pub(super) fn json(&self) -> J {
        let f = &self.finding;
        J::Obj(vec![
            ("kind".into(), J::str(&f.kind)),
            ("path".into(), J::str(&f.path)),
            ("detail".into(), J::str(&f.detail)),
            ("reason".into(), J::str(&self.reason)),
        ])
    }

    pub(super) fn line(&self) -> String {
        format!(
            "test-integrity: cleared {}: {} ({})",
            self.what, self.finding.path, self.reason
        )
    }
}

#[derive(Default)]
pub(super) struct Report {
    pub kept: Vec<Finding>,
    pub cleared: Vec<Cleared>,
    pub diagnostics: Vec<String>,
}

enum Decision {
    Keep,
    Explain(String),
    Clear(&'static str, String),
}

pub(super) fn partition(since: &str, findings: Vec<Finding>) -> Report {
    if !findings.iter().any(|f| {
        matches!(
            f.kind.as_str(),
            "changed_golden_file" | "deleted_test_file" | "removed_test" | "removed_assertion"
        )
    }) {
        return Report {
            kept: findings,
            ..Report::default()
        };
    }
    let decisions = Evidence::load(since).and_then(|mut evidence| {
        findings
            .iter()
            .map(|f| evidence.decide(f))
            .collect::<R<Vec<_>>>()
    });
    let mut report = Report::default();
    let mut decisions = decisions.unwrap_or_default().into_iter();
    for f in findings {
        let decision = decisions.next().unwrap_or_else(|| {
            if f.kind == "changed_golden_file" {
                Decision::Explain(
                    "could not verify the change; check the repository and rerun the diff".into(),
                )
            } else {
                Decision::Keep
            }
        });
        match decision {
            Decision::Clear(what, reason) => report.cleared.push(Cleared {
                finding: f,
                reason,
                what,
            }),
            Decision::Explain(message) => {
                report.diagnostics.push(format!(
                    "test-integrity: not cleared: {}: {message}",
                    f.path
                ));
                report.kept.push(f);
            }
            Decision::Keep => report.kept.push(f),
        }
    }
    report
}

type Paths = BTreeSet<String>;

fn paths(args: &[&str]) -> R<Paths> {
    Ok(git::git(args)?
        .split_terminator('\0')
        .map(str::to_owned)
        .collect())
}

fn crate_dir(path: &str, has_manifest: impl Fn(&str) -> bool) -> Option<&str> {
    let mut dir = dirname(path);
    loop {
        if has_manifest(&join_rel(dir, "Cargo.toml")) {
            return Some(dir);
        }
        if dir.is_empty() {
            return None;
        }
        dir = dirname(dir);
    }
}

fn golden_parts(path: &str) -> Option<(&str, &str)> {
    let marker = crate::re!(r"(?:^|/)tests/golden/").find(path)?;
    Some((&path[..marker.start()], &path[marker.end()..]))
}

struct Evidence<'a> {
    since: &'a str,
    root: PathBuf,
    status: BTreeMap<String, String>,
    base: Paths,
    base_text: HashMap<String, String>,
    working: Option<Paths>,
    production: Option<Production>,
}

impl<'a> Evidence<'a> {
    fn load(since: &'a str) -> R<Self> {
        let raw = git::git(&["diff", "--name-status", "-z", "-M", since])?;
        let mut fields = raw.split_terminator('\0');
        let mut status = BTreeMap::new();
        while let Some(change) = fields.next() {
            let count = if change.starts_with(['R', 'C']) { 2 } else { 1 };
            for _ in 0..count {
                let path = fields
                    .next()
                    .ok_or_else(|| Fail::Failed("incomplete git diff".into()))?;
                status.insert(path.to_owned(), change.to_owned());
            }
        }
        Ok(Self {
            since,
            root: PathBuf::from(
                git::git(&["rev-parse", "--show-toplevel"])?.trim_end_matches('\n'),
            ),
            status,
            base: paths(&["ls-tree", "--full-tree", "-rz", "--name-only", since])?,
            base_text: HashMap::new(),
            working: None,
            production: None,
        })
    }

    fn read_base(&mut self, path: &str) -> R<&str> {
        let entry = self.base_text.entry(path.to_owned());
        Ok(match entry {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(git::git(&["show", &format!("{}:{path}", self.since)])?)
            }
        })
    }

    fn status(&self, path: &str) -> &str {
        self.status.get(path).map_or("", String::as_str)
    }

    fn load_working(&mut self) -> R<()> {
        if self.working.is_none() {
            self.working = Some(paths(&[
                "ls-files",
                "--full-name",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                ":/",
            ])?);
        }
        Ok(())
    }

    fn decide(&mut self, f: &Finding) -> R<Decision> {
        if let Some(update) = &f.literal_update {
            if update.head_asserts < update.base_asserts {
                return Ok(Decision::Keep);
            }
            if self.production.is_none() {
                self.load_working()?;
                self.production = Some(Production::load(
                    self.since,
                    &self.root,
                    self.working.iter().flatten(),
                )?);
            }
            return Ok(
                match self.production.as_ref().and_then(|p| p.reason(update)) {
                    Some(reason) => Decision::Clear("expectation literal update", reason),
                    None => Decision::Keep,
                },
            );
        }
        let what = match f.kind.as_str() {
            "changed_golden_file" => return self.golden(&f.path),
            "deleted_test_file" => "deleted test file",
            "removed_test" => "removed test",
            "removed_assertion" => "removed assertion",
            _ => return Ok(Decision::Keep),
        };
        let deleted = self.status(&f.path) == "D";
        let body = match &f.removed_function {
            _ if deleted && f.kind == "deleted_test_file" => None,
            Some(_) if deleted => None,
            Some(RemovedFunction::Test(body)) if self.root.join(&f.path).is_file() => {
                Some(body.as_ref())
            }
            _ => return Ok(Decision::Keep),
        };
        let subjects = self.subjects(&f.path, body)?;
        if subjects.is_empty() || subjects.iter().any(|s| self.status(s) != "D") {
            return Ok(Decision::Keep);
        }
        let names = subjects.into_iter().collect::<Vec<_>>().join(", ");
        Ok(Decision::Clear(
            what,
            format!("its subject {names} is deleted in this change"),
        ))
    }

    fn golden(&mut self, path: &str) -> R<Decision> {
        if self.status(path) != "M" {
            return Ok(Decision::Explain(
                "the golden file was not modified in place; keep the old golden".into(),
            ));
        }
        let (dir, name) =
            golden_parts(path).ok_or_else(|| Fail::Failed("invalid golden path".into()))?;
        let literal = format!("\"{name}\"");
        self.load_working()?;
        let mut readers = Vec::new();
        let mut comparators = Paths::new();
        let comparator =
            |text: &str| text.contains("LANGSPAN_UPDATE_GOLDEN") && text.contains("tests/golden");
        for file in self.working.iter().flatten().filter(|p| p.ends_with(".rs")) {
            if crate_dir(file, |m| self.root.join(m).is_file()) != Some(dir) {
                continue;
            }
            let source = match std::fs::read_to_string(self.root.join(file)) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Fail::Failed(e.to_string())),
            };
            if golden_parts(file).is_none() && source.contains(&literal) {
                readers.push(file.clone());
            }
            if self.status.contains_key(file) && comparator(&source) {
                comparators.insert(file.clone());
            }
        }
        if readers.is_empty() {
            return Ok(Decision::Explain(format!(
                "no test reads it; name it in a test that compares it (golden::check({literal}, ...)) or keep the old golden"
            )));
        }
        if let Some(reader) = readers.iter().find(|r| self.status.contains_key(*r)) {
            return Ok(Decision::Explain(format!(
                "its reader {reader} changed; land the test change and the golden update in separate pull requests"
            )));
        }
        let changed_base: Vec<_> = self
            .status
            .keys()
            .filter(|p| {
                p.ends_with(".rs")
                    && self.base.contains(*p)
                    && crate_dir(p, |m| self.base.contains(m)) == Some(dir)
            })
            .cloned()
            .collect();
        for file in changed_base {
            if comparator(self.read_base(&file)?) {
                comparators.insert(file);
            }
        }
        if let Some(file) = comparators.first() {
            return Ok(Decision::Explain(format!(
                "the golden comparator {file} changed; land the comparator change in its own pull request"
            )));
        }
        Ok(Decision::Clear(
            "golden update",
            format!(
                "read by {} (unchanged); the test suite compares it byte for byte",
                readers.join(", ")
            ),
        ))
    }

    fn subjects(&mut self, path: &str, body: Option<&str>) -> R<Paths> {
        if body.is_none() && path.ends_with(".rs") && !TEST_PATH.is_match(path) {
            let alternate = if Path::new(path).file_name().is_some_and(|n| n == "mod.rs") {
                format!("{}.rs", dirname(path))
            } else {
                format!("{}/mod.rs", path.strip_suffix(".rs").unwrap_or(path))
            };
            return Ok(
                if self
                    .root
                    .join(alternate)
                    .try_exists()
                    .map_err(|e| Fail::Failed(e.to_string()))?
                {
                    Paths::new()
                } else {
                    Paths::from([path.to_owned()])
                },
            );
        }
        let Some(dir) = crate_dir(path, |m| self.base.contains(m)) else {
            return Ok(Paths::new());
        };
        let src = join_rel(dir, "src");
        let internal = Path::new(path).starts_with(&src);
        if body.is_none() && internal {
            let parent = dirname(path);
            let name = path.rsplit('/').next().unwrap_or(path);
            let candidates = if matches!(name, "tests.rs" | "test.rs") {
                vec![format!("{parent}.rs"), join_rel(parent, "mod.rs")]
            } else if let Some(stem) = name
                .strip_suffix("_tests.rs")
                .or_else(|| name.strip_suffix("_test.rs"))
            {
                vec![join_rel(parent, &format!("{stem}.rs"))]
            } else {
                Vec::new()
            };
            if !candidates.is_empty() {
                return Ok(candidates
                    .into_iter()
                    .find(|p| self.base.contains(p))
                    .into_iter()
                    .collect());
            }
        }
        let manifest = self.read_base(&join_rel(dir, "Cargo.toml"))?;
        let Some(ident) = package_ident(manifest) else {
            return Ok(Paths::new());
        };
        let source = crate::lex::strip(self.read_base(path)?, crate::lex::PLAIN);
        let mut refs = Vec::new();
        if let Some(body) = body {
            let body = crate::lex::strip(body, crate::lex::PLAIN);
            collect_paths(&body, &ident, internal, None, &mut refs);
            let used = body
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|s| !s.is_empty())
                .collect();
            collect_paths(&source, &ident, internal, Some(&used), &mut refs);
        } else {
            collect_paths(&source, &ident, internal, None, &mut refs);
        }
        Ok(refs
            .iter()
            .map(|segments| self.resolve(&src, segments))
            .collect())
    }

    fn resolve(&self, src: &str, segments: &[String]) -> String {
        let mut dir = src.to_owned();
        let mut deepest = None;
        for segment in segments {
            dir = join_rel(&dir, segment);
            let file = [format!("{dir}.rs"), format!("{dir}/mod.rs")]
                .into_iter()
                .find(|p| self.base.contains(p));
            if file.is_none() {
                break;
            }
            deepest = file;
        }
        deepest.unwrap_or_else(|| {
            let lib = join_rel(src, "lib.rs");
            if self.base.contains(&lib) {
                lib
            } else {
                join_rel(src, "main.rs")
            }
        })
    }
}

fn package_ident(text: &str) -> Option<String> {
    let mut package = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            package = line.split('#').next()?.trim_end() == "[package]";
        } else if package
            && let Some(m) = crate::re!(r#"^name\s*=\s*["']([\w-]+)["']"#).captures(line)
        {
            return Some(m[1].replace('-', "_"));
        }
    }
    None
}

fn collect_paths(
    text: &str,
    ident: &str,
    internal: bool,
    used: Option<&BTreeSet<&str>>,
    refs: &mut Vec<Vec<String>>,
) {
    static TOKEN: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\w+|::|\S").expect("valid token pattern"));
    let tokens: Vec<_> = TOKEN.find_iter(text).map(|m| m.as_str()).collect();
    for (i, pair) in tokens.windows(2).enumerate() {
        if pair[1] != "::" || !(pair[0] == ident || internal && pair[0] == "crate") {
            continue;
        }
        if used.is_some()
            && !(tokens[..i].ends_with(&["use"]) || tokens[..i].ends_with(&["use", "::"]))
        {
            continue;
        }
        let mut tail = &tokens[i + 2..];
        let mut prefix = Vec::new();
        while let [word, "::", rest @ ..] = tail {
            if !is_word(word) {
                break;
            }
            prefix.push((*word).to_owned());
            tail = rest;
        }
        match tail {
            ["{", rest @ ..] => {
                collect_list(&prefix, rest, used, refs);
            }
            ["*", ..] => refs.push(Vec::new()),
            [word, "as", alias, ..] => add_path(&prefix, &[word, "as", alias], used, refs),
            [word, ..] if is_word(word) => add_path(&prefix, &[word], used, refs),
            _ => refs.push(prefix),
        }
    }
}

fn collect_list(
    prefix: &[String],
    tokens: &[&str],
    used: Option<&BTreeSet<&str>>,
    refs: &mut Vec<Vec<String>>,
) {
    let start = refs.len();
    let mut path = prefix.to_vec();
    let mut levels = vec![path.len()];
    let mut entry = Vec::new();
    let mut root_only = false;
    for &token in tokens {
        match token {
            "{" => {
                root_only = true;
                path.extend(entry.drain(..).filter(|t| *t != "::").map(str::to_owned));
                levels.push(path.len());
            }
            "," | "}" => {
                if entry.contains(&"*") {
                    root_only = true;
                    refs.push(Vec::new());
                } else if !entry.is_empty() {
                    add_path(&path, &entry, used, refs);
                }
                entry.clear();
                if token == "}" {
                    levels.pop();
                    let Some(parent) = levels.last() else {
                        break;
                    };
                    path.truncate(*parent);
                }
            }
            ";" => break,
            _ => entry.push(token),
        }
    }
    if root_only && refs.len() > start {
        refs.truncate(start);
        refs.push(Vec::new());
    }
}

fn is_word(token: &str) -> bool {
    token.starts_with(|c: char| c == '_' || c.is_alphanumeric())
}

fn add_path(
    prefix: &[String],
    entry: &[&str],
    used: Option<&BTreeSet<&str>>,
    refs: &mut Vec<Vec<String>>,
) {
    let mut path = prefix.to_vec();
    path.extend(
        entry
            .iter()
            .copied()
            .take_while(|t| *t != "as")
            .filter(|t| !matches!(*t, "::" | "self"))
            .map(str::to_owned),
    );
    let binding = if entry.contains(&"as") {
        entry.last().copied()
    } else {
        path.last().map(String::as_str)
    };
    if used.is_none_or(|u| binding.is_some_and(|b| u.contains(b))) {
        refs.push(path);
    }
}
