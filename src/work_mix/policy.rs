//! The work-mix policy a repository declares in `.langspan/work-mix.json`
//! (issue #741): the share of landed work it aims to spend on features, bug
//! fixes and enablers, in percent, and from version 2 how many sessions may
//! work in one area at once. The Value view reports the landed mix and the
//! work in progress against it. A landed change's class comes from its
//! Conventional Commits type, an issue's from its `type:` label. The file is
//! repository text: it is parsed into numbers and bounded, and an unknown key,
//! another version or shares that don't add up to 100 are refused, so a
//! misspelled key never passes unnoticed.

use std::{path::Path, time::Instant};

use serde::Deserialize;

use crate::Error;

/// Where the policy is declared, relative to the repository root.
const PATH: &str = super::issue_areas::POLICY_PATH;
const LIMIT: usize = 4096;

/// The policy of a repository that declares none.
pub(crate) const NONE_DECLARED: Policy = Policy {
    mix: [70, 20, 10],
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mix {
    feature: u64,
    bug: u64,
    enabler: u64,
}

/// What a policy aims for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    /// The shares, for features, bugs and enablers, adding up to 100.
    pub(crate) mix: [u64; 3],
    /// The most sessions working in one area at once, when limited.
    pub(crate) per_area: Option<u64>,
}

/// Parse and check the policy file's bytes.
pub(crate) fn parse(branch: &str, bytes: &[u8]) -> Result<Policy, Error> {
    let file: File = serde_json::from_slice(bytes)
        .map_err(|e| crate::text::or_newer_at(branch, &e, format!("{PATH} is not valid: {e}")))?;
    let per_area = match (file.version, file.wip) {
        (1, None) => Ok(None),
        (1, Some(_)) => Err(format!(
            "{PATH} gives wip in version 1; set version 2 to use it"
        )),
        (2, Some(Wip { per_area })) if (1..=MAX_PER_AREA).contains(&per_area) => Ok(Some(per_area)),
        (2, Some(Wip { per_area })) => Err(format!(
            "{PATH} allows {per_area} sessions per area; give wip.per_area from 1 to {MAX_PER_AREA}"
        )),
        (2, None) => Err(format!(
            "{PATH} has version 2 without wip; give wip.per_area, such as {{\"per_area\": 1}}"
        )),
        (version, _) => Err(format!(
            "{PATH} has version {version}; this LangSpan reads versions 1 and 2"
        )),
    }?;
    let Mix {
        feature,
        bug,
        enabler,
    } = file.mix;
    let sum = feature.saturating_add(bug).saturating_add(enabler);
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
        .map(|bytes| parse(branch, &bytes))
        .transpose()
}

/// The file at `path` as committed on `branch` in `root`, at most `limit`
/// bytes, or `None` when the branch has no such file.
pub(crate) fn blob(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_takes_the_file_from_the_branch_and_none_when_it_has_none() {
        let root = std::env::temp_dir().join(format!("ls-policy-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "--quiet", "--initial-branch=main"]);
        std::fs::create_dir_all(root.join(".langspan")).unwrap();
        git(&["commit", "--quiet", "--allow-empty", "-m", "start"]);
        git(&["branch", "bare"]);
        let file = r#"{"version": 1, "mix": {"feature": 50, "bug": 25, "enabler": 25}}"#;
        std::fs::write(root.join(PATH), file).unwrap();
        git(&["add", "."]);
        git(&["commit", "--quiet", "-m", "chore: the policy"]);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let found = read(&root, "main", deadline).unwrap();
        assert_eq!(
            found,
            Some(Policy {
                mix: [50, 25, 25],
                per_area: None
            }),
            "version 1"
        );
        assert_eq!(read(&root, "bare", deadline).unwrap(), None);
        std::fs::write(root.join(PATH), "{}").unwrap();
        git(&["commit", "--quiet", "-am", "chore: break it"]);
        let error = read(&root, "main", deadline).unwrap_err().to_string();
        assert!(error.contains("not valid"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }

    const fn policy(mix: [u64; 3], per_area: Option<u64>) -> Policy {
        Policy { mix, per_area }
    }

    #[test]
    fn a_policy_adds_up_to_100_with_known_keys_and_a_bounded_wip_limit() {
        let ours = parse("main", include_bytes!("../../.langspan/work-mix.json")).unwrap();
        assert_eq!(ours.mix.iter().sum::<u64>(), 100);
        assert_eq!(ours.per_area, Some(1), "this repository's limit");
        let ok = br#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}}"#;
        assert_eq!(parse("main", ok).unwrap(), policy([70, 20, 10], None));
        let mix = r#""mix": {"feature": 70, "bug": 20, "enabler": 10}"#;
        for per_area in [1, MAX_PER_AREA] {
            let v2 = format!(r#"{{"version": 2, {mix}, "wip": {{"per_area": {per_area}}}}}"#);
            let want = policy([70, 20, 10], Some(per_area));
            assert_eq!(parse("main", v2.as_bytes()).unwrap(), want);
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
            (
                r#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 20}}"#.into(),
                "adding up to 110",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 70, "bug": 30}}"#.into(),
                "enabler",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 70, "bugs": 20, "enabler": 10}}"#.into(),
                "bugs",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 1, "bug": 1, "enabler": 18446744073709551615}}"#.into(),
                "adding up to",
            ),
            (
                r#"{"version": 1, "mix": {"feature": -1, "bug": 1, "enabler": 100}}"#.into(),
                "not valid",
            ),
            (
                r#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "x": 1}"#.into(),
                "x",
            ),
        ];
        for (bad, said) in &cases {
            let error = parse("main", bad.as_bytes()).unwrap_err().to_string();
            assert!(
                error.starts_with(PATH) && error.contains(said),
                "{bad}: {error}"
            );
        }
    }

    #[test]
    fn a_policy_for_a_newer_build_is_refused_naming_the_file() {
        let text = r#"{"version": 1, "mix": {"feature": 70, "bug": 20, "enabler": 10}, "from_the_future": 1}"#;
        let error = parse("main", text.as_bytes()).unwrap_err().to_string();
        assert!(
            error.starts_with(
                ".langspan/work-mix.json is not valid: unknown field `from_the_future`"
            ) && error.ends_with("; if a newer LangSpan wrote it, upgrade, or change it at main"),
            "{error}"
        );
    }
}
