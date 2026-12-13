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
    ("e.g.", "for example; such as", 0),
    ("i.e.", "that is", 0),
    ("etc.", "including, or name the items", 0),
    ("utilize", "use", 0),
    ("leverage", "use", 7),
    ("sanity check", "final check", 0),
    ("click here", "link text that says where the link goes", 0),
    ("simply", "nothing: cut the filler", 4),
    ("basically", "nothing: cut the filler", 0),
    ("in order to", "to", 0),
    ("please note", "nothing: state the fact", 0),
    ("seamless", "the fact the word stands for", 0),
    ("let's", "you, or we for the project", 0),
    ("dummy", "placeholder", 0),
    ("colour", "color (American English)", 3),
    ("behaviour", "behavior (American English)", 0),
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
    ("labelled", "labeled (American English)", 2),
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

const PROPER_NOUNS: &[&str] = &["Claude", "Code", "Cursor", "Codex", "Antigravity"];

const TITLE_CASE_HEADINGS: usize = 9;

const BARE_URLS: usize = 24;

const PROSE_EXCLAMATIONS: usize = 0;

const NON_STANDARD_DATES: usize = 7;

const MONTHS: &[&str] = &[
    "january",
    "jan",
    "february",
    "feb",
    "march",
    "mar",
    "april",
    "apr",
    "may",
    "june",
    "jun",
    "july",
    "jul",
    "august",
    "aug",
    "september",
    "sept",
    "sep",
    "october",
    "oct",
    "november",
    "nov",
    "december",
    "dec",
];

const ALLOWED_SUCCESS_WORDS: usize = 0;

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
    assert!(
        files.len() > 100,
        "only {} Markdown files were scanned",
        files.len()
    );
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
                "Markdown follows docs/writing-style.md: \"{term}\" appears {count} times (at most {allowed}); write \"{instead}\" instead: {places}"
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
    let mut allowed_hits = 0;
    let mut hits = Vec::new();
    let files: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .split('\0')
        .filter(|file| !file.is_empty())
        .map(str::to_owned)
        .collect();
    assert!(
        files.len() > 100,
        "only {} Rust files were scanned",
        files.len()
    );
    for file in &files {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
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
                    if !found {
                        continue;
                    }
                    if allowed.contains(&format!("{file}: {word}").as_str()) {
                        allowed_hits += 1;
                    } else {
                        hits.push(format!("{file}:{}: {word}", line + 1));
                    }
                }
            }
        }
    }
    assert!(
        allowed_hits == ALLOWED_SUCCESS_WORDS,
        "src/dispatch/worker_commit_native.rs has {allowed_hits} \"successfully\" literals, \
         more than the {ALLOWED_SUCCESS_WORDS} allowed; rewrite the new one as a plain state"
    );
    assert!(
        hits.is_empty(),
        "Rust messages leave out \"successfully\", \"an error occurred\" and exclamation marks; \
         rewrite each as a plain state, such as \"Landed 3 commits.\": {}",
        hits.join(", ")
    );
}

fn title_case(heading: &str) -> bool {
    let heading = heading.replace("Grok Build", "grok build");
    let words: Vec<&str> = heading
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '\'' || c == '-'))
        .filter(|word| word.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))
        .skip(1)
        .filter(|word| word.len() >= 4)
        .collect();
    let capitalized = words
        .iter()
        .filter(|word| {
            word.starts_with(|c: char| c.is_ascii_uppercase())
                && word[1..] == word[1..].to_lowercase()
                && !PROPER_NOUNS.contains(word)
        })
        .count();
    capitalized >= 2 && capitalized * 2 >= words.len()
}

fn vague_link(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    [
        "here",
        "click here",
        "this page",
        "this link",
        "link",
        "this",
    ]
    .contains(&text.as_str())
        || text.starts_with("http://")
        || text.starts_with("https://")
}

fn bare_urls(prose: &str) -> usize {
    ["http://", "https://"]
        .iter()
        .flat_map(|scheme| prose.match_indices(scheme))
        .filter(|(at, _)| {
            !prose[..*at].ends_with("](") && !prose[..*at].ends_with(['<', '(', '"', '\'', '='])
        })
        .count()
}

