use super::{FEATURE_MAP, ISSUES, get, json, list, read};
use crate::value::{show, truthy};
use serde_json::Value;
use std::path::Path;

type Listed = (&'static str, &'static str, fn(&str) -> String);

fn text(value: &Value, key: &str) -> Result<String, String> {
    get(value, key).map(show)
}

fn anchor(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == ' ' || *c == '-')
        .collect::<String>()
        .replace(' ', "-")
}

fn feature_link(path: &str) -> String {
    let (file, anchor) = path.split_once('#').unwrap_or((path, ""));
    let target = match file.strip_prefix("docs/") {
        Some(inside) => inside.to_owned(),
        None => format!("../{file}"),
    };
    let anchor = if anchor.is_empty() {
        String::new()
    } else {
        format!("#{anchor}")
    };
    format!("[{path}]({target}{anchor})")
}

fn items(feature: &Value, key: &str) -> Vec<String> {
    match feature.get(key) {
        Some(Value::Array(listed)) => listed.iter().map(show).collect(),
        _ => Vec::new(),
    }
}

pub fn feature_map(root: &Path) -> Result<Vec<String>, String> {
    let map = json(&read(root, FEATURE_MAP)?)?;
    let areas = list(&map, "areas")?;
    let mut body = vec![
        "| Area | Features | Released | On trunk | Proposed |".to_owned(),
        "| --- | --- | --- | --- | --- |".to_owned(),
    ];
    for area in areas {
        let features = list(area, "features")?;
        let mut statuses = Vec::new();
        for feature in features {
            statuses.push(text(feature, "status")?);
        }
        let counts: Vec<String> = ["released", "on trunk", "proposed"]
            .iter()
            .map(|status| statuses.iter().filter(|s| s == status).count().to_string())
            .collect();
        let name = text(area, "name")?;
        body.push(format!(
            "| [{name}](#{}) | {} | {} |",
            anchor(&name),
            statuses.len(),
            counts.join(" | ")
        ));
    }
    for area in areas {
        body.extend([
            String::new(),
            format!("## {}", text(area, "name")?),
            String::new(),
            text(area, "summary")?,
        ]);
        for feature in list(area, "features")? {
            let mut status = text(feature, "status")?;
            if feature.get("issue").is_some_and(truthy) {
                let issue = show(get(feature, "issue")?);
                status.push_str(&format!(" ([#{issue}]({ISSUES}/{issue}))"));
            }
            let mut rows = vec![("Status".to_owned(), status)];
            let lists: [Listed; 4] = [
                ("Where you meet it", "where", |item| item.to_owned()),
                ("Code", "modules", |item| format!("`{item}`")),
                ("Docs", "docs", feature_link),
                ("Tests", "tests", |item| format!("`{item}`")),
            ];
            for (label, key, render) in lists {
                let listed = items(feature, key);
                if !listed.is_empty() {
                    let shown: Vec<String> = listed.iter().map(|item| render(item)).collect();
                    rows.push((label.to_owned(), shown.join(", ")));
                }
            }
            if feature.get("verify").is_some_and(truthy) {
                rows.push(("Verify".to_owned(), text(feature, "verify")?));
            }
            body.extend([
                String::new(),
                format!("### {}", text(feature, "name")?),
                String::new(),
                format!("`{}`: {}", text(feature, "id")?, text(feature, "summary")?),
                String::new(),
            ]);
            body.extend(
                rows.into_iter()
                    .map(|(label, line)| format!("- **{label}:** {line}")),
            );
        }
    }
    Ok(body)
}
