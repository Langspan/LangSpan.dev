use super::pytext::{Failure, get, json, read, read_path, show, words};
use super::{BEGIN, ROADMAP_DOC, regions, replace};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

static ITEM_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Z])(\d+): ").expect("pattern"));
static AREA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^area: ([A-Z]) (.+)$").expect("pattern"));
static INDEXED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\]\(https://\S+?/issues/(\d+)\): (.*)$").expect("pattern"));
static INDEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?ms)^\*\*Index\.\*\*\s*(.+?)(?:\n\s*\n|\z)").expect("pattern"));
static PROBLEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ms)^\*\*Problem\.\*\*\s*(.+?)(?:\n\s*\n|\z)").expect("pattern")
});
static SENTENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?[.!?])(?:\s|$)").expect("pattern"));

fn number(issue: &Value) -> Result<i64, Failure> {
    let number = get(issue, "number")?;
    number.as_i64().ok_or_else(|| {
        Failure::new(
            "TypeError",
            format!("issue number {} is not an integer", show(number)),
        )
    })
}

fn summary(
    issue: &Value,
    indexed: &HashMap<i64, String>,
    warnings: &mut Vec<String>,
) -> Result<String, Failure> {
    let body = issue
        .get("body")
        .filter(|body| super::pytext::truthy(Some(body)))
        .map(show)
        .unwrap_or_default();
    if let Some(found) = INDEX.captures(&body) {
        return Ok(words(&found[1]).join(" "));
    }
    let n = number(issue)?;
    if let Some(known) = indexed.get(&n) {
        return Ok(known.clone());
    }
    let Some(found) = PROBLEM.captures(&body) else {
        return Err(Failure::unusable(format!(
            "issue #{n} has neither an **Index.** nor a **Problem.** paragraph"
        )));
    };
    let problem = words(&found[1]).join(" ");
    warnings.push(format!(
        "issue #{n}: summary taken from its Problem; give it an **Index.** paragraph"
    ));
    Ok(match SENTENCE.captures(&problem) {
        Some(first) => first[1].to_owned(),
        None => problem,
    })
}

type Order = (u8, String, i64);

pub fn run(root: &Path, issues: &Path, date: &str) -> Result<(String, Vec<String>), Failure> {
    let issues = json(&read_path(issues)?)?;
    let page = read(root, ROADMAP_DOC)?;
    let (_, inside, _) = regions(&page, ROADMAP_DOC)?;
    let mut indexed = HashMap::new();
    for line in inside {
        if let Some(found) = INDEXED.captures(line)
            && let Ok(n) = found[1].parse::<i64>()
        {
            indexed.insert(n, found[2].to_owned());
        }
    }
    let mut areas: BTreeMap<(String, String), Vec<(Order, String)>> = BTreeMap::new();
    let mut warnings = Vec::new();
    let issues = issues
        .as_array()
        .ok_or_else(|| Failure::new("TypeError", "the issue list is not a list"))?;
    for issue in issues {
        let labels = super::pytext::list(issue, "labels")?;
        let mut area = Vec::new();
        for label in labels {
            if let Some(found) = AREA.captures(&show(get(label, "name")?)) {
                area.push((found[1].to_owned(), found[2].to_owned()));
            }
        }
        let [area] = <[(String, String); 1]>::try_from(area).map_err(|_| {
            Failure::unusable(format!(
                "issue #{} needs exactly one `area: X Name` label",
                issue.get("number").map(show).unwrap_or_default()
            ))
        })?;
        let title = show(get(issue, "title")?);
        let order = match ITEM_ID.captures(&title) {
            Some(item) => (
                0,
                item[1].to_owned(),
                item[2].parse::<i64>().unwrap_or(i64::MAX),
            ),
            None => (1, String::new(), number(issue)?),
        };
        let url = show(get(issue, "url")?);
        let line = format!(
            "- [{title}]({url}): {}",
            summary(issue, &indexed, &mut warnings)?
        );
        areas.entry(area).or_default().push((order, line));
    }
    let mut body = Vec::new();
    for ((letter, name), mut items) in areas {
        items.sort();
        body.push(format!("## {letter}. {name}"));
        body.push(String::new());
        body.extend(items.into_iter().map(|(_, line)| line));
        body.push(String::new());
    }
    body.pop();
    let header = format!(
        "{BEGIN} --roadmap from the open `roadmap` issues on {date}; change an issue, not this list -->"
    );
    Ok((replace(&page, ROADMAP_DOC, &header, &body)?, warnings))
}
