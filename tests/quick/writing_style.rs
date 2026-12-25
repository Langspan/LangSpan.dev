//! The words of the writing style (docs/writing-style.md) and of the
//! positioning (docs/positioning.md), in every Markdown page and in what the
//! program prints. The README is free in its words; only its claims are read.

use std::{path::Path, process::Command};

/// Words prose leaves out, what to write instead, and how often each is still
/// there.
const STYLE: &[(&str, &str, usize)] = &[
    ("whitelist", "allowlist", 0),
    ("blacklist", "denylist", 0),
    ("slave", "replica", 0),
    ("e.g.", "for example; such as", 0),
    ("i.e.", "that is", 0),
    ("etc.", "including, or name the items", 0),
    ("utilize", "use", 0),
    ("leverage", "use", 4),
    ("sanity check", "final check", 0),
    ("click here", "link text that says where the link goes", 0),
    ("simply", "nothing: cut the filler", 4),
    ("basically", "nothing: cut the filler", 0),
    ("in order to", "to", 0),
    ("please note", "nothing: state the fact", 0),
    ("seamless", "the fact the word stands for", 0),
    ("let's", "you, or we for the project", 0),
    ("dummy", "placeholder", 0),
    ("behaviour", "behavior (American English)", 0),
    ("colour", "color (American English)", 0),
    ("click on", "select", 0),
    ("and so on", "including, or name the items", 1),
    ("commence", "start", 0),
    ("master", "primary", 0),
    ("at this time", "nothing: cut the filler", 0),
    ("obviously", "nothing: cut the filler", 0),
    ("log in", "sign in", 1),
    ("utilise", "use", 0),
    ("whilst", "while", 0),
    ("organisation", "organization (American English)", 0),
    ("centre", "center (American English)", 0),
    ("favour", "favor (American English)", 0),
    ("honour", "honor (American English)", 0),
    ("analyse", "analyze (American English)", 0),
    ("licence", "license (American English)", 0),
    ("cancelled", "canceled (American English)", 0),
    ("labelled", "labeled (American English)", 1),
    ("modelled", "modeled (American English)", 0),
    ("artefact", "artifact (American English)", 0),
    ("very", "nothing: cut the intensifier or give the number", 3),
    ("really", "nothing: cut the intensifier", 1),
    (
        "extremely",
        "nothing: cut the intensifier or give the number",
        0,
    ),
    ("fairly", "nothing: cut the hedge or give the number", 1),
];

/// Claims no public page makes, and what is wrong with them.
const CLAIMS: &[(&str, &[&str])] = &[
    (
        "the internal planning form (docs/mission.md); write ordinary prose with an example",
        &["| as a |", "| i want |"],
    ),
    (
        "a Jira integration, which is not built",
        &["jira integration", "integrates with jira", "jira support"],
    ),
    (
        "a GitHub issues integration, which is not built",
        &[
            "github issues integration",
            "integrates with github issues",
            "github issues support",
        ],
    ),
    (
        "an inaccurate category (docs/positioning.md); say the lead orchestrates and LangSpan coordinates",
        &["langspan is an orchestrator", "langspan orchestrates"],
    ),
    (
        "an unsupported token-savings claim (docs/positioning.md); say that it costs tokens instead",
        &[
            "saves tokens",
            "token savings",
            "reduces token usage",
            "cuts token",
        ],
    ),
    (
        "an unbuilt enterprise offering (docs/positioning.md); describe only the Apache-2.0 local product",
        &[
            "enterprise features",
            "enterprise tier",
            "enterprise plan",
            "enterprise edition",
        ],
    ),
    (
        "an unbuilt hosted service (docs/positioning.md); describe only the local coordinator",
        &[
            "hosted tier",
            "hosted service",
            "hosted cloud",
            "cloud tier",
            "langspan cloud",
        ],
    ),
];

/// Wording no page uses but the README, which is free in its words.
const WORDING: &[(&str, &[&str])] = &[
    (
        "a retired headline (docs/positioning.md); use the current tagline",
        &[
            "your agents. on the same page",
            "run agents in parallel. build as a team",
            "the open-source coordination layer",
        ],
    ),
    (
        "an avoided metaphor (docs/positioning.md); describe each agent keeping its own harness and context",
        &["hive mind", "hive-mind"],
    ),
];

/// Decisions that name what LangSpan leaves out, by the words they use.
const DECISIONS: &[(&str, &str)] = &[
    (
        "docs/adr/0016-hosted-service-features-out-of-scope.md",
        "hosted service",
    ),
    (
        "docs/adr/0019-person-facing-surfaces-and-usage-accounting.md",
        "hosted service",
    ),
    ("docs/adr/0043-coordination-protocol.md", "hosted service"),
    (
        "docs/adr/0057-open-core-and-an-optional-team-layer.md",
        "hosted service",
    ),
];

