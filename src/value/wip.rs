//! Work in progress by area (issue #741): the sessions working now, each on
//! the issue its latest prompt names, grouped by that issue's `area:` label
//! and set against the work-mix policy's limit per area, and classed by the
//! issue's `type:` label. A prompt is the owner's text: only the first issue
//! number in it is kept. An area is a label name GitHub gave, kept as text.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::{github::Github, policy};

/// The first `#N` in `text`, of 1 to 9 digits and not inside a word, a
/// longer number or a character reference such as `&#39;`.
pub(super) fn issue_named(text: &str) -> Option<u64> {
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let bytes = text.as_bytes();
    text.match_indices('#').find_map(|(at, _)| {
        let before = at.checked_sub(1).and_then(|i| bytes.get(i));
        let rest = text.get(at + 1..)?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let inside = word(before) || before == Some(&b'&') || word(rest.as_bytes().get(digits));
        (!inside && (1..=9).contains(&digits)).then(|| rest.get(..digits)?.parse().ok())?
    })
}

/// The section: how many sessions work now and how many name no issue;
/// then, with GitHub's issues, each area's sessions and issues against
/// `per_area`, the sessions on issues with no area, and each class's
/// sessions. Without GitHub, `detail` says how to turn it on.
pub(super) fn section(
    working: &[Option<u64>],
    github: Option<&Github>,
    per_area: Option<u64>,
    detail: &str,
) -> Value {
    let named: Vec<u64> = working.iter().flatten().copied().collect();
    let mut out = Map::new();
    let source = "the coordinator's event log, with GitHub's issue labels for areas and types";
    out.insert("source".into(), source.into());
    out.insert("per_area".into(), json!(per_area));
    out.insert("working".into(), working.len().into());
    out.insert("no_issue".into(), (working.len() - named.len()).into());
    let Some(github) = github else {
        out.insert("state".into(), "no_github".into());
        out.insert("detail".into(), detail.into());
        return Value::Object(out);
    };
    let mut areas = BTreeMap::<&str, (u64, BTreeSet<u64>)>::new();
    let mut no_area = (0, BTreeSet::new());
    let mut classes: BTreeMap<&str, u64> = (policy::CLASSES.iter().copied())
        .chain(["unclassified"])
        .map(|class| (class, 0))
        .collect();
    for issue in named {
        let (kind, area) = github.type_and_area(issue).unwrap_or(("untyped", None));
        let class = policy::issue_class(kind).unwrap_or("unclassified");
        *classes.entry(class).or_default() += 1;
        let slot = match area {
            Some(area) => areas.entry(area).or_default(),
            None => &mut no_area,
        };
        slot.0 += 1;
        slot.1.insert(issue);
    }
    let over = |sessions: u64| per_area.is_some_and(|limit| sessions > limit);
    let areas: Vec<Value> = (areas.into_iter())
        .map(|(area, (sessions, issues))| {
            json!({"area": area, "sessions": sessions, "issues": issues, "over": over(sessions)})
        })
        .collect();
    out.insert("state".into(), "ok".into());
    out.insert("areas".into(), areas.into());
    out.insert(
        "no_area".into(),
        json!({"sessions": no_area.0, "issues": no_area.1}),
    );
    out.insert("classes".into(), json!(classes));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_names_the_first_issue_number_outside_words() {
        for (text, want) in [
            ("Resolve issue #741 in Langspan/LangSpan.dev", Some(741)),
            ("#22 and #34", Some(22)),
            ("(#5)", Some(5)),
            ("Fixes #12.", Some(12)),
            ("a#3 then #4", Some(4)),
            ("&#39; then #8", Some(8)),
            ("#4x then #9", Some(9)),
            ("#1234567890 is too long", None),
            ("# heading and #", None),
            ("no number", None),
        ] {
            assert_eq!(issue_named(text), want, "{text}");
        }
    }

    /// Issues as GitHub's `issues` page gives them, with these labels.
    fn github(issues: &[(u64, &[&str])]) -> Github {
        let page: Vec<Value> = (issues.iter())
            .map(|(number, labels)| {
                let labels: Vec<Value> = labels.iter().map(|name| json!({"name": name})).collect();
                json!({"number": number, "title": "t", "labels": labels,
                    "created_at": "2026-11-25T10:00:00Z", "closed_at": null})
            })
            .collect();
        let mut github = Github::default();
        let read = github.add_issues(&serde_json::to_vec(&page).unwrap());
        assert_eq!(read.unwrap(), issues.len());
        github
    }

    #[test]
    fn sessions_group_by_their_issues_area_against_the_limit_and_by_class() {
        let long = format!("area: {}", "x".repeat(100));
        let github = github(&[
            (1, &["type: story", "area: H The person's view"]),
            (2, &["area: H The person's view", "bug"]),
            (3, &["type: enabler", "area: F Checks and landing"]),
            (4, &["type: epic"]),
            (5, &[&long]),
        ]);
        // Issue 9 was not read.
        let working = [
            Some(1),
            Some(2),
            Some(1),
            Some(3),
            Some(4),
            Some(9),
            Some(5),
            None,
        ];
        let found = section(&working, Some(&github), Some(1), "");
        assert_eq!(
            (&found["state"], &found["working"]),
            (&json!("ok"), &json!(8))
        );
        assert_eq!(found["no_issue"], 1);
        let capped: String = long.chars().take(80).collect();
        assert_eq!(
            found["areas"],
            json!([
                {"area": "area: F Checks and landing", "sessions": 1, "issues": [3], "over": false},
                {"area": "area: H The person's view", "sessions": 3, "issues": [1, 2], "over": true},
                {"area": capped, "sessions": 1, "issues": [5], "over": false},
            ])
        );
        assert_eq!(found["no_area"], json!({"sessions": 2, "issues": [4, 9]}));
        let classes = json!({"feature": 2, "bug": 1, "enabler": 1, "unclassified": 3});
        assert_eq!(found["classes"], classes);
        let unlimited = section(&working, Some(&github), None, "");
        let flags: Vec<&Value> = (unlimited["areas"].as_array().unwrap().iter())
            .map(|area| &area["over"])
            .collect();
        assert!(
            flags.iter().all(|over| **over == false),
            "no limit, none over"
        );
        assert_eq!(unlimited["per_area"], Value::Null);
        let off = section(&working, None, Some(1), "run gh");
        assert_eq!(
            (&off["state"], &off["detail"]),
            (&json!("no_github"), &json!("run gh"))
        );
        assert_eq!((&off["working"], off.get("areas")), (&json!(8), None));
    }
}
