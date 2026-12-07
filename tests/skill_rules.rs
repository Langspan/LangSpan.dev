use std::fs;
use std::path::{Path, PathBuf};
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

fn motion_violations(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut rest = line;
        while let Some(at) = rest.find("ease-in") {
            let tail = &rest[at + "ease-in".len()..];
            if !tail.starts_with("-out") {
                found.push(format!("{}: ease-in", n + 1));
            }
            rest = tail;
        }
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains("user-scalable=no")
            || compact.contains("user-scalable=0")
            || compact.contains("maximum-scale=1")
        {
            found.push(format!("{}: zoom disabled", n + 1));
        }
    }
    found
}

fn reduced_motion_overrides(html: &str) -> bool {
    let compact: String = html.chars().filter(|c| !c.is_whitespace()).collect();
    compact
        .split("@media(prefers-reduced-motion:reduce)")
        .skip(1)
        .any(|block| {
            let block = block.split("@media").next().unwrap_or("");
            block.contains("animation-duration") && block.contains("transition-duration")
        })
}

fn dashboard_sources() -> Vec<(String, String)> {
    let dir = root().join("src/dashboard");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("css" | "html" | "js")
            )
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            let name = p.strip_prefix(root()).unwrap().display().to_string();
            (name, fs::read_to_string(&p).unwrap())
        })
        .collect()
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
    for path in tracked() {
        if path.starts_with(".agents/skills/") || path.starts_with("docs/evidence/") {
            continue;
        }
        let Ok(text) = fs::read_to_string(root().join(&path)) else {
            continue;
        };
        for hit in diag_tags(&text) {
            found.push(format!("{path}:{hit}"));
        }
    }
    assert!(
        found.is_empty(),
        "temporary diagnostic logs stay out of commits; \
         delete each tagged line before committing: {found:#?}"
    );
}

#[test]
fn motion_violations_are_found() {
    assert_eq!(
        motion_violations(".a { transition: opacity 200ms ease-in; }").len(),
        1
    );
    assert_eq!(
        motion_violations(
            "<meta name=\"viewport\" content=\"width=device-width, user-scalable=no\">"
        )
        .len(),
        1
    );
    assert!(motion_violations(".a { transition: opacity 200ms ease-in-out; }").is_empty());
    assert!(!reduced_motion_overrides(
        "@media (prefers-reduced-motion: reduce) { * { transition-duration: .01ms; } }"
    ));
    assert!(reduced_motion_overrides(
        "@media (prefers-reduced-motion: reduce) { * { animation-duration: .01ms; transition-duration: .01ms; } }"
    ));
}

#[test]
fn dashboard_motion_follows_the_defaults() {
    let mut found = Vec::new();
    for (name, text) in dashboard_sources() {
        for hit in motion_violations(&text) {
            found.push(format!("{name}:{hit}"));
        }
    }
    assert!(
        found.is_empty(),
        "dashboard motion never eases in and never disables zoom; use \
         cubic-bezier(0.23, 1, 0.32, 1) or ease-out, and drop the zoom limit: {found:#?}"
    );
    let page = fs::read_to_string(Path::new(&root()).join("src/dashboard/dashboard.html")).unwrap();
    assert!(
        reduced_motion_overrides(&page),
        "src/dashboard/dashboard.html needs a prefers-reduced-motion: reduce rule that stops animations and transitions"
    );
}
