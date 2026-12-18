//! The threat model and `docs/usage.md` state the wire protocol version,
//! the oldest version still answered and the SQLite schema marker. Each statement is held to the constant it repeats:
//! `PROTOCOL_VERSION` and `OLDEST_PROTOCOL_VERSION` in `src/protocol.rs`, and
//! `SCHEMA_VERSION` in `src/store.rs`. Changing a constant without these
//! documents fails here. A document split into pages (`docs/usage.md` and the
//! pages under `docs/usage/`) is read as one. The threat model also names
//! releases (`vX.Y.Z`); each must be a release in `CHANGELOG.md`, which must
//! list the crate's own version. The status page's current summary names the
//! crate's version (`CARGO_PKG_VERSION`, from `Cargo.toml`), and every release
//! it names is in `CHANGELOG.md`; release-please bumps that summary in each
//! release PR.

use std::fs;
use std::path::Path;

const DOCUMENTS: &[&str] = &["docs/security/threat-model.md", "docs/usage.md"];

#[derive(Clone, Copy)]
struct Versions {
    protocol: u16,
    oldest: u16,
    schema: u16,
}

/// `SCHEMA_VERSION` is private to the store, so it is read from its source
/// line, `const SCHEMA_VERSION: i64 = N;`.
fn schema_version() -> u16 {
    let store = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/store.rs"))
        .expect("read src/store.rs");
    let line = store
        .lines()
        .find_map(|line| line.trim().strip_prefix("const SCHEMA_VERSION: i64 = "))
        .expect("src/store.rs declares `const SCHEMA_VERSION: i64 = N;`");
    line.trim_end_matches(';')
        .parse()
        .expect("SCHEMA_VERSION is a number")
}