/// The tracked files `patterns` name, with their text.
fn files(patterns: &[&str], left_out: &[&str]) -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut git = Command::new("git");
    let listed = git
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--"])
        .args(patterns);
    let listed = String::from_utf8(listed.output().unwrap().stdout).unwrap();
    let files: Vec<_> = listed
        .split_terminator('\0')
        .filter(|path| !left_out.iter().any(|skip| path.starts_with(skip)))
        .map(|path| {
            (
                path.to_owned(),
                std::fs::read_to_string(root.join(path)).unwrap_or_default(),
            )
        })
        .collect();
    assert!(
        files.len() > 50,
        "only {} files match {patterns:?}",
        files.len()
    );
    files
}

/// `text`'s lines in lower case without its code, numbered.
fn prose(text: &str) -> Vec<(usize, String)> {
    let mut fenced = false;
    let mut lines = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            let words: Vec<_> = line.split('`').step_by(2).collect();
            lines.push((n + 1, words.join(" ").to_lowercase()));
        }
    }
    lines
}

/// How often `line` has `term` at the start of a word.
fn occurrences(line: &str, term: &str) -> usize {
    let starts = |at: usize| !line[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
    line.match_indices(term)
        .filter(|(at, _)| starts(*at))
        .count()
}

/// The claims `line` makes.
fn claims(line: &str) -> Vec<(&'static str, &'static str)> {
    let line = line.to_lowercase();
    let phrases = CLAIMS
        .iter()
        .chain(WORDING)
        .flat_map(|(why, phrases)| phrases.iter().map(move |phrase| (*phrase, *why)));
    phrases
        .filter(|(phrase, _)| line.contains(phrase))
        .collect()
}

#[test]
fn markdown_uses_the_words_of_the_writing_style() {
    assert_eq!(occurrences("simply put, oversimply", "simply"), 1);
    assert_eq!(occurrences("use leverage and leveraged", "leverage"), 2);
    let read = prose("Run `e.g.` now\n```\nsimply\n```\nSimply");
    assert_eq!(
        read,
        [(1, "run   now".to_owned()), (5, "simply".to_owned())]
    );
    let pages = files(
        &["*.md"],
        &[
            "README.md",
            "docs/writing-style.md",
            "docs/evidence/",
            "fixtures/",
            "CHANGELOG.md",
        ],
    );
    let pages: Vec<_> = pages
        .iter()
        .map(|(page, text)| (page, prose(text)))
        .collect();
    let mut wrong = Vec::new();
    for (term, instead, allowed) in STYLE {
        let mut places = Vec::new();
        for (page, lines) in &pages {
            for (n, line) in lines {
                places.extend((0..occurrences(line, term)).map(|_| format!("{page}:{n}")));
            }
        }
        if places.len() != *allowed {
            let count = places.len();
            wrong.push(format!(
                "{term:?} is there {count} times, not {allowed}; write {instead}: {places:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn public_markdown_claims_nothing_that_is_not_built_or_measured() {
    assert_eq!(
        claims("LangSpan integrates with Jira and saves tokens.").len(),
        2
    );
    assert!(claims("Jira epics describe the intended workflow.").is_empty());
    let mut wrong = Vec::new();
    for (page, text) in files(
        &["*.md"],
        &["docs/mission.md", "docs/evidence/", "docs/positioning.md"],
    ) {
        for (n, line) in text.lines().enumerate() {
            for (phrase, why) in claims(line) {
                let free =
                    page == "README.md" && WORDING.iter().any(|(wording, _)| *wording == why);
                if !free && !DECISIONS.contains(&(&page, phrase)) {
                    wrong.push(format!("{page}:{}: {phrase:?} is {why}", n + 1));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A status line states what is so: "Landed 3 commits.", without
/// "successfully" and without an exclamation mark.
#[test]
fn what_the_program_prints_states_facts() {
    let mut wrong = Vec::new();
    for (file, text) in files(&["src/*.rs", "crates/*/src/*.rs"], &[]) {
        for (n, line) in text.lines().enumerate() {
            for said in line.split('"').skip(1).step_by(2) {
                let exclaims =
                    said.split('!')
                        .zip(said.split('!').skip(1))
                        .any(|(before, after)| {
                            before.ends_with(|c: char| c.is_ascii_alphabetic())
                                && (after.is_empty() || after.starts_with(char::is_whitespace))
                        });
                let lower = said.to_lowercase();
                if exclaims
                    || said.contains("!\\n")
                    || lower.contains("successfully")
                    || lower.contains("an error occurred")
                {
                    wrong.push(format!("{file}:{}: {said}", n + 1));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_refusal_of_a_tool_call_is_written_by_reply_deny() {
    let deny = r#""permissionDecision": "deny""#;
    let args = ["grep", "-l", "-F", deny, "--", "src", "crates"];
    let found = Command::new("git").args(args).output().unwrap();
    assert_eq!(found.stdout, b"src/hosts/port.rs\n", "{found:?}");
}
