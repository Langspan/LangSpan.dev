use super::gen_docs::pytext::{self, Failure, get, json, read, show};
use super::gen_docs::{BEGIN, END};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

static FIGURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b\d+ of \d+\b|\b\d+(?:\.\d+)?(?: to \d+(?:\.\d+)?)? times\b|\b\d+ (?:trials|sessions)\b",
    )
    .expect("pattern")
});

fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |at| {
        let parent = path[..at].trim_end_matches('/');
        if parent.is_empty() { "/" } else { parent }
    })
}

fn problems(root: &Path) -> Result<Vec<String>, Failure> {
    let mut found = Vec::new();
    let claims = json(&read(root, "docs/claims.json")?)?;
    for claim in claims.as_array().into_iter().flatten() {
        let reproduce = show(get(claim, "reproduce")?);
        let evidence = show(get(claim, "evidence")?);
        let record = Path::new(parent(&evidence)).join("README.md");
        if !read(root, &record.to_string_lossy())?.contains(&reproduce) {
            found.push(format!(
                "{}: the record's README does not give \"{reproduce}\"",
                show(get(claim, "id")?)
            ));
        }
    }
    let mut generated = false;
    for line in pytext::splitlines(&read(root, "README.md")?) {
        generated = (generated || line.starts_with(BEGIN)) && line != END;
        if !generated && !line.contains("img.shields.io") {
            for figure in FIGURE.find_iter(line) {
                found.push(format!(
                    "README states \"{}\" outside the block gate-checks gen-docs renders from docs/claims.json",
                    figure.as_str()
                ));
            }
        }
    }
    Ok(found)
}

pub fn main(args: &[String]) -> i32 {
    let root = Path::new(args.first().map_or(".", String::as_str));
    match problems(root) {
        Err(problem) => {
            eprintln!(
                "claims: cannot read a claim or its record ({}: {}); fix docs/claims.json or restore the record",
                problem.kind, problem.message
            );
            2
        }
        Ok(found) => {
            for problem in &found {
                eprintln!("claims: {problem}");
            }
            i32::from(!found.is_empty())
        }
    }
}
