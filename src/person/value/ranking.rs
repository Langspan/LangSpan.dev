//! The backlog ranking a repository declares in `.langspan/wsjf.json`
//! (issue #743): for each issue it scores, the cost of delay as user and
//! business value, time criticality and risk reduction, and the job size.
//! Its weighted shortest job first (WSJF) is the cost of delay over the
//! size. The Value view lists the open ones with the highest. The file is
//! repository text: it is parsed into bounded numbers, and an unknown key,
//! another version, a size of 0 or an issue scored twice is refused with
//! the reason.

use std::{collections::BTreeSet, path::Path, time::Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::Error;

/// Where the ranking is declared, relative to the repository root.
const PATH: &str = ".langspan/wsjf.json";
const LIMIT: usize = 256 << 10;
/// The most issues a ranking scores, and the highest score of each part.
const ITEMS: usize = 2000;
const SCORE: u64 = 1000;
/// How many open issues the page lists.
const TOP: usize = 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u64,
    ranked: Vec<Item>,
}

/// One scored issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    issue: u64,
    value: u64,
    time: u64,
    risk: u64,
    size: u64,
}

impl Item {
    /// The WSJF in tenths, rounded half up.
    fn tenths(&self) -> u64 {
        let delay = self.value + self.time + self.risk;
        (delay * 20 + self.size) / (2 * self.size)
    }
}

/// Parse and check the ranking file's bytes.
pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Item>, Error> {
    let file: File = serde_json::from_slice(bytes).map_err(|e| {
        crate::text::or_newer(
            std::path::Path::new(PATH),
            &e,
            format!("{PATH} is not valid: {e}"),
        )
    })?;
    if file.version > 1 {
        return Err(crate::text::written_by_newer(
            std::path::Path::new(PATH),
            &format!("version {}", file.version),
        )
        .into());
    }
    if file.version != 1 {
        return Err(format!(
            "{PATH} has version {}; this LangSpan reads version 1",
            file.version
        )
        .into());
    }
    if file.ranked.len() > ITEMS {
        return Err(format!("{PATH} scores more than {ITEMS} issues").into());
    }
    let mut seen = BTreeSet::new();
    for item in &file.ranked {
        let issue = item.issue;
        if !seen.insert(issue) {
            return Err(format!("{PATH} scores issue {issue} twice; keep one entry").into());
        }
        if item.size == 0 {
            return Err(
                format!("{PATH} gives issue {issue} size 0; give a size of 1 or more").into(),
            );
        }
        if [item.value, item.time, item.risk, item.size]
            .iter()
            .any(|n| *n > SCORE)
        {
            return Err(format!("{PATH} gives issue {issue} a score above {SCORE}").into());
        }
    }
    Ok(file.ranked)
}

/// The ranking as committed on `branch` in `root`, or `None` when the
/// branch has none.
pub(super) fn read(
    root: &Path,
    branch: &str,
    deadline: Instant,
) -> Result<Option<Vec<Item>>, Error> {
    crate::work_mix::policy::blob(root, branch, PATH, LIMIT, deadline)?
        .map(|bytes| parse(&bytes))
        .transpose()
}

