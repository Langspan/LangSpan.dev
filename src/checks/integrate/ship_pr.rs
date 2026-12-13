use crate::{git, git::github};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const MAX_URL: usize = 256;
const OPEN_FIELDS: &str =
    "number,url,isCrossRepository,headRefName,baseRefName,headRepository,headRepositoryOwner";
const OPEN_LIMIT: &str = "100";

pub(super) struct Target {
    repository: String,
    gh: PathBuf,
    base: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadRepository {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    name_with_owner: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadRepositoryOwner {
    login: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenPull {
    number: u64,
    url: String,
    head_ref_name: String,
    base_ref_name: String,
    is_cross_repository: bool,
    #[serde(default)]
    head_repository: Option<HeadRepository>,
    #[serde(default)]
    head_repository_owner: Option<HeadRepositoryOwner>,
}

impl OpenPull {
    fn matches_target(&self, repository: &str, branch: &str, base: &str) -> bool {
        if self.is_cross_repository || self.head_ref_name != branch || self.base_ref_name != base {
            return false;
        }
        if let Some(full) = self
            .head_repository
            .as_ref()
            .and_then(|repo| repo.name_with_owner.as_deref())
        {
            return full.eq_ignore_ascii_case(repository);
        }
        match (
            self.head_repository_owner.as_ref(),
            self.head_repository
                .as_ref()
                .and_then(|repo| repo.name.as_deref()),
        ) {
            (Some(owner), Some(name)) => {
                format!("{}/{name}", owner.login).eq_ignore_ascii_case(repository)
            }
            _ => false,
        }
    }
}

fn git_config_all(root: &Path, key: &str, deadline: Instant) -> Vec<String> {
    let raw = git::output(
        root,
        &["config", "--null", "--get-all", key],
        deadline,
        16 * 1024,
    )
    .unwrap_or_default();
    raw.split(|&b| b == 0)
        .map(|entry| String::from_utf8_lossy(entry).trim().to_owned())
        .filter(|entry| !entry.is_empty())
        .collect()
}

fn rewrite_push_instead_of(url: &str, raw_rules: &[u8]) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for entry in raw_rules.split(|&b| b == 0) {
        if entry.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(entry);
        let Some((key, prefix)) = text.split_once('\n') else {
            continue;
        };
        if prefix.is_empty() {
            continue;
        }
        let Some(tail) = url.strip_prefix(prefix) else {
            continue;
        };
        let Some(rest) = key.strip_prefix("url.") else {
            continue;
        };
        let Some(split) = rest.len().checked_sub(".pushinsteadof".len()) else {
            continue;
        };
        let (Some(replacement), Some(suffix)) = (rest.get(..split), rest.get(split..)) else {
            continue;
        };
        if replacement.is_empty() || !suffix.eq_ignore_ascii_case(".pushinsteadof") {
            continue;
        }
        if best
            .as_ref()
            .is_none_or(|(best_len, _)| prefix.len() > *best_len)
        {
            best = Some((prefix.len(), format!("{replacement}{tail}")));
        }
    }
    best.map(|(_, rewritten)| rewritten)
}

fn validate_push_url(remote: &str, fetch_repo: &str, push_url: &str) -> Result<(), crate::Error> {
    let Some(push_repo) = github::repository(push_url.trim()) else {
        return Err(format!(
            "{remote}'s push URL is not a github.com remote; ship --pr requires fetch and push to target the same GitHub repository; nothing was pushed"
        )
        .into());
    };
    if !push_repo.eq_ignore_ascii_case(fetch_repo) {
        return Err(format!(
            "{remote} fetches from {fetch_repo} but pushes to {push_repo}; ship --pr requires fetch and push to target the same GitHub repository; nothing was pushed"
        )
        .into());
    }
    Ok(())
}

fn resolve_repository(
    root: &Path,
    remote: &str,
    deadline: Instant,
) -> Result<String, crate::Error> {
    let fetch_urls = git_config_all(root, &format!("remote.{remote}.url"), deadline);
    let fetch_url = fetch_urls.first().map(String::as_str).unwrap_or("");
    let fetch_repo = github::require_repository(remote, fetch_url, "ship --pr")?;
    let push_urls = git_config_all(root, &format!("remote.{remote}.pushurl"), deadline);
    if push_urls.len() > 1 {
        return Err(format!(
            "{remote} has multiple push URLs (remote.{remote}.pushurl); ship --pr requires one GitHub repository so the pushed branch and pull request match; nothing was pushed"
        )
        .into());
    }
    if let Some(push_url) = push_urls.first() {
        validate_push_url(remote, &fetch_repo, push_url)?;
        return Ok(fetch_repo);
    }
    if fetch_urls.len() > 1 {
        return Err(format!(
            "{remote} has multiple URLs (remote.{remote}.url); ship --pr requires one GitHub repository so the pushed branch and pull request match; nothing was pushed"
        )
        .into());
    }
    let rules = git::output(
        root,
        &[
            "config",
            "--null",
            "--get-regexp",
            "^url\\..*\\.pushinsteadof$",
        ],
        deadline,
        64 * 1024,
    )
    .unwrap_or_default();
    if let Some(rewritten) = rewrite_push_instead_of(fetch_url, &rules) {
        validate_push_url(remote, &fetch_repo, &rewritten)?;
    }
    Ok(fetch_repo)
}

pub(super) fn prepare(
    root: &Path,
    remote: &str,
    branch: &str,
    default_branch: &str,
    base: Option<&str>,
    deadline: Instant,
) -> Result<Target, crate::Error> {
    let base = match base {
        Some(base) => {
            let base = crate::checks::integrate::revision(base)?;
            if base == branch || base == "HEAD" || base.starts_with("refs/") {
                return Err(format!(
                    "pull request base cannot be {base:?}: give a branch name different from {branch:?}"
                )
                .into());
            }
            base.to_owned()
        }
        None => default_branch.to_owned(),
    };
    let repository = resolve_repository(root, remote, deadline)?;
    let gh = github::require_cli("ship --pr")?;
    Ok(Target {
        repository,
        gh,
        base,
    })
}

pub(super) fn open_or_update(
    target: &Target,
    branch: &str,
    title: &str,
    body: &str,
    deadline: Instant,
) -> Result<(u64, String, &'static str), crate::Error> {
    let list_args = [
        "pr",
        "list",
        "-R",
        &target.repository,
        "--base",
        &target.base,
        "--head",
        branch,
        "--state",
        "open",
        "--json",
        OPEN_FIELDS,
        "-L",
        OPEN_LIMIT,
    ];
    let listed = github::call(
        &target.gh,
        &list_args,
        deadline.min(Instant::now() + github::CALL_LIMIT),
    )?;
    let open: Vec<OpenPull> = serde_json::from_slice(&listed).map_err(|e| {
        format!("gh pr list gave an answer that is not a list of pull requests: {e}")
    })?;
    if let Some(existing) = open
        .into_iter()
        .find(|pr| pr.matches_target(&target.repository, branch, &target.base))
    {
        let number_text = existing.number.to_string();
        let edit_args = [
            "pr",
            "edit",
            &number_text,
            "-R",
            &target.repository,
            "--title",
            title,
            "--body",
            body,
        ];
        github::call(
            &target.gh,
            &edit_args,
            deadline.min(Instant::now() + github::CALL_LIMIT),
        )?;
        return Ok((existing.number, sanitize(&existing.url), "updated"));
    }
    let create_args = [
        "pr",
        "create",
        "-R",
        &target.repository,
        "--head",
        branch,
        "--base",
        &target.base,
        "--title",
        title,
        "--body",
        body,
    ];
    let created = github::call(
        &target.gh,
        &create_args,
        deadline.min(Instant::now() + github::CALL_LIMIT),
    )?;
    let (number, url) = parse_created_url(&String::from_utf8_lossy(&created))?;
    Ok((number, url, "created"))
}

pub(super) fn serialize<S>(
    pr: &Option<(u64, String, &'static str)>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    #[derive(serde::Serialize)]
    struct Wire<'a> {
        number: u64,
        url: &'a str,
        action: &'static str,
    }
    match pr {
        Some((number, url, action)) => serializer.serialize_some(&Wire {
            number: *number,
            url,
            action,
        }),
        None => serializer.serialize_none(),
    }
}

fn sanitize(text: &str) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_URL)
        .collect();
    line.trim().to_owned()
}

