use crate::{git, git::github};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const MAX_URL: usize = 256;

pub(super) struct Target {
    repository: String,
    gh: PathBuf,
    base: String,
}

#[derive(Debug, Deserialize)]
struct OpenPull {
    number: u64,
    url: String,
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
    let url_key = format!("remote.{remote}.url");
    let url = git::output(root, &["config", "--get", &url_key], deadline, 4096).unwrap_or_default();
    let repository =
        github::require_repository(remote, &String::from_utf8_lossy(&url), "ship --pr")?;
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
        "number,url",
        "-L",
        "1",
    ];
    let listed = github::call(
        &target.gh,
        &list_args,
        deadline.min(Instant::now() + github::CALL_LIMIT),
    )?;
    let open: Vec<OpenPull> = serde_json::from_slice(&listed).map_err(|e| {
        format!("gh pr list gave an answer that is not a list of pull requests: {e}")
    })?;
    if let Some(existing) = open.into_iter().next() {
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
