use super::pytext::{Failure, get, int, json, read, repr, show, value_repr};
use super::{BEGIN, CLAIMS, END, README, RESULT};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").expect("pattern"));

type Key = (String, i64, String);
type Rows = HashMap<Key, HashMap<String, String>>;

fn conditions(root: &Path, evidence: &str) -> Result<Rows, Failure> {
    let text = read(root, evidence)?;
    let Some((_, after)) = text.split_once("\n## Conditions\n") else {
        return Err(Failure::unusable(format!(
            "{evidence}: no `## Conditions` table; rerun the report command its README gives"
        )));
    };
    let table = after.split_once("\n## ").map_or(after, |(table, _)| table);
    let lines: Vec<Vec<&str>> = super::pytext::splitlines(table)
        .into_iter()
        .filter(|line| line.starts_with('|'))
        .map(|line| {
            super::pytext::strip(line)
                .trim_matches('|')
                .split('|')
                .collect()
        })
        .collect();
    let Some(head) = lines.first() else {
        return Err(Failure::new("IndexError", "list index out of range"));
    };
    let head: Vec<&str> = head.iter().map(|cell| super::pytext::strip(cell)).collect();
    let mut rows = Rows::new();
    for cells in lines.iter().skip(2) {
        let row: HashMap<String, String> = head
            .iter()
            .zip(cells.iter())
            .map(|(name, cell)| ((*name).to_owned(), super::pytext::strip(cell).to_owned()))
            .collect();
        let column = |name: &str| {
            row.get(name)
                .cloned()
                .ok_or_else(|| Failure::new("KeyError", repr(name)))
        };
        let key = (column("Family")?, int(&column("N")?)?, column("Arm")?);
        rows.insert(key, row);
    }
    Ok(rows)
}

fn tokens(cell: &str) -> Result<i64, Failure> {
    cell.split(" / ").map(int).sum()
}

fn key_repr(key: &Key) -> String {
    format!("({}, {}, {})", repr(&key.0), key.1, repr(&key.2))
}

fn lookup<'a>(rows: &'a Rows, key: &Key, column: &str) -> Result<&'a str, Failure> {
    let row = rows
        .get(key)
        .ok_or_else(|| Failure::new("KeyError", key_repr(key)))?;
    row.get(column)
        .map(String::as_str)
        .ok_or_else(|| Failure::new("KeyError", repr(column)))
}

fn numbers(spec: &Value) -> Result<Vec<i64>, Failure> {
    let listed = get(spec, "n")?
        .as_array()
        .ok_or_else(|| Failure::new("TypeError", "'n' is not a list"))?;
    listed
        .iter()
        .map(|n| {
            n.as_i64()
                .ok_or_else(|| Failure::new("KeyError", value_repr(n)))
        })
        .collect()
}

fn value(claim: &Value, name: &str, spec: &Value, rows: &Rows) -> Result<String, Failure> {
    if spec.get("trials").is_some() {
        let mut total = 0;
        for row in rows.values() {
            let trials = row
                .get("Trials")
                .ok_or_else(|| Failure::new("KeyError", repr("Trials")))?;
            total += int(trials)?;
        }
        return Ok(total.to_string());
    }
    let family = show(get(claim, "family")?);
    if let Some(arm) = spec.get("group_size") {
        let ns = numbers(spec)?;
        let [n] = ns.as_slice() else {
            return Err(Failure::unusable(format!("{name} needs one group size")));
        };
        return lookup(rows, &(family, *n, show(arm)), "N").map(str::to_owned);
    }
    let arm = match spec.get("passed") {
        Some(passed) if super::pytext::truthy(Some(passed)) => show(passed),
        _ => show(get(spec, "ratio")?),
    };
    let id = || claim.get("id").map(show).unwrap_or_default();
    let missing = |failure: Failure| -> Failure {
        if failure.kind != "KeyError" {
            return failure;
        }
        let id = id();
        let evidence = claim.get("evidence").map(show).unwrap_or_default();
        Failure::unusable(format!(
            "{id}: {evidence} has no {}; fix {name} in {CLAIMS}",
            failure.message
        ))
    };
    if spec.get("passed").is_some() {
        let mut got = BTreeSet::new();
        for n in numbers(spec).map_err(missing)? {
            let cell = lookup(
                rows,
                &(family.clone(), n, arm.clone()),
                "Combined build passed",
            )
            .map_err(missing)?;
            got.insert(cell.split(" (").next().unwrap_or_default().to_owned());
        }
        if got.len() != 1 {
            let joined: Vec<&str> = got.iter().map(String::as_str).collect();
            return Err(Failure::unusable(format!(
                "{}: {arm} passed {} across N = {}; one figure can't state both, so give {name} one N",
                id(),
                joined.join(" and "),
                value_repr(get(spec, "n")?)
            )));
        }
        return Ok(got.into_iter().next().unwrap_or_default());
    }
    let column = show(get(spec, "column").map_err(missing)?);
    let over = show(get(spec, "over").map_err(missing)?);
    let mut ratios = Vec::new();
    for n in numbers(spec).map_err(missing)? {
        let top =
            tokens(lookup(rows, &(family.clone(), n, arm.clone()), &column).map_err(missing)?)?;
        let bottom =
            tokens(lookup(rows, &(family.clone(), n, over.clone()), &column).map_err(missing)?)?;
        if bottom == 0 {
            return Err(Failure::new("ZeroDivisionError", "division by zero"));
        }
        ratios.push(top as f64 / bottom as f64);
    }
    let low = ratios.iter().copied().reduce(f64::min);
    let high = ratios.iter().copied().reduce(f64::max);
    let (Some(low), Some(high)) = (low, high) else {
        return Err(Failure::new("ValueError", "min() arg is an empty sequence"));
    };
    let (low, high) = (format!("{low:.2}"), format!("{high:.2}"));
    Ok(
        if low == high || spec.get("stat").and_then(Value::as_str) == Some("min") {
            low
        } else {
            format!("{low} to {high}")
        },
    )
}

