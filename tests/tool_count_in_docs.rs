//! No document states how many MCP tools there are. The set of tools is
//! written once, as `langspan::mcp::TOOL_NAMES`; a count written in prose goes
//! stale with the next tool and makes every branch that adds one conflict.
//! The tool table in `docs/usage/mcp.md` is held to that list by name, and
//! the command reference in `docs/reference/cli.md` to the parser's command
//! table by name.

//!
//! The tool table and ADR 0037's capability table are generated from
//! `docs/tables/` by `scripts/gen-docs.py`; the last two tests hold them to
//! their entries and run the generator's own tests. Both run the Python
//! script as a child process, since the script is what they verify.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Written in batches by the maintainers, not by a pull request that adds a
/// tool; their stated counts are theirs to remove.
const MAINTAINER_FILES: &[&str] = &["docs/IMPLEMENTATION_STATUS.md", "docs/HANDOFF.md"];

const NUMBER_WORDS: &[&str] = &[
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "thirtieth",
];

fn is_digits(word: &str) -> bool {
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

fn is_number_word(word: &str) -> bool {
    word.split('-')
        .all(|part| NUMBER_WORDS.contains(&part) || is_digits(part))
}

fn is_tool(word: &str) -> bool {
    word == "tool" || word == "tools"
}

/// Phrases that state a count of tools: a numeral before "tools" or "MCP
/// tools" ("24 tools", "(21 tools)"), or a number word or ordinal before "MCP
/// tool(s)" ("Twenty-three MCP tools", "the ninth MCP tool"), with no punctuation after either.
fn stated_counts(text: &str) -> Vec<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            let word = word.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '-');
            if word.ends_with(|c: char| c.is_alphanumeric() || c == '-') {
                word.to_lowercase()
            } else {
                String::new()
            }
        })
        .collect();
    let tail: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_lowercase()
        })
        .collect();
    let mut found = Vec::new();
    for (index, word) in words.iter().enumerate() {
        let mcp = words.get(index + 1).is_some_and(|next| next == "mcp");
        let tool_next = tail.get(index + 1).is_some_and(|next| is_tool(next));
        let tool_after = tail.get(index + 2).is_some_and(|after| is_tool(after));
        let states = if is_digits(word) {
            tool_next || (mcp && tool_after)
        } else {
            is_number_word(word) && mcp && tool_after
        };
        if states {
            found.push(tail[index..(index + 3).min(tail.len())].join(" "));
        }
    }
    found
}

fn markdown_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" {
                markdown_files(&path, found);
            }
        } else if name.ends_with(".md") {
            found.push(path);
        }
    }
}

#[test]
fn the_count_finder_catches_the_forms_documents_have_used() {
    for stated in [
        "The MCP server has 24 tools (`src/mcp.rs`,",
        "| CLI + MCP | Twenty-three MCP tools, with CLI access",
        "A new MCP tool, `langspan_commit_mine` (21 tools); later",
        "and the ninth MCP\ntool, `langspan_changes`, return",
        "All 24 tools are always listed.",
    ] {
        assert!(!stated_counts(stated).is_empty(), "{stated:?}");
    }
    for unstated in [
        "Both tools need a timeout.",
        "Session was asked, with tools forbidden, whether",
        "The MCP briefing tool counts as delivery",
        "a new MCP tool, `langspan_land_cancel`",
        "exit code 2 tells the agent",
        "13%, tool errors rose to six times",
        "fell by 13% tool calls",
        "about 1.5 tools per turn",
        "rose to 7, tools stayed",
        "in 40 s, MCP tools waited",
    ] {
        assert_eq!(
            stated_counts(unstated),
            Vec::<String>::new(),
            "{unstated:?}"
        );
    }
}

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

#[test]
fn no_document_states_how_many_tools_there_are() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    markdown_files(root, &mut files);
    files.sort();
    assert!(files.iter().any(|path| path.ends_with("README.md")));
    let mut problems = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if MAINTAINER_FILES.contains(&relative.as_str()) {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        for stated in stated_counts(&text) {
            problems.push(format!("{relative}: \"{stated}\""));
        }
    }
    assert!(
        problems.is_empty(),
        "These state a number of MCP tools, which goes stale when a tool is \
         added. Name the tools or point at TOOL_NAMES in src/mcp.rs instead:\n{}",
        problems.join("\n")
    );
}

/// The command forms of the parser's option table, `COMMANDS` in
/// `src/cli/run/option_table.rs`, read from its source text: that table is
/// test code of the binary, so it can't be imported here.
fn command_forms(source: &str) -> Vec<String> {
    let start = source
        .find("pub(crate) const COMMANDS")
        .expect("option_table.rs declares COMMANDS");
    let body = &source[start..];
    let end = body.find("\n];").expect("COMMANDS ends with `];`");
    body[..end]
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().strip_prefix('"')?.split('"').next())
        .map(str::to_owned)
        .collect()
}

/// The command each form names: its first word, and its second when the
/// first leads a group of subcommands (two or more forms whose second word
/// is a subcommand, as `graph symbol` and `graph map` are).
fn command_names(forms: &[String]) -> BTreeSet<String> {
    // Placeholders are short (`w`, `s1`) or hold digits or dots; options
    // start with `-`.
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
/// of a longer one (`langspan land` in `langspan land-queue`).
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
    let forms: Vec<String> = [
        "graph symbol w name",
        "graph map w",
        "policy w",
        "policy set w conflict refuse --request-id r1",
        "ship feat c1",
        "status --mine",
        "status --all",
        "land w --onto main --name n b",
        "land",
    ]
    .map(str::to_owned)
    .to_vec();
    let names: Vec<String> = command_names(&forms).into_iter().collect();
    let expected = [
        "graph map",
        "graph symbol",
        "land",
        "policy",
        "ship",
        "status",
    ];
    assert_eq!(names, expected);
    assert!(names_command("Run `langspan land`.", "land"));
    assert!(!names_command("Run `langspan land-queue`.", "land"));
    let source = "pub(crate) const COMMANDS: &[&str] = &[\n    \"setup\",\n    // a note\n    \"graph map w\",\n];";
    assert_eq!(command_forms(source), ["setup", "graph map w"]);
}

