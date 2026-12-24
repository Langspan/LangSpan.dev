use std::fs;
use std::path::PathBuf;
use std::process::Command;

const SHOUTED: [&str; 5] = ["NEVER", "IMPORTANT", "MUST", "ALWAYS", "CRITICAL"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn tracked() -> Vec<String> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout)
        .unwrap()
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

fn without_code_spans(line: &str) -> String {
    line.split('`').step_by(2).collect::<Vec<_>>().join(" ")
}

fn shouted_words(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let prose = without_code_spans(line);
        for word in prose.split(|c: char| !c.is_ascii_alphabetic()) {
            if SHOUTED.contains(&word) {
                found.push(format!("{}: {word}", n + 1));
            }
        }
    }
    found
}

fn diag_tags(text: &str) -> Vec<String> {
    let marker = format!("[{}-", "DIAG");
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut rest = line;
        while let Some(at) = rest.find(&marker) {
            let tail = &rest[at + marker.len()..];
            let hex = tail.chars().take_while(char::is_ascii_hexdigit).count();
            if hex > 0 && tail[hex..].starts_with(']') {
                found.push(format!("{}: {}", n + 1, line.trim()));
            }
            rest = tail;
        }
    }
    found
}

#[test]
fn shouting_is_found() {
    assert_eq!(
        shouted_words("Run it.\nYou MUST run it.\n`NEVER` quoted is fine."),
        ["2: MUST"]
    );
}

#[test]
fn skills_do_not_shout() {
    let mut found = Vec::new();
    for path in tracked() {
        if path.starts_with(".agents/skills/") && path.ends_with(".md") {
            let text = fs::read_to_string(root().join(&path)).unwrap();
            for hit in shouted_words(&text) {
                found.push(format!("{path}:{hit}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "skills give reasons, not all-caps emphasis; rewrite each word in lowercase \
         and state why the rule holds: {found:#?}"
    );
}

#[test]
fn diagnostic_tags_are_found() {
    let planted = format!("eprintln!(\"[{}-7f3a] lease={{}}\", n);", "DIAG");
    assert_eq!(diag_tags(&planted).len(), 1);
    assert!(diag_tags("[DIAG-<hex>] [DIAG-] [DIAG-zz]").is_empty());
}

#[test]
fn no_diagnostic_tag_is_committed() {
    let mut found = Vec::new();
    let mut scanned = 0;
    for path in tracked() {
        if path.starts_with(".agents/skills/") || path.starts_with("docs/evidence/") {
            continue;
        }
        let Ok(text) = fs::read_to_string(root().join(&path)) else {
            continue;
        };
        scanned += 1;
        for hit in diag_tags(&text) {
            found.push(format!("{path}:{hit}"));
        }
    }
    assert!(scanned > 500, "only {scanned} files were scanned");
    assert!(
        found.is_empty(),
        "temporary diagnostic logs stay out of commits; \
         delete each tagged line before committing: {found:#?}"
    );
}
