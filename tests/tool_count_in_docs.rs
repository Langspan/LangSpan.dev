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
/// tool(s)" ("Twenty-three MCP tools", "the ninth MCP tool").
fn stated_counts(text: &str) -> Vec<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_lowercase()
        })
        .collect();
    let mut found = Vec::new();
    for (index, word) in words.iter().enumerate() {
        let next = words.get(index + 1).map(String::as_str);
        let after = words.get(index + 2).map(String::as_str);
        let states = if is_digits(word) {
            next.is_some_and(is_tool) || (next == Some("mcp") && after.is_some_and(is_tool))
        } else {
            is_number_word(word) && next == Some("mcp") && after.is_some_and(is_tool)
        };
        if states {
            found.push(words[index..(index + 3).min(words.len())].join(" "));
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
