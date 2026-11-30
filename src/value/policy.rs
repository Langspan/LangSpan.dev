//! The work-mix policy a repository declares in `.langspan/work-mix.json`
//! (issue #741): the share of landed work it aims to spend on features, bug
//! fixes and enablers, in percent, and from version 2 how many sessions may
//! work in one area at once. The Value view reports the landed mix and the
//! work in progress against it. A landed change's class comes from its
//! Conventional Commits type, an issue's from its `type:` label. The file is
//! repository text: it is parsed into numbers and bounded, and an unknown key,
//! another version or shares that don't add up to 100 are refused, so a
//! misspelt key never passes unnoticed.

use std::{path::Path, time::Instant};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Error;

/// Where the policy is declared, relative to the repository root.
pub(super) const PATH: &str = crate::issue_areas::POLICY_PATH;
const LIMIT: usize = 4096;

/// The classes of work, in the order the policy and the page give them.
pub(super) const CLASSES: [&str; 3] = ["feature", "bug", "enabler"];
/// The mix a repository that declares none is measured against.
const DEFAULT: Mix = Mix {
    feature: 70,
    bug: 20,
    enabler: 10,
};
/// The policy of a repository that declares none.
pub(crate) const NONE_DECLARED: Policy = Policy {
    mix: [DEFAULT.feature, DEFAULT.bug, DEFAULT.enabler],
    per_area: None,
};

/// The most sessions a policy may allow in one area.
const MAX_PER_AREA: u64 = 64;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u64,
    mix: Mix,
    /// Version 2 only.
    wip: Option<Wip>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wip {
    per_area: u64,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Mix {
    feature: u64,
    bug: u64,
    enabler: u64,
}

/// What a policy aims for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    /// The shares, in the order of `CLASSES`, adding up to 100.
    pub(crate) mix: [u64; 3],
    /// The most sessions working in one area at once, when limited.
    pub(crate) per_area: Option<u64>,
}

/// The class of an issue of type `kind`, one of `github::TYPES`: a story is
/// a feature, and a bug and an enabler are themselves. An epic or an
/// untyped issue has none.
pub(super) fn issue_class(kind: &str) -> Option<&'static str> {
    match kind {
        "story" => Some("feature"),
        "bug" => Some("bug"),
        "enabler" => Some("enabler"),
        _ => None,
    }
}

/// The class of a change of Conventional Commits type `kind`, one of
/// `history::TYPES`: `feat` is a feature, `fix` a bug fix, and tests, docs,
/// refactors, chores and CI are enablers. A change of no known type has none.
pub(super) fn class(kind: Option<&str>) -> Option<&'static str> {
    match kind? {
        "feat" => Some("feature"),
        "fix" => Some("bug"),
        "test" | "docs" | "refactor" | "chore" | "ci" => Some("enabler"),
        _ => None,
    }
}

/// Parse and check the policy file's bytes.
pub(super) fn parse(bytes: &[u8]) -> Result<Policy, Error> {
    let file: File =
        serde_json::from_slice(bytes).map_err(|e| format!("{PATH} is not valid: {e}"))?;
    let per_area = match (file.version, file.wip) {
        (1, None) => None,
        (1, Some(_)) => {
            return Err(format!("{PATH} gives wip in version 1; set version 2 to use it").into());
        }
        (2, Some(Wip { per_area })) if (1..=MAX_PER_AREA).contains(&per_area) => Some(per_area),
        (2, Some(Wip { per_area })) => {
            return Err(format!(
                "{PATH} allows {per_area} sessions per area; give wip.per_area from 1 to {MAX_PER_AREA}"
            )
            .into());
        }
        (2, None) => {
            return Err(format!(
                "{PATH} has version 2 without wip; give wip.per_area, such as {{\"per_area\": 1}}"
            )
            .into());
        }
        (version, _) => {
            return Err(format!(
                "{PATH} has version {version}; this LangSpan reads versions 1 and 2"
            )
            .into());
        }
    };
    let Mix {
        feature,
        bug,
        enabler,
    } = file.mix;
    let sum = [feature, bug, enabler]
        .into_iter()
        .fold(0u64, u64::saturating_add);
    if sum != 100 {
        return Err(format!(
            "{PATH} has shares adding up to {sum}; give feature, bug and enabler in percent, adding up to 100"
        )
        .into());
    }
    Ok(Policy {
        mix: [feature, bug, enabler],
        per_area,
    })
}

