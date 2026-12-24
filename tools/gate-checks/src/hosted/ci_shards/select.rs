use super::args::Parsed;
use super::{Failure, MAX_LIST_BYTES, checked, read_bounded};
use regex::Regex;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const FALLBACK_EXACT: [&str; 7] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "build.rs",
    "deny.toml",
    "release-please-config.json",
    ".release-please-manifest.json",
];
const FALLBACK_BASENAMES: [&str; 3] = ["Cargo.toml", "Cargo.lock", "build.rs"];
const FALLBACK_PREFIXES: [&str; 20] = [
    ".cargo/",
    ".config/",
    ".github/",
    "scripts/",
    ".langspan/",
    "crates/langspan-core/",
    "crates/langspan-graph/src/",
    "crates/langspan-windows/",
    "src/",
    "tests/support/",
    "tests/common/",
    "tests/fixtures/",
    "tests/golden/",
    "tests/live/",
    "crates/langspan-graph/tests/support/",
    "crates/langspan-graph/tests/common/",
    "fixtures/",
    "clients/",
    "packaging/",
    "fuzz/",
];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

static READS_TESTS: LazyLock<Regex> =
    LazyLock::new(|| re(r#"tests/|"tests"|ls-files|read_dir|WalkDir|walkdir"#));
static ROOT_TEST_FILE: LazyLock<Regex> = LazyLock::new(|| re(r"\Atests/([A-Za-z0-9_]+)\.rs\z"));
static ROOT_TEST_SUBMODULE: LazyLock<Regex> =
    LazyLock::new(|| re(r"\Atests/([A-Za-z0-9_]+)/.+\.rs\z"));
static GRAPH_TEST_FILE: LazyLock<Regex> =
    LazyLock::new(|| re(r"\Acrates/langspan-graph/tests/([A-Za-z0-9_]+)(?:\.rs|/.+\.rs)\z"));
static CONTROL_CHARS: LazyLock<Regex> = LazyLock::new(|| re(r"[\r\n\t\x00-\x1f\x7f`]+"));

pub struct Selection {
    pub mode: &'static str,
    pub targets: Vec<String>,
    pub cargo_args: Vec<String>,
    pub filter: String,
    pub reason: String,
}

fn sanitize_reason(text: &str) -> String {
    let replaced = CONTROL_CHARS.replace_all(text, " ");
    crate::py::strip(&replaced).chars().take(240).collect()
}

fn full(reason: &str) -> Selection {
    Selection {
        mode: "full",
        targets: Vec::new(),
        cargo_args: Vec::new(),
        filter: String::new(),
        reason: sanitize_reason(reason),
    }
}

fn normalize_relpath(raw: &str) -> Option<&str> {
    let mut path = crate::py::strip(raw);
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || CONTROL_CHARS.is_match(path)
    {
        return None;
    }
    if path.split('/').any(|part| part == "..") {
        return None;
    }
    Some(path)
}

fn walk_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    let mut subdirs = Vec::new();
    for entry in entries {
        let path = entry.path();
        let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
        if path.is_dir() {
            if !is_link {
                subdirs.push(path);
            }
        } else if entry.file_name().to_string_lossy().ends_with(".rs") {
            out.push(path);
        }
    }
    for sub in subdirs {
        walk_sources(&sub, out);
    }
}

fn readers_of_tests(root: &str) -> std::io::Result<BTreeSet<(String, String)>> {
    let mut readers = BTreeSet::new();
    let tests_dir = Path::new(root).join("tests");
    let mut entries: Vec<String> = std::fs::read_dir(&tests_dir)?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<std::io::Result<_>>()?;
    entries.sort();
    for entry in entries {
        let relative = format!("tests/{entry}");
        let Some(caps) = ROOT_TEST_FILE.captures(&relative) else {
            continue;
        };
        let name = caps[1].to_string();
        let mut sources = vec![tests_dir.join(&entry)];
        walk_sources(&tests_dir.join(&name), &mut sources);
        for source in sources {
            let bytes = std::fs::read(&source)?;
            if READS_TESTS.is_match(&String::from_utf8_lossy(&bytes)) {
                readers.insert(("langspan".to_string(), name.clone()));
                break;
            }
        }
    }
    Ok(readers)
}

fn is_file(root: &str, path: &str) -> bool {
    Path::new(root).join(path).is_file()
}

fn select_paths(event: &str, paths: &[String], root: Option<&str>) -> Result<Selection, Failure> {
    if event != "pull_request" {
        let label = sanitize_reason(if event.is_empty() { "unknown" } else { event });
        return Ok(full(&format!(
            "full: event '{label}' always runs the full suite"
        )));
    }
    if paths.is_empty() {
        return Ok(full(
            "full: no changed paths resolved; falling back to the full suite",
        ));
    }
    let Some(root) = root else {
        return Ok(full(
            "full: no repository root to find the targets that read tests",
        ));
    };
    let mut selected: BTreeSet<(String, String)> = BTreeSet::new();
    let ratchets = || ("langspan".to_string(), "ratchets".to_string());
    for raw in paths {
        let Some(path) = normalize_relpath(raw) else {
            return Ok(full(&format!(
                "full: invalid or unsafe path '{}' requires the full suite",
                sanitize_reason(raw)
            )));
        };
        let basename = path.rsplit('/').next().unwrap_or(path);
        if FALLBACK_EXACT.contains(&path)
            || FALLBACK_BASENAMES.contains(&basename)
            || FALLBACK_PREFIXES.iter().any(|p| path.starts_with(p))
        {
            return Ok(full(&format!(
                "full: fallback path '{path}' requires the full suite"
            )));
        }
        if let Some(caps) = ROOT_TEST_FILE.captures(path) {
            let name = &caps[1];
            if name == "mod" || !is_file(root, path) {
                return Ok(full(&format!(
                    "full: test path '{path}' cannot be mapped safely; falling back to the full suite"
                )));
            }
            selected.insert(("langspan".into(), name.into()));
            selected.insert(ratchets());
            continue;
        }
        if let Some(caps) = ROOT_TEST_SUBMODULE.captures(path) {
            let name = &caps[1];
            if !(is_file(root, &format!("tests/{name}.rs")) && is_file(root, path)) {
                return Ok(full(&format!(
                    "full: test submodule '{path}' has no parent test target; falling back to the full suite"
                )));
            }
            selected.insert(("langspan".into(), name.into()));
            selected.insert(ratchets());
            continue;
        }
        if let Some(caps) = GRAPH_TEST_FILE.captures(path) {
            let name = &caps[1];
            let program = format!("crates/langspan-graph/tests/{name}.rs");
            if name == "mod" || !is_file(root, path) || !is_file(root, &program) {
                return Ok(full(&format!(
                    "full: graph test path '{path}' cannot be mapped safely; falling back to the full suite"
                )));
            }
            selected.insert(("langspan-graph".into(), name.into()));
            selected.insert(ratchets());
            continue;
        }
        return Ok(full(&format!(
            "full: unmapped path '{path}' requires the full suite"
        )));
    }
    if selected.is_empty() {
        return Ok(full(
            "full: no targets mapped; falling back to the full suite",
        ));
    }
    match readers_of_tests(root) {
        Ok(readers) => selected.extend(readers),
        Err(_) => {
            return Ok(full(
                "full: could not read the test tree; falling back to the full suite",
            ));
        }
    }
    let mut targets = Vec::new();
    for (pkg, target) in &selected {
        targets.push(checked(&format!("{pkg}::{target}"), "binary id")?.to_string());
    }
    let mut names = BTreeSet::new();
    for (_, target) in &selected {
        names.insert(checked(target, "test target")?.to_string());
    }
    let mut cargo_args = vec!["--bin".to_string(), "langspan".to_string()];
    for name in names {
        cargo_args.push("--test".into());
        cargo_args.push(name);
    }
    let filter = targets
        .iter()
        .map(|id| format!("binary_id(={id})"))
        .collect::<Vec<_>>()
        .join(" | ");
    let reason = sanitize_reason(&format!(
        "selected {} target(s) for a test-only diff, readers of the test tree included",
        targets.len()
    ));
    Ok(Selection {
        mode: "selected",
        targets,
        cargo_args,
        filter,
        reason,
    })
}

fn nonblank(text: &str) -> Vec<String> {
    crate::py::splitlines(text)
        .into_iter()
        .filter(|line| !crate::py::strip(line).is_empty())
        .map(String::from)
        .collect()
}

fn read_stdin() -> Option<String> {
    let cap = MAX_LIST_BYTES as usize;
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(4 * cap as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) if e.utf8_error().error_len().is_none() && e.as_bytes().len() == 4 * cap => {
            let valid = e.utf8_error().valid_up_to();
            String::from_utf8(e.into_bytes()[..valid].to_vec()).ok()?
        }
        Err(_) => return None,
    };
    Some(text.chars().take(cap).collect())
}