fn code_versions() -> Versions {
    Versions {
        protocol: langspan::protocol::PROTOCOL_VERSION,
        oldest: langspan::protocol::OLDEST_PROTOCOL_VERSION,
        schema: schema_version(),
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .collect()
}

fn number(word: Option<&String>) -> Option<u16> {
    word.and_then(|word| word.parse().ok())
}

/// What a document says, in the forms the three documents use:
/// "Protocol 10" or "wire protocol is version 10"; "schema marker version
/// 4"; and the answered range, as "versions 3 to 10" or as the list
/// "version 9, 8, 7, 6, 5, 4 and 3 clients".
#[derive(Default)]
struct Stated {
    protocol: Vec<u16>,
    schema: Vec<u16>,
    ranges: Vec<(u16, u16)>,
    lists: Vec<Vec<u16>>,
}

fn stated(text: &str) -> Stated {
    let words = words(text);
    let at = |index: usize| words.get(index);
    let is = |index: usize, word: &str| at(index).is_some_and(|found| found == word);
    let mut found = Stated::default();
    for index in 0..words.len() {
        if is(index, "protocol") {
            if let Some(version) = number(at(index + 1)) {
                found.protocol.push(version);
            } else if is(index + 1, "is") && is(index + 2, "version") {
                found.protocol.extend(number(at(index + 3)));
            }
        }
        if is(index, "schema") && is(index + 1, "marker") && is(index + 2, "version") {
            found.schema.extend(number(at(index + 3)));
        }
        if is(index, "versions")
            && is(index + 2, "to")
            && let (Some(from), Some(to)) = (number(at(index + 1)), number(at(index + 3)))
        {
            found.ranges.push((from, to));
        }
        if is(index, "version") {
            let mut list = Vec::new();
            let mut next = index + 1;
            while let Some(version) = number(at(next)) {
                list.push(version);
                next += 1;
                if is(next, "and") {
                    next += 1;
                }
            }
            if list.len() > 1 && is(next, "clients") {
                found.lists.push(list);
            }
        }
    }
    found
}

fn problems(name: &str, text: &str, code: Versions) -> Vec<String> {
    let found = stated(text);
    let mut problems = Vec::new();
    if found.protocol.is_empty() {
        problems.push(format!("{name} states no protocol version"));
    }
    for version in found.protocol {
        if version != code.protocol {
            problems.push(format!(
                "{name} says protocol {version}; PROTOCOL_VERSION is {}",
                code.protocol
            ));
        }
    }
    if found.schema.is_empty() {
        problems.push(format!("{name} states no schema marker version"));
    }
    for version in found.schema {
        if version != code.schema {
            problems.push(format!(
                "{name} says schema marker version {version}; SCHEMA_VERSION is {}",
                code.schema
            ));
        }
    }
    if found.ranges.is_empty() && found.lists.is_empty() {
        problems.push(format!("{name} states no oldest answered version"));
    }
    for (from, to) in found.ranges {
        if (from, to) != (code.oldest, code.protocol) {
            problems.push(format!(
                "{name} says versions {from} to {to}; the code answers {} to {}",
                code.oldest, code.protocol
            ));
        }
    }
    let answered: Vec<u16> = (code.oldest..code.protocol).rev().collect();
    for list in found.lists {
        if list != answered {
            problems.push(format!(
                "{name} lists versions {list:?} as answered; the code answers {answered:?} \
                 below {}",
                code.protocol
            ));
        }
    }
    problems
}

/// The document's text: the file, then each page in the directory of the
/// same name (`docs/usage/` for `docs/usage.md`), in file-name order.
fn document(root: &Path, name: &str) -> String {
    let mut text = fs::read_to_string(root.join(name)).expect("read the document");
    let Ok(entries) = fs::read_dir(root.join(name.trim_end_matches(".md"))) else {
        return text;
    };
    let mut pages: Vec<_> = entries
        .map(|entry| entry.expect("list the document's pages").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    pages.sort();
    for page in pages {
        text.push('\n');
        text.push_str(&fs::read_to_string(&page).expect("read a page of the document"));
    }
    text
}

fn check(code: Versions) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    DOCUMENTS
        .iter()
        .flat_map(|name| problems(name, &document(root, name), code))
        .collect()
}

/// The releases in `CHANGELOG.md`, as `vX.Y.Z`, from its headings:
/// `## [X.Y.Z](...)`, or `## X.Y.Z (date)` for the first release.
fn released(changelog: &str) -> Vec<String> {
    changelog
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .filter_map(|line| {
            let line = line.strip_prefix('[').unwrap_or(line);
            line.split([']', ' ']).next()
        })
        .map(|version| format!("v{version}"))
        .collect()
}

/// Every `vX.Y.Z` the text names, except a format example ("like `v1.2.3`").
fn named_releases(text: &str) -> Vec<String> {
    let words = words(text);
    words
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            index
                .checked_sub(1)
                .and_then(|i| words.get(i))
                .is_none_or(|w| w != "like")
        })
        .map(|(_, word)| word)
        .filter(|word| {
            word.strip_prefix('v').is_some_and(|rest| {
                let parts: Vec<_> = rest.split('.').collect();
                parts.len() == 3 && parts.iter().all(|part| part.parse::<u32>().is_ok())
            })
        })
        .cloned()
        .collect()
}

fn release_problems(name: &str, text: &str, released: &[String]) -> Vec<String> {
    named_releases(text)
        .into_iter()
        .filter(|version| !released.contains(version))
        .map(|version| format!("{name} names {version}, which is not a release in CHANGELOG.md"))
        .collect()
}

#[test]
fn the_release_finder_skips_a_format_example() {
    let text = "Releases since v0.1.0. Observed on v0.9.0 (run 1). Must look like `v1.2.3`.";
    assert_eq!(named_releases(text), ["v0.1.0", "v0.9.0"]);
    let changelog = "# Changelog\n\n## [0.9.0](https://x) (2026-11-28)\n\n### Bug Fixes\n\n\
        ## 0.1.0 (2026-11-25)\n";
    assert_eq!(released(changelog), ["v0.9.0", "v0.1.0"]);
    assert!(release_problems("doc", text, &released(changelog)).is_empty());
    assert_eq!(
        release_problems("doc", text, &["v0.9.0".to_string()]),
        ["doc names v0.1.0, which is not a release in CHANGELOG.md"]
    );
}