pub fn readme(root: &Path) -> Result<String, Failure> {
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let claims = json(&read(root, CLAIMS)?)?;
    let claims = claims
        .as_array()
        .ok_or_else(|| Failure::new("TypeError", format!("{CLAIMS} is not a list")))?;
    for claim in claims {
        let rows = conditions(root, &show(get(claim, "evidence")?))?;
        let specs = get(claim, "values")?
            .as_object()
            .ok_or_else(|| Failure::new("AttributeError", "'values' is not an object"))?;
        for (name, spec) in specs {
            if values.contains_key(name) {
                return Err(Failure::unusable(format!(
                    "{CLAIMS}: two claims define {name}; rename one"
                )));
            }
            let figure = value(claim, name, spec, &rows)?;
            values.insert(name.clone(), figure);
        }
    }
    let template = read(root, RESULT)?;
    let template = template.trim_matches('\n');
    let mut filled = String::new();
    let mut last = 0;
    for found in PLACEHOLDER.captures_iter(template) {
        let whole = found.get(0).expect("match");
        let Some(figure) = values.get(&found[1]) else {
            return Err(Failure::unusable(format!(
                "{RESULT}: {} is no value in {CLAIMS}; add a claim that recomputes it",
                whole.as_str()
            )));
        };
        filled.push_str(&template[last..whole.start()]);
        filled.push_str(figure);
        last = whole.end();
    }
    filled.push_str(&template[last..]);
    let page = read(root, README)?;
    let mut lines = page.split('\n');
    let mut sections = filled.split("\n\n[");
    let mut output = Vec::new();
    for name in ["headline", "measured", "faq"] {
        let error = || Failure::unusable(format!("{README} and {RESULT} need a {name} region"));
        let section = sections.next().ok_or_else(error)?;
        let (title, body) = section.split_once("]\n").ok_or_else(error)?;
        if title.trim_start_matches('[') != name {
            return Err(error());
        }
        let header = format!("{BEGIN}: {name} -->");
        loop {
            let line = lines.next().ok_or_else(error)?;
            output.push(line);
            if line == header {
                break;
            }
            if line.starts_with(BEGIN) || line == END {
                return Err(error());
            }
        }
        loop {
            let line = lines.next().ok_or_else(error)?;
            if line == END {
                break;
            }
            if line.starts_with(BEGIN) {
                return Err(error());
            }
        }
        output.extend(["", body.trim_end(), "", END]);
    }
    if sections.next().is_some() {
        return Err(Failure::unusable(format!(
            "{RESULT}: unexpected extra region"
        )));
    }
    for line in lines {
        if line.starts_with(BEGIN) || line == END {
            return Err(Failure::unusable(format!(
                "{README}: unexpected generated marker"
            )));
        }
        output.push(line);
    }
    Ok(output.join("\n"))
}