fn link_texts(line: &str) -> Vec<&str> {
    line.split('[')
        .skip(1)
        .filter_map(|rest| rest.split_once("]("))
        .map(|(text, _)| text)
        .collect()
}

fn link_and_heading_hits(root: &Path) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut headings, mut links, mut bare) = (Vec::new(), Vec::new(), Vec::new());
    for file in markdown_files(root) {
        let text = std::fs::read_to_string(root.join(&file))
            .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        let mut fenced = false;
        for (index, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if fenced {
                continue;
            }
            let place = format!("{file}:{}", index + 1);
            let prose: String = line.split('`').step_by(2).collect::<Vec<_>>().join(" ");
            if let Some(heading) = prose.trim_start_matches('#').strip_prefix(' ')
                && prose.starts_with('#')
                && title_case(heading)
            {
                headings.push(place.clone());
            }
            if link_texts(&prose).into_iter().any(vague_link) {
                links.push(place.clone());
            }
            for _ in 0..bare_urls(&prose) {
                bare.push(place.clone());
            }
        }
    }
    (headings, links, bare)
}

#[test]
fn headings_links_and_urls_are_found() {
    assert!(title_case("Agentic Workflows Router"));
    assert!(!title_case("Use the Claude Code plugin"));
    assert!(!title_case("LangSpan with Claude Code"));
    assert!(!title_case("ADR 0066: Grok Build's native hooks"));
    assert!(title_case("Grok Build Native Hooks"));
    assert!(vague_link("click here"));
    assert!(vague_link("https://example.com"));
    assert!(!vague_link("the install guide"));
    assert_eq!(
        link_texts("see [here](a.md) and [the guide](b.md)"),
        ["here", "the guide"]
    );
    assert_eq!(
        bare_urls("go to https://x.dev or <https://y.dev> or [y](https://z.dev)"),
        1
    );
}