#[test]
fn the_threat_model_names_only_published_releases() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let changelog = fs::read_to_string(root.join("CHANGELOG.md")).expect("read CHANGELOG.md");
    let released = released(&changelog);
    assert!(
        released.contains(&format!("v{}", env!("CARGO_PKG_VERSION"))),
        "CHANGELOG.md has no release for the crate's version {}",
        env!("CARGO_PKG_VERSION")
    );
    let name = "docs/security/threat-model.md";
    let text = fs::read_to_string(root.join(name)).expect("read the threat model");
    assert!(!named_releases(&text).is_empty(), "{name} names no release");
    let problems = release_problems(name, &text, &released);
    assert!(
        problems.is_empty(),
        "Name only published releases:\n{}",
        problems.join("\n")
    );
}

const STATUS: &str = "docs/IMPLEMENTATION_STATUS.md";

#[test]
fn current_release_dates_live_in_the_changelog() {
    let text = include_str!("../docs/IMPLEMENTATION_STATUS.md");
    let summary = text.split("\n## ").nth(1).expect("current summary");
    let heading = summary.lines().next().expect("summary heading");
    assert_eq!(
        heading.split(" <!--").next().unwrap(),
        format!("Current summary: version {}", env!("CARGO_PKG_VERSION"))
    );
    assert!(
        summary.contains("[CHANGELOG.md](../CHANGELOG.md)."),
        "refer readers to the changelog for the current release date"
    );
}

/// The version the status page's `## Current summary` heading names, as
/// "## Current summary: version X.Y.Z"; `None` without that heading.
fn summary_version(text: &str) -> Option<&str> {
    let heading = text
        .lines()
        .find_map(|line| line.strip_prefix("## Current summary"))?;
    let words: Vec<&str> = heading.split_whitespace().collect();
    let at = words.iter().position(|word| *word == "version")?;
    words
        .get(at + 1)
        .map(|word| word.trim_end_matches([',', '.']))
}

fn status_problems(text: &str, crate_version: &str, released: &[String]) -> Vec<String> {
    let mut problems = match summary_version(text) {
        Some(version) if version == crate_version => Vec::new(),
        Some(version) => vec![format!(
            "{STATUS} summarises version {version}; Cargo.toml is at {crate_version}"
        )],
        None => vec![format!(
            "{STATUS} has no `## Current summary: version X.Y.Z` heading"
        )],
    };
    problems.extend(release_problems(STATUS, text, released));
    problems
}

#[test]
fn the_status_check_refuses_another_version() {
    let released = ["v0.9.0".to_string(), "v0.10.0".to_string()];
    let current = "# Status\n\n## Current summary: version 0.10.0, 28 November 2026\n";
    assert!(status_problems(current, "0.10.0", &released).is_empty());
    assert_eq!(
        status_problems(current, "0.11.0", &released),
        [format!(
            "{STATUS} summarises version 0.10.0; Cargo.toml is at 0.11.0"
        )]
    );
    assert_eq!(
        status_problems(
            "## Current summary, 25 November 2026\n",
            "0.10.0",
            &released
        ),
        [format!(
            "{STATUS} has no `## Current summary: version X.Y.Z` heading"
        )]
    );
    assert_eq!(
        status_problems(
            &format!("{current}Published as v0.12.0.\n"),
            "0.10.0",
            &released
        ),
        [format!(
            "{STATUS} names v0.12.0, which is not a release in CHANGELOG.md"
        )]
    );
}

#[test]
fn the_status_page_summarises_the_crate_version() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let changelog = fs::read_to_string(root.join("CHANGELOG.md")).expect("read CHANGELOG.md");
    let text = fs::read_to_string(root.join(STATUS)).expect("read the status page");
    let problems = status_problems(&text, env!("CARGO_PKG_VERSION"), &released(&changelog));
    assert!(
        problems.is_empty(),
        "Bring the status page up to date with the code:\n{}",
        problems.join("\n")
    );
}

/// The marker release-please's generic updater looks for: it rewrites the
/// version on each line that carries it.
const RELEASE_MARKER: &str = "x-release-please-version";

