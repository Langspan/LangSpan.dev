//! The work-mix policy a repository declares in `.langspan/work-mix.json`
//! (issue #741): the share of landed work it aims to spend on features, bug
//! fixes and enablers, in percent. The Value view reports the landed mix
//! against it. A landed change's class comes from its Conventional Commits
//! type. The file is repository text: it is parsed into numbers and bounded,
//! and an unknown key, another version or shares that don't add up to 100 are
//! refused, so a misspelt key never passes unnoticed.

use std::{path::Path, time::Instant};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Error;

/// Where the policy is declared, relative to the repository root.
pub(super) const PATH: &str = ".langspan/work-mix.json";
const LIMIT: usize = 4096;

/// The classes of work, in the order the policy and the page give them.
pub(super) const CLASSES: [&str; 3] = ["feature", "bug", "enabler"];
/// The mix a repository that declares none is measured against.
const DEFAULT: Mix = Mix {
    feature: 70,
    bug: 20,
    enabler: 10,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u64,
    mix: Mix,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Mix {
    feature: u64,
    bug: u64,
    enabler: u64,
}

/// The shares a policy aims for, in the order of `CLASSES`, adding up to 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Policy(pub(super) [u64; 3]);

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
    if file.version != 1 {
        return Err(format!(
            "{PATH} has version {}; this LangSpan reads version 1",
            file.version
        )
        .into());
    }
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
    Ok(Policy([feature, bug, enabler]))
}

/// The policy as committed on `branch` in `root`, or `None` when the branch
/// has no policy file.
pub(super) fn read(root: &Path, branch: &str, deadline: Instant) -> Result<Option<Policy>, Error> {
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
        Ok(Some(Policy(shares))) => {
            let mix: Map<String, Value> = (CLASSES.iter().zip(shares))
                .map(|(class, share)| ((*class).to_owned(), json!(share)))
                .collect();
            json!({"source": source, "state": "ok", "mix": mix})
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
    fn a_policy_adds_up_to_100_in_version_1_with_known_keys_only() {
        let ours = parse(include_bytes!("../../.langspan/work-mix.json")).unwrap();
        assert_eq!(ours.0.iter().sum::<u64>(), 100);
        let ok = br#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}}"#;
        assert_eq!(parse(ok).unwrap(), Policy([70, 20, 10]));
        for (bad, said) in [
            (
                r#"{"version": 2, "mix": {"feature": 70, "bug": 20, "enabler": 10}}"#,
                "version 2",
            ),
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
        let policy = r#"{"version": 1, "mix": {"feature": 50, "bug": 25, "enabler": 25}}"#;
        std::fs::write(root.join(PATH), policy).unwrap();
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "chore: the policy"]);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let found = read(&root, "main", deadline).unwrap();
        assert_eq!(found, Some(Policy([50, 25, 25])));
        assert_eq!(read(&root, "bare", deadline).unwrap(), None);
        std::fs::write(root.join(PATH), "{}").unwrap();
        git(&["commit", "--quiet", "-am", "chore: break it"]);
        let error = read(&root, "main", deadline).unwrap_err().to_string();
        assert!(error.contains("not valid"), "{error}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_section_gives_the_shares_or_says_how_to_declare_them() {
        let ok = section(&Ok(Some(Policy([70, 20, 10]))), "trunk");
        assert_eq!(ok["mix"], json!({"feature": 70, "bug": 20, "enabler": 10}));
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
