use regex::Regex;
use std::collections::BTreeSet;
use std::io::Write;
use std::process::Command;
use std::sync::LazyLock;

const USAGE: &str = "Write the field names a published release can read (issue #412).

Usage: bash scripts/gate-checks.sh wire-fields VERSION

Reads the Rust sources at the tag vVERSION with `git show` (the checkout is
never touched), or at the commit RELEASE_REF names when it is set (HEAD on the
release pull request, before the tag exists; ADR 0058), and writes
fixtures/wire-fields/VERSION.txt: every name that the release's source files
outside tools/ that derive `Deserialize` declare as a field (`name:` at the
start of a line, which covers struct fields and struct variants) or as a serde
rename, and each `outcome:TYPE` the release's `Outcome` enum has, one per line,
sorted. The list over-approximates, because a function parameter looks like a
field, so it can only let an unknown field pass, never fail a known one.
tests/protocol.rs checks that nothing sent to a release holds a name outside
its list. Lists are frozen: an existing one is never replaced.

A list whose first line is `base RELEASE` holds only what changed since that
release's list: `NAME` for a name added and `-NAME` for one removed. A list is
written against the newest earlier release in the folder, or in full when there
is none.";

const DIR: &str = "fixtures/wire-fields";

const DERIVE: &str = "Deserialize";

