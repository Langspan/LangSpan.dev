//! The tool table in `docs/usage/mcp.md` is held to
//! `langspan::mcp::TOOL_NAMES`, and the command reference in
//! `docs/reference/cli.md` and the feature map to the commands the help shows.

//!
//! The tool table and ADR 0037's capability table are generated from
//! `docs/tables/` by `gate-checks gen-docs`; the last test holds them to
//! their entries by running it as a child process. The generator's own
//! tests are in `tools/gate-checks/tests/gen_docs.rs`.

#[allow(dead_code)]
#[path = "../../src/cli/help.rs"]
mod help;

use crate::support;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[test]
fn the_usage_tool_table_names_exactly_the_listed_tools() {
    let page = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/usage/mcp.md"))
        .expect("docs/usage/mcp.md is the MCP page");
    let rows: Vec<&str> = page
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|line| line.split('`').next())
        .collect();
    if let Err(problem) = langspan::mcp::compare_tool_names(rows) {
        panic!("the tool table in docs/usage/mcp.md: {problem}");
    }
}

/// The command each form names: its first word, and its second when the
/// first leads a group of subcommands (two or more forms whose second word
/// is a subcommand, as `graph references` and `graph map` are).
fn command_names(forms: &[&str]) -> BTreeSet<String> {
    let subcommand = |word: &str| {
        word.len() >= 3
            && word.starts_with(|c: char| c.is_ascii_lowercase())
            && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    };
    let mut groups: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for form in forms {
        let mut words = form.split_whitespace();
        if let (Some(first), Some(second)) = (words.next(), words.next())
            && subcommand(second)
        {
            groups.entry(first).or_default().insert(second);
        }
    }
    let grouped = |first: &str, second: &str| {
        groups
            .get(first)
            .is_some_and(|group| group.len() >= 2 && group.contains(second))
    };
    forms
        .iter()
        .filter_map(|form| {
            let mut words = form.split_whitespace();
            let first = words.next()?;
            Some(match words.next() {
                Some(second) if grouped(first, second) => format!("{first} {second}"),
                _ => first.to_owned(),
            })
        })
        .collect()
}

/// Whether `page` names `langspan NAME` as a whole command, not as the start
/// of a longer one (`langspan check` in `langspan check-in`).
fn names_command(page: &str, name: &str) -> bool {
    let needle = format!("langspan {name}");
    page.match_indices(&needle).any(|(at, _)| {
        page[at + needle.len()..]
            .chars()
            .next()
            .is_none_or(|next| !(next.is_ascii_lowercase() || next == '-'))
    })
}

#[test]
fn the_command_name_reader_groups_subcommands_only() {
    let forms = [
        "graph references w name",
        "graph map w",
        "policy w",
        "policy set w conflict refuse --request-id r1",
        "status --mine",
        "status --all",
        "land COMMIT",
        "land",
    ];
    let names: Vec<String> = command_names(&forms).into_iter().collect();
    let expected = ["graph map", "graph references", "land", "policy", "status"];
    assert_eq!(names, expected);
    assert!(names_command("Run `langspan land`.", "land"));
    assert!(!names_command("Run `langspan check-in`.", "check"));
}

#[test]
fn the_command_reference_names_every_command() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let page = fs::read_to_string(root.join("docs/reference/cli.md")).unwrap();
    let forms = forms();
    let forms: Vec<&str> = forms.iter().map(String::as_str).collect();
    let names = command_names(&forms);
    assert!(names.len() > 40, "read only {} commands", names.len());
    let missing: Vec<&String> = names
        .iter()
        .filter(|name| !names_command(&page, name))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/reference/cli.md has no row for these commands; add one to its \
         table for that task, naming `langspan COMMAND`: {missing:?}"
    );
}

