use super::gen_docs::pytext::{Failure, read, splitlines};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

static FIGURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b\d+ of \d+\b|\b\d+(?:\.\d+)?(?: to \d+(?:\.\d+)?)? times\b|\b\d+ (?:trials|sessions)\b",
    )
    .expect("pattern")
});

fn problems(root: &Path) -> Result<Vec<String>, Failure> {
    let readme = read(root, "README.md")?;
    Ok(splitlines(&readme)
        .into_iter()
        .filter(|line| !line.contains("img.shields.io"))
        .flat_map(|line| FIGURE.find_iter(line))
        .map(|figure| {
            format!(
                "README states \"{}\"; no current study supports a figure, so say it without one",
                figure.as_str()
            )
        })
        .collect())
}

pub fn main(args: &[String]) -> i32 {
    let root = Path::new(args.first().map_or(".", String::as_str));
    match problems(root) {
        Err(problem) => {
            eprintln!(
                "claims: cannot read README.md ({}: {})",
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