#[test]
fn the_command_reference_names_every_command() {
    // Issue #766: the command reference is written by hand, so that a help
    // wording change doesn't make it stale, and held complete here: a new
    // command fails this test until it has a row.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = fs::read_to_string(root.join("src/cli/run/option_table.rs")).unwrap();
    let page = fs::read_to_string(root.join("docs/reference/cli.md")).unwrap();
    let names = command_names(&command_forms(&source));
    assert!(names.len() > 50, "read only {} commands", names.len());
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

/// The strings of `const NAME: [&str; N] = [ ... ];` in `source`, as
/// `SECTIONS` in `src/cli/live.rs` declares the terminal Live sections.
fn string_array(source: &str, name: &str) -> Vec<String> {
    let start = source
        .find(&format!("const {name}:"))
        .unwrap_or_else(|| panic!("no `const {name}` array"));
    let body = &source[start..];
    let end = body.find("\n];").expect("the array ends with `];`");
    body[..end]
        .lines()
        .skip(1)
        .filter_map(|line| line.trim().strip_prefix('"')?.split('"').next())
        .map(str::to_owned)
        .collect()
}

/// The names of the dashboard's view buttons, `id="view-..."` in
/// `src/dashboard/dashboard.html`.
fn dashboard_views(page: &str) -> Vec<String> {
    page.lines()
        .filter(|line| line.contains("<button") && line.contains("id=\"view-"))
        .filter_map(|line| {
            let label = line.split('>').nth(1)?;
            Some(label.split('<').next()?.trim().to_owned())
        })
        .collect()
}

#[test]
fn the_feature_map_readers_find_sections_and_views() {
    let source = "const SECTIONS: [&str; 2] = [\n    \"Overview\",\n    \"Active holds\",\n];";
    assert_eq!(
        string_array(source, "SECTIONS"),
        ["Overview", "Active holds"]
    );
    let page = "<div class=\"views\">\n    <button class=\"button\" type=\"button\" id=\"view-live\" aria-pressed=\"true\">Live</button>\n    <button type=\"button\" id=\"token-save\">Connect</button>\n    <button class=\"button\" type=\"button\" id=\"view-replay\" hidden>Replay</button>\n</div>";
    assert_eq!(dashboard_views(page), ["Live", "Replay"]);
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
fn the_feature_map_names_every_command_and_view() {
    // The feature map is the shared vocabulary of what a user can do: a
    // command or a screen it leaves out has no name an agent and a person
    // agree on, so a new one fails here until it has a place.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let map = feature_map();
    let table = fs::read_to_string(root.join("src/cli/run/option_table.rs")).unwrap();
    let commands: BTreeSet<String> = command_forms(&table)
        .iter()
        .filter_map(|form| form.split_whitespace().next().map(str::to_owned))
        .collect();
    let live = fs::read_to_string(root.join("src/cli/live.rs")).unwrap();
    let sections: BTreeSet<String> = string_array(&live, "SECTIONS").into_iter().collect();
    let page = fs::read_to_string(root.join("src/dashboard/dashboard.html")).unwrap();
    let views: BTreeSet<String> = dashboard_views(&page).into_iter().collect();
    assert!(commands.len() > 50, "read only {} commands", commands.len());
    assert!(
        sections.len() >= 9,
        "read only {} Live sections",
        sections.len()
    );
    assert!(
        views.len() >= 4,
        "read only {} dashboard views",
        views.len()
    );

    let mut problems = Vec::new();
    for (field, what, product, source) in [
        (
            "commands",
            "command",
            &commands,
            "src/cli/run/option_table.rs",
        ),
        (
            "live_sections",
            "terminal Live section",
            &sections,
            "src/cli/live.rs SECTIONS",
        ),
        (
            "dashboard_views",
            "dashboard view",
            &views,
            "src/dashboard/dashboard.html",
        ),
    ] {
        let (missing, unknown) = held_to(&map, field, product);
        for name in missing {
            problems.push(format!(
                "the {what} {name:?} has no feature: add it to the \"{field}\" of the \
                 feature in {FEATURE_MAP} a user would look for it under, then run \
                 `python3 scripts/gen-docs.py`"
            ));
        }
        for name in unknown {
            problems.push(format!(
                "{FEATURE_MAP} names the {what} {name:?}, which {source} doesn't have: \
                 remove it or correct its name"
            ));
        }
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

fn python(args: &[&str]) -> (bool, String) {
    let output = Command::new("python3")
        // -I: ignore the environment and the user's site packages; -B: write
        // no bytecode beside the scripts.
        .args(["-I", "-B"])
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the generated docs check needs python3 on PATH");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), report)
}

#[test]
fn the_generated_tables_match_their_entries() {
    let (passed, report) = python(&["scripts/gen-docs.py", "--check"]);
    assert!(passed, "{report}");
}

#[test]
fn the_docs_generator_passes_its_own_tests() {
    let (passed, report) = python(&[
        "-m",
        "unittest",
        "discover",
        "-s",
        "scripts/gen-docs",
        "-p",
        "test_*.py",
    ]);
    eprintln!("{report}");
    assert!(passed, "{report}");
    // Python before 3.12 passes a run that found no tests.
    assert!(!report.contains("Ran 0 tests"), "{report}");
}