/// The page's ranking: the open issues with the highest WSJF, each with its
/// type, and how many issues are scored and open. `open` gives an open
/// issue's type, and `None` for one that is closed or not known.
pub(super) fn section(
    found: &Result<Option<Vec<Item>>, String>,
    branch: &str,
    open: impl Fn(u64) -> Option<&'static str>,
) -> Value {
    let source = format!("{PATH} on {branch}");
    let items = match found {
        Ok(Some(items)) => items,
        Ok(None) => {
            return json!({"source": source, "state": "none", "detail": format!(
                "{branch} ranks no issues. To rank them, commit {PATH} there, such as {{\"version\": 1, \"ranked\": [{{\"issue\": 1, \"value\": 8, \"time\": 5, \"risk\": 3, \"size\": 2}}]}}"
            )});
        }
        Err(error) => return super::failed(&source, error),
    };
    let mut shown: Vec<(&Item, &str)> = (items.iter())
        .filter_map(|item| open(item.issue).map(|kind| (item, kind)))
        .collect();
    shown.sort_by(|(a, _), (b, _)| b.tenths().cmp(&a.tenths()).then(a.issue.cmp(&b.issue)));
    let top: Vec<Value> = (shown.iter().take(TOP))
        .map(|(item, kind)| {
            json!({"issue": item.issue, "type": kind, "wsjf": item.tenths() as f64 / 10.0,
                "value": item.value, "time": item.time, "risk": item.risk, "size": item.size})
        })
        .collect();
    json!({"source": source, "state": "ok", "top": top, "ranked": items.len(), "ranked_open": shown.len()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsjf_is_the_cost_of_delay_over_the_size_in_tenths() {
        let item = |value, time, risk, size| Item {
            issue: 1,
            value,
            time,
            risk,
            size,
        };
        assert_eq!(item(13, 8, 13, 5).tenths(), 68);
        assert_eq!(item(3, 3, 8, 2).tenths(), 70);
        assert_eq!(item(13, 8, 8, 13).tenths(), 22);
        assert_eq!(item(1, 0, 0, 4).tenths(), 3);
    }

    #[test]
    fn a_ranking_is_version_1_with_known_keys_bounded_scores_and_one_entry_per_issue() {
        let ok = br#"{"version": 1, "ranked": [{"issue": 7, "value": 1, "time": 2, "risk": 3, "size": 1}]}"#;
        assert_eq!(parse(ok).unwrap().len(), 1);
        let ours = parse(include_bytes!("../../../.langspan/wsjf.json")).unwrap();
        assert!(!ours.is_empty(), "this repository ranks its backlog");
        let entry = |issue: u64, size: u64| {
            format!(r#"{{"issue": {issue}, "value": 1, "time": 1, "risk": 1, "size": {size}}}"#)
        };
        let file = |version: u64, items: &[String]| {
            format!(
                r#"{{"version": {version}, "ranked": [{}]}}"#,
                items.join(",")
            )
        };
        let many: Vec<String> = (0..=ITEMS as u64).map(|n| entry(n, 1)).collect();
        for (bad, said) in [
            (file(2, &[entry(1, 1)]), "version 2".to_owned()),
            (file(1, &[entry(1, 0)]), "size 0".to_owned()),
            (
                file(1, &[entry(4, 1), entry(4, 2)]),
                "issue 4 twice".to_owned(),
            ),
            (file(1, &[entry(1, SCORE + 1)]), format!("above {SCORE}")),
            (file(1, &many), format!("more than {ITEMS}")),
            (
                file(1, &[entry(1, 1).replace("risk", "rsk")]),
                "rsk".to_owned(),
            ),
            (r#"{"version": 1}"#.to_owned(), "ranked".to_owned()),
        ] {
            let error = parse(bad.as_bytes()).unwrap_err().to_string();
            assert!(
                error.starts_with(PATH) && error.contains(&said),
                "{said}: {error}"
            );
        }
    }

    #[test]
    fn the_section_lists_the_open_issues_with_the_highest_wsjf_first() {
        let item = |issue, value, size| Item {
            issue,
            value,
            time: 0,
            risk: 0,
            size,
        };
        let mut items: Vec<Item> = (1..=12).map(|n| item(n, n, 1)).collect();
        items.push(item(99, 500, 1));
        items.push(item(50, 24, 2));
        let open = |n: u64| (n != 99).then_some(if n.is_multiple_of(2) { "bug" } else { "story" });
        let found = section(&Ok(Some(items)), "trunk", open);
        assert_eq!(
            (&found["ranked"], &found["ranked_open"]),
            (&json!(14), &json!(13))
        );
        let order: Vec<_> = (found["top"].as_array().unwrap().iter())
            .map(|t| t["issue"].as_u64().unwrap())
            .collect();
        assert_eq!(
            order,
            [12, 50, 11, 10, 9, 8, 7, 6, 5, 4],
            "12 and 50 tie at 12.0"
        );
        assert_eq!(found["top"][0]["type"], "bug");
        assert_eq!(found["top"][1]["wsjf"], 12.0);
        let none = section(&Ok(None), "trunk", open);
        let detail = none["detail"].as_str().unwrap();
        assert!(
            parse(detail.split_once("such as ").unwrap().1.as_bytes()).is_ok(),
            "{detail}"
        );
        let failed = section(&Err("cannot read".into()), "trunk", open);
        assert_eq!(
            (&failed["state"], &failed["error"]),
            (&json!("failed"), &json!("cannot read"))
        );
    }

    #[test]
    fn a_ranking_for_a_newer_build_is_refused_naming_the_file() {
        let error = parse(br#"{"version":1,"ranked":[],"from_the_future":1}"#)
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with(".langspan/wsjf.json is not valid: unknown field `from_the_future`")
                && error.ends_with(
                    "; if a newer LangSpan wrote it, upgrade, or move .langspan/wsjf.json aside"
                ),
            "{error}"
        );
        assert_eq!(
            parse(br#"{"version":2,"ranked":[]}"#)
                .unwrap_err()
                .to_string(),
            ".langspan/wsjf.json was written by a newer LangSpan (`version 2` is unknown to this build); upgrade, or move .langspan/wsjf.json aside"
        );
    }
}
