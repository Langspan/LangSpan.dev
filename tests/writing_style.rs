use std::path::Path;
use std::process::Command;

const SKIPPED: &[&str] = &[
    "docs/writing-style.md",
    "docs/evidence/",
    "fixtures/",
    "benchmarks/skills/history/",
    "benchmarks/skills/outcomes/results/",
    "CHANGELOG.md",
];

const TERMS: &[(&str, &str, usize)] = &[
    ("whitelist", "allowlist", 0),
    ("blacklist", "denylist", 0),
    ("slave", "replica", 0),
    ("e.g.", "for example; such as", 12),
    ("i.e.", "that is", 0),
    ("etc.", "including, or name the items", 2),
    ("utilize", "use", 0),
    ("leverage", "use", 7),
    ("sanity check", "final check", 0),
    ("click here", "link text that says where the link goes", 0),
    ("simply", "nothing: cut the filler", 4),
    ("basically", "nothing: cut the filler", 0),
    ("in order to", "to", 1),
    ("please note", "nothing: state the fact", 0),
    ("seamless", "the fact the word stands for", 0),
    ("let's", "you, or we for the project", 0),
    ("dummy", "placeholder", 0),
    ("colour", "color (American English)", 10),
    ("behaviour", "behavior (American English)", 1),
    ("click on", "select", 1),
    ("and so on", "including, or name the items", 2),
    ("commence", "start", 0),
    ("master", "primary", 0),
    ("at this time", "nothing: cut the filler", 0),
    ("obviously", "nothing: cut the filler", 0),
    ("log in", "sign in", 5),
    ("utilise", "use", 0),
    ("whilst", "while", 0),
    ("organisation", "organization (American English)", 0),
    ("centre", "center (American English)", 0),
    ("favour", "favor (American English)", 0),
    ("honour", "honor (American English)", 0),
    ("analyse", "analyze (American English)", 3),
    ("licence", "license (American English)", 5),
    ("cancelled", "canceled (American English)", 3),
    ("labelled", "labeled (American English)", 13),
    ("modelled", "modeled (American English)", 0),
    ("artefact", "artifact (American English)", 0),
];

fn markdown_files(root: &Path) -> Vec<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--", "*.md"])
        .output()
        .unwrap();
    assert!(output.status.success(), "git ls-files failed");
    String::from_utf8(output.stdout)
        .unwrap()
        .split('\0')
        .filter(|path| !path.is_empty())
        .filter(|path| !SKIPPED.iter().any(|skip| path.starts_with(skip)))
        .map(str::to_owned)
        .collect()
}

fn prose_lines(markdown: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let mut fenced = false;
    markdown
        .lines()
        .enumerate()
        .filter_map(move |(index, line)| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                return None;
            }
            if fenced {
                return None;
            }
            let prose: String = line.split('`').step_by(2).collect::<Vec<_>>().join(" ");
            Some((index + 1, prose.to_lowercase()))
        })
}

fn occurrences(line: &str, term: &str) -> usize {
    let bytes = line.as_bytes();
    line.match_indices(term)
        .filter(|(at, _)| {
            !at.checked_sub(1)
                .and_then(|i| bytes.get(i))
                .is_some_and(u8::is_ascii_alphanumeric)
        })
        .count()
}

fn style_hits(root: &Path) -> Vec<(usize, String)> {
    let files = markdown_files(root);
    TERMS
        .iter()
        .map(|(term, _, _)| {
            let mut places = Vec::new();
            for file in &files {
                let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
                for (line, prose) in prose_lines(&text) {
                    for _ in 0..occurrences(&prose, term) {
                        places.push(format!("{file}:{line}"));
                    }
                }
            }
            (places.len(), places.join(", "))
        })
        .collect()
}

#[test]
fn occurrences_respect_word_boundaries() {
    assert_eq!(occurrences("simply put, oversimply", "simply"), 1);
    assert_eq!(occurrences("use leverage and leveraged", "leverage"), 2);
    assert_eq!(occurrences("colours", "colour"), 1);
    assert_eq!(occurrences("see e.g. here; e.g.,", "e.g."), 2);
    assert_eq!(occurrences("we utilized it", "utilize"), 1);
    assert_eq!(occurrences("an allowlist", "whitelist"), 0);
}

#[test]
fn code_spans_and_fenced_blocks_are_not_prose() {
    let lines: Vec<_> = prose_lines("Run `e.g.` now\n```\nsimply\n```\nSimply").collect();
    assert_eq!(
        lines,
        [(1, "run   now".to_owned()), (5, "simply".to_owned())]
    );
}

#[test]
fn markdown_uses_the_word_choices_of_the_writing_style() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut failures = Vec::new();
    for ((term, instead, allowed), (count, places)) in TERMS.iter().zip(style_hits(root)) {
        if count > *allowed {
            failures.push(format!(
                "\"{term}\" appears {count} times (at most {allowed}); write \"{instead}\" instead: {places}"
            ));
        } else if count < *allowed {
            failures.push(format!(
                "\"{term}\" now appears {count} times; lower its allowance from {allowed} to {count} in tests/writing_style.rs"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Message text in Rust string literals: status lines leave out
/// "successfully" and exclamation marks, and no error says "an error occurred".
#[test]
fn rust_messages_leave_out_success_words_and_exclamations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--", "src/*.rs", "crates/*/src/*.rs"])
        .output()
        .unwrap();
    assert!(output.status.success(), "git ls-files failed");
    let allowed = ["src/dispatch/worker_commit_native.rs: successfully"];
    let mut hits = Vec::new();
    for file in String::from_utf8(output.stdout).unwrap().split('\0') {
        let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
        for (line, source) in text.lines().enumerate() {
            for literal in source.split('"').skip(1).step_by(2) {
                let lower = literal.to_lowercase();
                let exclaims = literal.char_indices().any(|(at, c)| {
                    c == '!'
                        && literal[..at].ends_with(|p: char| p.is_ascii_alphabetic())
                        && literal[at + 1..]
                            .chars()
                            .next()
                            .is_none_or(char::is_whitespace)
                });
                for (found, word) in [
                    (lower.contains("successfully"), "successfully"),
                    (lower.contains("an error occurred"), "an error occurred"),
                    (exclaims || literal.contains("!\\n"), "exclamation mark"),
                ] {
                    if found && !allowed.contains(&format!("{file}: {word}").as_str()) {
                        hits.push(format!("{file}:{}: {word}", line + 1));
                    }
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "rewrite as a plain state: {}",
        hits.join(", ")
    );
}
