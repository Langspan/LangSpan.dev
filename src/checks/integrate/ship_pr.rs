use crate::{git, git::github};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const MAX_URL: usize = 256;

pub(super) struct Target {
    host: String,
    repository: String,
    gh: PathBuf,
    base: String,
}

#[derive(Debug, Deserialize)]
struct PullRepo {
    full_name: String,
}

#[derive(Debug, Deserialize)]
struct PullHead {
    #[serde(rename = "ref")]
    ref_name: String,
    #[serde(default)]
    repo: Option<PullRepo>,
}

#[derive(Debug, Deserialize)]
struct PullBase {
    #[serde(rename = "ref")]
    ref_name: String,
}

#[derive(Debug, Deserialize)]
struct OpenPull {
    number: u64,
    html_url: String,
    head: PullHead,
    base: PullBase,
}

impl OpenPull {
    fn matches_target(&self, repository: &str, branch: &str, base: &str) -> bool {
        self.head.ref_name == branch
            && self.base.ref_name == base
            && self
                .head
                .repo
                .as_ref()
                .is_some_and(|repo| repo.full_name.eq_ignore_ascii_case(repository))
    }
}

fn git_remote_urls(root: &Path, args: &[&str], deadline: Instant) -> Vec<String> {
    let raw = git::output(root, args, deadline, 16 * 1024).unwrap_or_default();
    String::from_utf8_lossy(&raw)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn remote_host(url: &str) -> Option<String> {
    let url = url.trim();
    let authority = match url.split_once("://") {
        Some((_, rest)) => rest.split('/').next()?,
        None => url.split_once(':')?.0,
    };
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = host.split(':').next()?.to_ascii_lowercase();
    let valid = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b));
    valid.then_some(host)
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
) -> Result<(String, String), crate::Error> {
    let fetch_urls = git_remote_urls(root, &["remote", "get-url", "--", remote], deadline);
    let fetch_url = fetch_urls.first().map(String::as_str).unwrap_or("");
    let fetch_repo = github::require_repository(remote, fetch_url, "ship --pr")?;
    let host = remote_host(fetch_url)
        .ok_or_else(|| format!("{remote} names no GitHub host; nothing was pushed"))?;
    let push_urls = git_remote_urls(
        root,
        &["remote", "get-url", "--push", "--all", "--", remote],
        deadline,
    );
    if push_urls.len() > 1 {
        return Err(format!(
            "{remote} has multiple push URLs; ship --pr requires one GitHub repository so the pushed branch and pull request match; nothing was pushed"
        )
        .into());
    }
    let push_url = push_urls.first().map(String::as_str).unwrap_or("");
    validate_push_url(remote, &fetch_repo, push_url)?;
    Ok((host, fetch_repo))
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
    let (host, repository) = resolve_repository(root, remote, deadline)?;
    let gh = github::require_cli("ship --pr")?;
    Ok(Target {
        host,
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
    let Some((owner, _)) = target.repository.split_once('/') else {
        return Err(format!("invalid GitHub repository: {}", target.repository).into());
    };
    let endpoint = format!("repos/{}/pulls", target.repository);
    let head_filter = format!("head={owner}:{branch}");
    let base_filter = format!("base={}", target.base);
    let qualified = format!("{}/{}", target.host, target.repository);
    let list_args = [
        "api",
        &endpoint,
        "--hostname",
        &target.host,
        "-X",
        "GET",
        "-f",
        "state=open",
        "-f",
        &head_filter,
        "-f",
        &base_filter,
        "-f",
        "per_page=100",
    ];
    let listed = github::call(
        &target.gh,
        &list_args,
        deadline.min(Instant::now() + github::CALL_LIMIT),
    )?;
    let open: Vec<OpenPull> = serde_json::from_slice(&listed).map_err(|e| {
        format!("gh api {endpoint} gave an answer that is not a list of pull requests: {e}")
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
            &qualified,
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
        return Ok((existing.number, sanitize(&existing.html_url), "updated"));
    }
    let create_args = [
        "pr",
        "create",
        "-R",
        &qualified,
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
    fn remote_host_comes_from_the_remote_url_for_any_host() {
        let cases = [
            ("git@github.com:acme/shop.git", Some("github.com")),
            ("https://github.com/acme/shop.git", Some("github.com")),
            ("ssh://git@github.com/acme/shop.git", Some("github.com")),
            (
                "https://token@GHE.Example.com/acme/shop",
                Some("ghe.example.com"),
            ),
            (
                "ssh://git@ghe.example.com:2222/acme/shop",
                Some("ghe.example.com"),
            ),
            ("git@ghe.example.com:acme/shop.git", Some("ghe.example.com")),
            ("https:///acme/shop", None),
            ("/srv/git/shop.git", None),
        ];
        for (url, host) in cases {
            assert_eq!(remote_host(url).as_deref(), host, "{url}");
        }
    }

    #[test]
    fn open_pull_matching_requires_same_repository_and_refs() {
        let same = OpenPull {
            number: 19,
            html_url: "https://github.com/acme/shop/pull/19".into(),
            head: PullHead {
                ref_name: "feat".into(),
                repo: Some(PullRepo {
                    full_name: "Acme/Shop".into(),
                }),
            },
            base: PullBase {
                ref_name: "main".into(),
            },
        };
        assert!(same.matches_target("acme/shop", "feat", "main"));
        assert!(!same.matches_target("acme/shop", "other", "main"));
        assert!(!same.matches_target("acme/shop", "feat", "release"));

        let fork = OpenPull {
            head: PullHead {
                ref_name: "feat".into(),
                repo: Some(PullRepo {
                    full_name: "other/shop".into(),
                }),
            },
            ..same
        };
        assert!(!fork.matches_target("acme/shop", "feat", "main"));

        let deleted_fork = OpenPull {
            head: PullHead {
                ref_name: "feat".into(),
                repo: None,
            },
            ..fork
        };
        assert!(!deleted_fork.matches_target("acme/shop", "feat", "main"));
    }
}