/// Lines of the status page that state `version` (not as a `vX.Y.Z` release
/// name, nor as another tool's version such as `cargo-audit 0.23.0`) without
/// the release marker, which a release PR would leave behind.
fn unmarked_version_lines<'a>(text: &'a str, version: &str) -> Vec<&'a str> {
    text.lines()
        .filter(|line| {
            line.match_indices(version).any(|(at, _)| {
                let before = line.get(..at).unwrap_or("");
                let tool = before
                    .strip_suffix(' ')
                    .and_then(|b| b.rsplit(' ').next())
                    .is_some_and(|word| word.contains('-'));
                !before.ends_with('v') && !tool
            })
        })
        .filter(|line| !line.contains(RELEASE_MARKER))
        .collect()
}

#[test]
fn the_marker_finder_skips_release_names_and_marked_lines() {
    let text = format!(
        "## Current summary: version 0.11.0, 28 November 2026 <!-- {RELEASE_MARKER} -->\n\
         The crate is at 0.11.0.\nReleases to v0.11.0.\n"
    );
    assert_eq!(
        unmarked_version_lines(&text, "0.11.0"),
        ["The crate is at 0.11.0."]
    );
    assert!(unmarked_version_lines("Installed cargo-audit 0.11.0 here.", "0.11.0").is_empty());
}

/// A release PR bumps `Cargo.toml`, so it must bump the status page's
/// summary too, or main goes red the moment it merges (#644).
/// `release-please-config.json` lists the page as a generic extra file, and
/// every line stating the crate's version carries the marker.
#[test]
fn the_release_pr_bumps_the_status_page() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let config: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root.join("release-please-config.json"))
            .expect("read release-please-config.json"),
    )
    .expect("release-please-config.json parses");
    let entry = serde_json::json!({ "type": "generic", "path": STATUS });
    let listed = config["packages"]["."]["extra-files"]
        .as_array()
        .is_some_and(|extra| extra.contains(&entry));
    assert!(
        listed,
        "release-please-config.json doesn't bump {STATUS}: add {entry} to extra-files"
    );
    let text = fs::read_to_string(root.join(STATUS)).expect("read the status page");
    let unmarked = unmarked_version_lines(&text, env!("CARGO_PKG_VERSION"));
    assert!(
        unmarked.is_empty(),
        "End each line of {STATUS} that states the crate's version with \
         `<!-- {RELEASE_MARKER} -->` so a release PR updates it:\n{}",
        unmarked.join("\n")
    );
}

#[test]
fn the_finder_reads_the_forms_the_documents_use() {
    let text = "Protocol 10 (versions 3 to 10 answered). The current wire protocol \
        is version 10 and the SQLite schema\nmarker version 4. (version 9, 8, 7, 6, 5, \
        4 and 3 clients are still answered). A client of protocol version 7 or \
        earlier is told; version 3 clients get less.";
    let found = stated(text);
    assert_eq!(found.protocol, [10, 10]);
    assert_eq!(found.schema, [4]);
    assert_eq!(found.ranges, [(3, 10)]);
    assert_eq!(found.lists, [vec![9, 8, 7, 6, 5, 4, 3]]);
}

#[test]
fn a_split_document_includes_its_pages() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = document(root, "docs/usage.md");
    let mcp = fs::read_to_string(root.join("docs/usage/mcp.md")).unwrap();
    assert!(text.contains(&mcp), "docs/usage/mcp.md is not read");
}

#[test]
fn the_documents_state_the_versions_in_the_code() {
    let problems = check(code_versions());
    assert!(
        problems.is_empty(),
        "Update these to match the constants in src/protocol.rs and src/store.rs:\n{}",
        problems.join("\n")
    );
}

#[test]
fn a_changed_constant_fails_for_every_document() {
    let code = code_versions();
    for changed in [
        Versions {
            protocol: code.protocol + 1,
            ..code
        },
        Versions {
            oldest: code.oldest + 1,
            ..code
        },
        Versions {
            schema: code.schema + 1,
            ..code
        },
    ] {
        let problems = check(changed);
        for name in DOCUMENTS {
            assert!(
                problems.iter().any(|problem| problem.starts_with(name)),
                "{name} would not fail: {problems:?}"
            );
        }
    }
}