fn parse_created_url(raw: &str) -> Result<(u64, String), crate::Error> {
    let line = raw
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let url = sanitize(line);
    let number = url
        .trim_end_matches('/')
        .rsplit_once("/pull/")
        .and_then(|(_, rest)| rest.parse::<u64>().ok())
        .ok_or_else(|| {
            format!("gh pr create gave an answer that is not a pull request URL: {url}")
        })?;
    Ok((number, url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_pull_matching_requires_same_repository_and_refs() {
        let same = OpenPull {
            number: 19,
            url: "https://github.com/acme/shop/pull/19".into(),
            head_ref_name: "feat".into(),
            base_ref_name: "main".into(),
            is_cross_repository: false,
            head_repository: Some(HeadRepository {
                name: Some("shop".into()),
                name_with_owner: Some("Acme/Shop".into()),
            }),
            head_repository_owner: Some(HeadRepositoryOwner {
                login: "Acme".into(),
            }),
        };
        assert!(same.matches_target("acme/shop", "feat", "main"));
        assert!(!same.matches_target("acme/shop", "other", "main"));
        assert!(!same.matches_target("acme/shop", "feat", "release"));

        let fallback = OpenPull {
            head_repository: Some(HeadRepository {
                name: Some("shop".into()),
                name_with_owner: None,
            }),
            ..same
        };
        assert!(fallback.matches_target("acme/shop", "feat", "main"));

        let fork = OpenPull {
            is_cross_repository: true,
            ..fallback
        };
        assert!(!fork.matches_target("acme/shop", "feat", "main"));

        let missing_repo = OpenPull {
            is_cross_repository: false,
            head_repository: None,
            head_repository_owner: None,
            ..fork
        };
        assert!(!missing_repo.matches_target("acme/shop", "feat", "main"));
    }

    #[test]
    fn push_instead_of_picks_longest_matching_prefix() {
        let rules = b"url.https://github.com/short/.pushinsteadof\nhttps://github.com/\0url.https://github.com/fork/.pushinsteadof\nhttps://github.com/acme/\0";
        assert_eq!(
            rewrite_push_instead_of("https://github.com/acme/shop.git", rules).as_deref(),
            Some("https://github.com/fork/shop.git")
        );
        assert_eq!(
            rewrite_push_instead_of("https://gitlab.com/acme/shop.git", rules),
            None
        );
    }
}