#[test]
fn markdown_headings_use_sentence_case_and_links_say_where_they_go() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (headings, links, bare) = link_and_heading_hits(root);
    let mut failures = Vec::new();
    for (what, found, allowed, fix) in [
        (
            "title-case headings",
            &headings,
            TITLE_CASE_HEADINGS,
            "capitalize only the first word and proper nouns",
        ),
        (
            "links whose text is a URL, \"here\" or \"this page\"",
            &links,
            0,
            "make the link text say where the link goes",
        ),
        (
            "bare URLs",
            &bare,
            BARE_URLS,
            "put each URL behind link text that says where it goes",
        ),
    ] {
        if found.len() > allowed {
            failures.push(format!(
                "Markdown follows docs/writing-style.md: {} {what} (at most {allowed}); {fix}: {}",
                found.len(),
                found.join(", ")
            ));
        } else if found.len() < allowed {
            failures.push(format!(
                "{what} now number {}; lower the allowance from {allowed} to {} in tests/writing_style.rs",
                found.len(),
                found.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn prose_exclamations(prose: &str) -> usize {
    prose
        .char_indices()
        .filter(|(at, c)| {
            *c == '!'
                && prose[..*at]
                    .chars()
                    .next_back()
                    .is_some_and(|p| p.is_ascii_alphanumeric() || p == ')')
                && prose[*at + 1..].chars().next().is_none_or(|n| {
                    n.is_whitespace()
                        || matches!(
                            n,
                            '"' | '\'' | ')' | ']' | '*' | '_' | '.' | ',' | ';' | ':'
                        )
                })
        })
        .count()
}

fn valid_day(token: &str) -> bool {
    (1..=2).contains(&token.len())
        && token.bytes().all(|b| b.is_ascii_digit())
        && token.parse::<u8>().is_ok_and(|day| (1..=31).contains(&day))
}

fn valid_year(token: &str) -> bool {
    token.len() == 4
        && token.bytes().all(|b| b.is_ascii_digit())
        && token
            .parse::<u16>()
            .is_ok_and(|year| (1900..=2099).contains(&year))
}

fn month_day_year_dates(prose: &str) -> usize {
    let bytes = prose.as_bytes();
    let mut count = 0;
    let mut index = 0;
    while index < prose.len() {
        let prev_ok = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        if prev_ok {
            let rest = &prose[index..];
            if let Some(month) = MONTHS.iter().find(|month| {
                rest.starts_with(*month)
                    && rest[month.len()..].starts_with(|c: char| c.is_ascii_whitespace())
            }) {
                let after_month = rest[month.len()..].trim_start();
                if let Some((day, after_comma)) = after_month.split_once(',') {
                    let after_comma = after_comma.trim_start();
                    let year: String = after_comma
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    if valid_day(day) && valid_year(&year) {
                        count += 1;
                        index += month.len();
                        continue;
                    }
                }
            }
        }
        index += prose[index..].chars().next().map_or(1, char::len_utf8);
    }
    count
}

fn slash_dates(prose: &str) -> usize {
    let bytes = prose.as_bytes();
    let mut count = 0;
    for (at, _) in prose.match_indices('/') {
        let month_start = prose[..at]
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(0, |pos| pos + 1);
        let before_ok = month_start == 0
            || (!bytes[month_start - 1].is_ascii_alphanumeric() && bytes[month_start - 1] != b'/');
        let month = &prose[month_start..at];
        if !before_ok
            || !(1..=2).contains(&month.len())
            || !month.parse::<u8>().is_ok_and(|m| (1..=12).contains(&m))
        {
            continue;
        }
        let rest = &prose[at + 1..];
        let Some((day, after_second_slash)) = rest.split_once('/') else {
            continue;
        };
        if !valid_day(day) {
            continue;
        }
        let year_len = after_second_slash
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'/')
            .count();
        let year = &after_second_slash[..year_len];
        if valid_year(year) {
            count += 1;
        }
    }
    count
}

fn non_standard_dates(prose: &str) -> usize {
    month_day_year_dates(prose) + slash_dates(prose)
}

#[test]
fn exclamations_and_non_standard_dates_are_found() {
    assert_eq!(prose_exclamations("works great!"), 1);
    assert_eq!(prose_exclamations("done! next step."), 1);
    assert_eq!(
        prose_exclamations("![alt](img.png) <!-- note --> if a != b"),
        0
    );
    assert_eq!(non_standard_dates("shipped on november 25, 2026."), 1);
    assert_eq!(non_standard_dates("dec 3, 2026 and 11/25/2026"), 2);
    assert_eq!(non_standard_dates("25 november 2026 and 2026-11-25"), 0);
    assert_eq!(non_standard_dates("https://example.com/11/25/2026/post"), 0);
}

#[test]
fn markdown_prose_leaves_out_exclamations_and_uses_standard_dates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = markdown_files(root);
    assert!(
        files.len() > 100,
        "only {} Markdown files were scanned",
        files.len()
    );
    let (mut exclamations, mut dates) = (Vec::new(), Vec::new());
    for file in &files {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("cannot read {file}: {e}"));
        for (line, prose) in prose_lines(&text) {
            let place = format!("{file}:{line}");
            for _ in 0..prose_exclamations(&prose) {
                exclamations.push(place.clone());
            }
            for _ in 0..non_standard_dates(&prose) {
                dates.push(place.clone());
            }
        }
    }
    let mut failures = Vec::new();
    for (what, found, allowed, fix) in [
        (
            "exclamation marks in prose",
            &exclamations,
            PROSE_EXCLAMATIONS,
            "replace each exclamation mark with a period",
        ),
        (
            "non-standard dates",
            &dates,
            NON_STANDARD_DATES,
            "write dates as 25 November 2026 or 2026-11-25 instead of Month DD, YYYY or MM/DD/YYYY",
        ),
    ] {
        if found.len() > allowed {
            failures.push(format!(
                "Markdown follows docs/writing-style.md: {} {what} (at most {allowed}); {fix}: {}",
                found.len(),
                found.join(", ")
            ));
        } else if found.len() < allowed {
            failures.push(format!(
                "{what} now number {}; lower the allowance from {allowed} to {} in tests/writing_style.rs",
                found.len(),
                found.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