/// The words of each command form in the help, the first of a choice.
fn forms() -> Vec<String> {
    let first = |word: &&'static str| word.split('|').next();
    (help::entries().iter())
        .map(|entry| {
            entry
                .words
                .iter()
                .filter_map(first)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

const FEATURE_MAP: &str = "docs/feature-map.json";
const STATUSES: &[&str] = &["released", "on trunk", "proposed"];

fn feature_map() -> serde_json::Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = fs::read_to_string(root.join(FEATURE_MAP))
        .unwrap_or_else(|error| panic!("{FEATURE_MAP}: {error}; the feature map is required"));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{FEATURE_MAP}: {error}"))
}

/// Each feature of the map, with the name of its area.
fn features(map: &serde_json::Value) -> Vec<(String, serde_json::Value)> {
    let areas = map["areas"]
        .as_array()
        .expect("the map has an `areas` list");
    areas
        .iter()
        .flat_map(|area| {
            let name = area["name"].as_str().expect("each area has a `name`");
            let list = area["features"]
                .as_array()
                .expect("each area has `features`");
            list.iter()
                .map(move |feature| (name.to_owned(), feature.clone()))
        })
        .collect()
}

fn strings(feature: &serde_json::Value, field: &str) -> Vec<String> {
    feature[field]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|item| item.as_str().expect("a list of strings").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// What `field` names across the map, against what the product has: the
/// names missing from the map and the names the product doesn't have.
fn held_to(
    map: &serde_json::Value,
    field: &str,
    product: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let named: BTreeSet<String> = features(map)
        .iter()
        .flat_map(|(_, feature)| strings(feature, field))
        .collect();
    (
        product.difference(&named).cloned().collect(),
        named.difference(product).cloned().collect(),
    )
}

#[test]
fn the_feature_map_names_every_command() {
    let map = feature_map();
    let commands: BTreeSet<String> = forms()
        .iter()
        .filter_map(|form| form.split_whitespace().next().map(str::to_owned))
        .collect();
    assert!(commands.len() > 30, "read only {} commands", commands.len());

    let mut problems = Vec::new();
    let (missing, unknown) = held_to(&map, "commands", &commands);
    for name in missing {
        problems.push(format!(
            "the command {name:?} has no feature: add it to the \"commands\" of the \
             feature in {FEATURE_MAP} a user would look for it under, then run \
             `bash scripts/gate-checks.sh gen-docs`"
        ));
    }
    for name in unknown {
        problems.push(format!(
            "{FEATURE_MAP} names the command {name:?}, which src/cli/help.rs \
             doesn't show: remove it or correct its name"
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn every_feature_names_a_status_and_paths_that_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let map = feature_map();
    let all = features(&map);
    assert!(all.len() > 20, "read only {} features", all.len());
    let mut problems = Vec::new();
    let mut ids = BTreeSet::new();
    for (area, feature) in &all {
        let id = feature["id"].as_str().unwrap_or("").to_owned();
        let at = format!("{FEATURE_MAP}: {area} › {id:?}");
        if id.is_empty() || !ids.insert(id.clone()) {
            problems.push(format!(
                "{at}: give each feature a unique, non-empty \"id\""
            ));
        }
        for field in ["name", "summary"] {
            if feature[field].as_str().is_none_or(str::is_empty) {
                problems.push(format!("{at}: add its \"{field}\""));
            }
        }
        let status = feature["status"].as_str().unwrap_or("");
        if !STATUSES.contains(&status) {
            problems.push(format!(
                "{at}: \"status\" is {status:?}; use one of {STATUSES:?}"
            ));
        }
        if status == "proposed" {
            if feature["issue"].as_u64().is_none() {
                problems.push(format!(
                    "{at}: a proposed feature names its roadmap \"issue\" number"
                ));
            }
        } else {
            for field in ["where", "modules", "docs", "tests"] {
                if strings(feature, field).is_empty() {
                    problems.push(format!("{at}: a built feature lists its \"{field}\""));
                }
            }
            if feature["verify"].as_str().is_none_or(str::is_empty) {
                problems.push(format!(
                    "{at}: add \"verify\", the command or browser check that shows it working"
                ));
            }
        }
        for field in ["modules", "docs", "tests"] {
            for path in strings(feature, field) {
                let file = path.split('#').next().unwrap_or(&path);
                if !root.join(file).exists() {
                    problems.push(format!(
                        "{at}: \"{field}\" names {path}, which doesn't exist; correct the path \
                         or remove it"
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_generated_tables_match_their_entries() {
    let output = support::gate_checks_command("gen-docs")
        .args(["--check", "--root", env!("CARGO_MANIFEST_DIR")])
        .output()
        .expect("run gate-checks gen-docs");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{report}");
}