/// The policy as committed on `branch` in `root`, or `None` when the branch
/// has no policy file.
pub(crate) fn read(root: &Path, branch: &str, deadline: Instant) -> Result<Option<Policy>, Error> {
    blob(root, branch, PATH, LIMIT, deadline)?
        .map(|bytes| parse(&bytes))
        .transpose()
}

/// The file at `path` as committed on `branch` in `root`, at most `limit`
/// bytes, or `None` when the branch has no such file.
pub(super) fn blob(
    root: &Path,
    branch: &str,
    path: &str,
    limit: usize,
    deadline: Instant,
) -> Result<Option<Vec<u8>>, Error> {
    let spec = format!("{branch}:{path}");
    let args = ["cat-file", "blob", "--end-of-options", &spec];
    let (status, bytes) = crate::git::run_with_env(root, &args, &[], deadline, limit)
        .map_err(|e| format!("cannot read {path} on {branch}: {e}"))?;
    Ok(status.success().then_some(bytes))
}

/// The page's policy section: where it was read, then its shares, that
/// `branch` declares none and how to declare one, or why it can't be read.
pub(super) fn section(policy: &Result<Option<Policy>, String>, branch: &str) -> Value {
    let source = format!("{PATH} on {branch}");
    match policy {
        Ok(Some(Policy { mix, per_area })) => {
            let mix: Map<String, Value> = (CLASSES.iter().zip(mix))
                .map(|(class, share)| ((*class).to_owned(), json!(share)))
                .collect();
            json!({"source": source, "state": "ok", "mix": mix, "per_area": per_area})
        }
        // Without one, the page measures against the default (issue #743).
        Ok(None) => json!({"source": source, "state": "none", "mix": DEFAULT, "detail": format!(
            "{branch} declares no work mix, so the default of 70% features, 20% bugs and 10% enablers applies. To set one, commit {PATH} there, such as {{\"version\": 1, \"mix\": {{\"feature\": 70, \"bug\": 20, \"enabler\": 10}}}}"
        )}),
        Err(error) => json!({"source": source, "state": "failed", "error": error}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_known_type_has_one_class_and_others_have_none() {
        let classes: Vec<_> = super::super::history::TYPES
            .into_iter()
            .map(|kind| class(Some(kind)))
            .collect();
        let want = [
            "feature", "bug", "enabler", "enabler", "enabler", "enabler", "enabler",
        ];
        assert_eq!(classes, want.map(Some));
        assert_eq!(class(None), None);
        assert_eq!(class(Some("perf")), None);
    }

    #[test]
    fn an_issue_type_gives_the_class_of_the_work_it_names() {
        let classes = super::super::github::TYPES.map(issue_class);
        let want = [Some("feature"), Some("bug"), Some("enabler"), None, None];
        assert_eq!(classes, want);
        assert!(classes.iter().flatten().all(|c| CLASSES.contains(c)));
    }

    const fn policy(mix: [u64; 3], per_area: Option<u64>) -> Policy {
        Policy { mix, per_area }
    }

    #[test]
    fn a_policy_adds_up_to_100_with_known_keys_and_a_bounded_wip_limit() {
        let ours = parse(include_bytes!("../../.langspan/work-mix.json")).unwrap();
        assert_eq!(ours.mix.iter().sum::<u64>(), 100);
        assert_eq!(ours.per_area, Some(1), "this repository's limit");
        let ok = br#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}}"#;
        assert_eq!(parse(ok).unwrap(), policy([70, 20, 10], None));
        let mix = r#""mix": {"feature": 70, "bug": 20, "enabler": 10}"#;
        for per_area in [1, MAX_PER_AREA] {
            let v2 = format!(r#"{{"version": 2, {mix}, "wip": {{"per_area": {per_area}}}}}"#);
            let want = policy([70, 20, 10], Some(per_area));
            assert_eq!(parse(v2.as_bytes()).unwrap(), want);
        }
        let wip = |version: u64, wip: &str| format!(r#"{{"version": {version}, {mix}{wip}}}"#);
        let cases = [
            (wip(2, ""), "without wip"),
            (wip(1, r#", "wip": {"per_area": 1}"#), "in version 1"),
            (wip(2, r#", "wip": {"per_area": 0}"#), "allows 0 sessions"),
            (wip(2, r#", "wip": {"per_area": 65}"#), "from 1 to 64"),
            (wip(2, r#", "wip": {"per_area": -1}"#), "not valid"),
            (wip(2, r#", "wip": {"per_area": 1, "x": 1}"#), "x"),
            (wip(3, r#", "wip": {"per_area": 1}"#), "versions 1 and 2"),
        ];
        for (bad, said) in &cases {
            let error = parse(bad.as_bytes()).unwrap_err().to_string();
            assert!(
                error.starts_with(PATH) && error.contains(said),
                "{bad}: {error}"
            );
        }
        for (bad, said) in [
            (
                r#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 20}}"#,
                "adding up to 110",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 70, "bug": 30}}"#,
                "enabler",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 70, "bugs": 20, "enabler": 10}}"#,
                "bugs",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 1, "bug": 1, "enabler": 18446744073709551615}}"#,
                "adding up to",
            ),
            (
                r#"{"version": 1, "mix": {"feature": -1, "bug": 1, "enabler": 100}}"#,
                "not valid",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "x": 1}"#,
                "x",
            ),
        ] {
            let error = parse(bad.as_bytes()).unwrap_err().to_string();
            assert!(
                error.starts_with(PATH) && error.contains(said),
                "{bad}: {error}"
            );
        }
    }

    /// What Git answers for a branch with the file and one without it is
    /// what this verifies, so it runs Git on a temporary repository.
    #[test]
    fn read_takes_the_file_from_the_branch_and_none_when_it_has_none() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-work-mix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".langspan")).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "-C",
                ])
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "--quiet", "--initial-branch=main"]);
        git(&["commit", "--quiet", "--allow-empty", "-m", "start"]);
        git(&["branch", "bare"]);
        let file = r#"{"version": 1, "mix": {"feature": 50, "bug": 25, "enabler": 25}}"#;
        std::fs::write(root.join(PATH), file).unwrap();
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "chore: the policy"]);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let found = read(&root, "main", deadline).unwrap();
        assert_eq!(found, Some(policy([50, 25, 25], None)), "version 1");
        assert_eq!(read(&root, "bare", deadline).unwrap(), None);
        std::fs::write(root.join(PATH), "{}").unwrap();
        git(&["commit", "--quiet", "-am", "chore: break it"]);
        let error = read(&root, "main", deadline).unwrap_err().to_string();
        assert!(error.contains("not valid"), "{error}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_section_gives_the_shares_or_says_how_to_declare_them() {
        let ok = section(&Ok(Some(policy([70, 20, 10], Some(2)))), "trunk");
        assert_eq!(ok["mix"], json!({"feature": 70, "bug": 20, "enabler": 10}));
        assert_eq!(ok["per_area"], 2, "the limit is given");
        assert_eq!(ok["source"], ".langspan/work-mix.json on trunk");
        let none = section(&Ok(None), "trunk");
        assert_eq!(none["state"], "none");
        assert_eq!(none["mix"], ok["mix"], "the default is 70/20/10");
        let detail = none["detail"].as_str().unwrap();
        let example = detail.split_once("such as ").unwrap().1;
        assert!(parse(example.as_bytes()).is_ok(), "{detail}");
        let failed = section(&Err("cannot read".into()), "trunk");
        assert_eq!(
            (&failed["state"], &failed["error"]),
            (&json!("failed"), &json!("cannot read"))
        );
    }
}