fn changed_paths(args: &Parsed) -> Result<Vec<String>, Selection> {
    if args.from.is_some() || args.to.is_some() {
        let (from, to) = match (args.from.as_deref(), args.to.as_deref()) {
            (Some(from), Some(to)) if !from.is_empty() && !to.is_empty() => (from, to),
            _ => {
                return Err(full(
                    "full: incomplete git diff range; falling back to the full suite",
                ));
            }
        };
        let failed = || full("full: git diff failed; falling back to the full suite");
        let out = std::process::Command::new("git")
            .args([
                "--no-optional-locks",
                "diff",
                "--no-renames",
                "--name-only",
                from,
                to,
            ])
            .current_dir(args.root.as_deref().unwrap_or("."))
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|_| failed())?;
        if !out.status.success() {
            return Err(failed());
        }
        let text = String::from_utf8(out.stdout).map_err(|_| failed())?;
        return Ok(nonblank(&text));
    }
    if let Some(file) = &args.paths_file {
        let unreadable =
            || full("full: could not read changed paths; falling back to the full suite");
        let text = if file == "-" {
            read_stdin().ok_or_else(unreadable)?
        } else {
            let bytes = read_bounded(file, MAX_LIST_BYTES).map_err(|_| unreadable())?;
            String::from_utf8(bytes).map_err(|_| unreadable())?
        };
        return Ok(nonblank(&text));
    }
    Ok(args
        .paths
        .iter()
        .filter(|p| !crate::py::strip(p).is_empty())
        .cloned()
        .collect())
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

fn json_list(items: &[String]) -> String {
    let items: Vec<String> = items.iter().map(|s| json_string(s)).collect();
    format!("[{}]", items.join(", "))
}

pub fn run(args: &Parsed) -> Result<String, Failure> {
    let result = match changed_paths(args) {
        Ok(paths) => select_paths(&args.event, &paths, args.root.as_deref())?,
        Err(selection) => selection,
    };
    Ok(if args.github {
        format!(
            "select_mode={}\nselect_targets={}\nselect_filter={}\nselect_reason={}\n",
            result.mode,
            result.cargo_args.join(" "),
            result.filter,
            result.reason
        )
    } else {
        format!(
            "{{\"cargo_args\": {}, \"filter\": {}, \"mode\": {}, \"reason\": {}, \"targets\": {}}}\n",
            json_list(&result.cargo_args),
            json_string(&result.filter),
            json_string(result.mode),
            json_string(&result.reason),
            json_list(&result.targets)
        )
    })
}