static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:pub(?:\([a-z]+\))?\s+)?([a-z][a-z0-9_]*)\s*:").expect("pattern")
});
static RENAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"rename\s*=\s*"([^"]+)""#).expect("pattern"));
static ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"alias\s*=\s*"([^"]+)""#).expect("pattern"));
static VARIANT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^    ([A-Z][A-Za-z0-9]*)\b").expect("pattern"));

fn git(args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("--no-optional-locks")
        .args(args)
        .output()
        .map_err(|error| format!("git {}: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed ({}): {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|error| format!("git {}: {error}", args.join(" ")))?;
    Ok(super::gen_docs::pytext::newlines(&text))
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (at, c) in name.chars().enumerate() {
        if at > 0 && c.is_uppercase() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

pub fn outcome_types(text: &str) -> BTreeSet<String> {
    let lines = super::gen_docs::pytext::splitlines(text);
    let Some(start) = lines.iter().position(|line| *line == "pub enum Outcome {") else {
        return BTreeSet::new();
    };
    let mut found = BTreeSet::new();
    for line in &lines[start + 1..] {
        if *line == "}" {
            break;
        }
        if let Some(variant) = VARIANT.captures(line) {
            found.insert(snake(&variant[1]));
        }
    }
    found
}

pub fn fields(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut at = 0;
    while at <= text.len() {
        let Some(field) = FIELD.captures_at(text, at) else {
            break;
        };
        let whole = field.get(0).expect("match");
        let next = whole.start()
            + text[whole.start()..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
        if text[whole.end()..].starts_with(':') {
            at = next;
            continue;
        }
        found.push(field[1].to_owned());
        at = whole.end().max(next);
    }
    found
}

pub fn scanned(name: &str) -> bool {
    name.ends_with(".rs")
        && (name.starts_with("src/") || name.contains("/src/"))
        && !name.contains("/tests/")
        && !name.starts_with("tools/")
}

fn number(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

fn earlier_release(version: &str) -> Result<Option<String>, String> {
    let wanted = number(version).ok_or_else(|| format!("{version}: not a release number"))?;
    let mut newest = None;
    for entry in std::fs::read_dir(DIR).map_err(|error| format!("{DIR}: {error}"))? {
        let name = entry
            .map_err(|error| format!("{DIR}: {error}"))?
            .file_name();
        let name = name.to_string_lossy();
        let Some(release) = name.strip_suffix(".txt") else {
            continue;
        };
        if let Some(found) = number(release).filter(|found| *found < wanted) {
            newest = newest.max(Some((found, release.to_owned())));
        }
    }
    Ok(newest.map(|(_, release)| release))
}

fn names_of(release: &str) -> Result<BTreeSet<String>, String> {
    let path = format!("{DIR}/{release}.txt");
    let text = std::fs::read_to_string(&path).map_err(|error| format!("{path}: {error}"))?;
    let (base, changes) = match text.split_once('\n') {
        Some((first, rest)) if first.starts_with("base ") => (first.strip_prefix("base "), rest),
        _ => (None, text.as_str()),
    };
    let mut names = base.map_or_else(|| Ok(BTreeSet::new()), names_of)?;
    for change in changes.lines() {
        match change.strip_prefix('-') {
            Some(removed) => names.remove(removed),
            None => names.insert(change.to_owned()),
        };
    }
    Ok(names)
}

fn list(names: &BTreeSet<String>, base: Option<(&str, &BTreeSet<String>)>) -> String {
    let Some((release, before)) = base else {
        return names.iter().map(|name| format!("{name}\n")).collect();
    };
    let changes = names.symmetric_difference(before).map(|name| {
        let removed = if names.contains(name) { "" } else { "-" };
        format!("{removed}{name}\n")
    });
    std::iter::once(format!("base {release}\n"))
        .chain(changes)
        .collect()
}

fn run(version: &str) -> Result<String, String> {
    let tag = std::env::var("RELEASE_REF")
        .ok()
        .filter(|given| !given.is_empty())
        .unwrap_or_else(|| format!("v{version}"));
    let listed = git(&["ls-tree", "-r", "--name-only", &tag])?;
    let mut names = BTreeSet::new();
    let mut outcomes = BTreeSet::new();
    let mut used = 0;
    for name in super::gen_docs::pytext::splitlines(&listed) {
        if !scanned(name) {
            continue;
        }
        let text = git(&["show", &format!("{tag}:{name}")])?;
        if !text.contains(DERIVE) {
            continue;
        }
        used += 1;
        outcomes.extend(
            outcome_types(&text)
                .into_iter()
                .map(|kind| format!("outcome:{kind}")),
        );
        names.extend(fields(&text));
        names.extend(RENAME.captures_iter(&text).map(|found| found[1].to_owned()));
        names.extend(ALIAS.captures_iter(&text).map(|found| found[1].to_owned()));
    }
    if outcomes.is_empty() {
        return Err(format!("no Outcome enum found at {tag}"));
    }
    names.extend(outcomes);
    let base = earlier_release(version)?;
    let before = base.as_deref().map(names_of).transpose()?;
    let text = list(&names, base.as_deref().zip(before.as_ref()));
    let path = format!("{DIR}/{version}.txt");
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("{path}: {error}"))?;
    out.write_all(text.as_bytes())
        .map_err(|error| format!("{path}: {error}"))?;
    Ok(format!(
        "wrote {path}: {} names from {used} files",
        names.len()
    ))
}

pub fn main(args: &[String]) -> i32 {
    let [version] = args else {
        eprintln!("{USAGE}");
        return 1;
    };
    match run(version) {
        Ok(report) => {
            println!("{report}");
            0
        }
        Err(problem) => {
            eprintln!("wire-fields: {problem}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_before_a_double_colon_is_no_field() {
        let text = "pub struct A {\n    pub name: String,\n    other::path: x,\n    pub(crate) kind : u8,\n}\nlet x = y\n   ::z;\n";
        assert_eq!(fields(text), ["name", "kind"]);
    }

    #[test]
    fn a_list_with_a_base_holds_only_what_changed() {
        let names = |text: &str| text.split(' ').map(str::to_owned).collect::<BTreeSet<_>>();
        let before = names("age gone kept");
        let now = names("added age kept");
        assert_eq!(list(&now, None), "added\nage\nkept\n");
        assert_eq!(
            list(&now, Some(("1.2.0", &before))),
            "base 1.2.0\nadded\n-gone\n"
        );
        assert_eq!(list(&now, Some(("1.2.0", &now))), "base 1.2.0\n");
    }

    #[test]
    fn releases_are_ordered_by_number() {
        assert!(number("0.10.0") > number("0.9.1"));
        assert_eq!(number("known-gaps"), None);
    }

    #[test]
    fn outcome_variants_are_snake_cased_up_to_the_closing_brace() {
        let text = "pub enum Outcome {\n    Done,\n    NotReady { why: String },\n}\n    After,\n";
        assert_eq!(
            outcome_types(text).into_iter().collect::<Vec<_>>(),
            ["done", "not_ready"]
        );
    }

    #[test]
    fn release_sources_are_scanned_and_tools_and_tests_are_not() {
        assert!(scanned("src/protocol.rs"));
        assert!(scanned("crates/langspan-core/src/protocol.rs"));
        assert!(!scanned("crates/langspan-core/tests/golden.rs"));
        assert!(!scanned("tools/gate-checks/src/cmd/wire_fields.rs"));
        assert!(!scanned("src/skill.md"));
    }
}
