use super::{call, shown};
use crate::Error;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, time::Instant};

pub(super) struct Github<'a> {
    pub gh: &'a Path,
    pub repo: &'a str,
    pub onto: &'a str,
    pub into: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    number: u64,
    head_ref_name: String,
    is_cross_repository: bool,
    auto_merge_request: Value,
}

#[derive(Deserialize)]
struct Issue {
    url: String,
}

#[derive(Deserialize)]
struct RunList {
    total_count: usize,
    workflow_runs: Vec<Run>,
}

#[derive(Deserialize)]
struct Repository {
    full_name: String,
}

#[derive(Deserialize)]
struct Run {
    id: u64,
    head_repository: Repository,
    event: String,
    path: String,
    head_branch: String,
    head_sha: String,
    status: String,
    conclusion: Option<String>,
    run_attempt: usize,
}

#[derive(Deserialize)]
struct JobList {
    total_count: usize,
    jobs: Vec<Job>,
}

#[derive(Deserialize)]
struct Job {
    name: String,
    run_id: u64,
    head_sha: String,
    status: String,
    conclusion: Option<String>,
}

impl Github<'_> {
    fn json<T: DeserializeOwned>(&self, args: &[&str], deadline: Instant) -> Result<T, Error> {
        Ok(serde_json::from_slice(&call(self.gh, args, deadline)?)?)
    }

    fn api<T: DeserializeOwned>(&self, path: &str, deadline: Instant) -> Result<T, Error> {
        self.json(&["api", &format!("repos/{}/{path}", self.repo)], deadline)
    }

    pub(super) fn disarm(&self, deadline: Instant) -> Result<Vec<u64>, Error> {
        let pulls: Vec<Pull> = self.json(
            &[
                "pr",
                "list",
                "-R",
                self.repo,
                "--base",
                self.into,
                "--state",
                "open",
                "--json",
                "number,headRefName,isCrossRepository,autoMergeRequest",
                "--limit",
                "1000",
            ],
            deadline,
        )?;
        let mut disabled = Vec::new();
        for pr in &pulls {
            let branch = &pr.head_ref_name;
            if pr.is_cross_repository
                || !(branch == self.onto || branch.starts_with(super::SNAPSHOT))
            {
                continue;
            }
            if !pr.auto_merge_request.is_null() {
                let n = pr.number;
                call(
                    self.gh,
                    &[
                        "pr",
                        "merge",
                        &n.to_string(),
                        "-R",
                        self.repo,
                        "--disable-auto",
                    ],
                    deadline,
                )?;
                disabled.push(n);
            }
        }
        if pulls.len() >= 1000 {
            return Err("the open pull request list may be incomplete".into());
        }
        Ok(disabled)
    }

    pub(super) fn line(&self, deadline: Instant) -> Result<(), Error> {
        let issues: Vec<Issue> = self.json(
            &[
                "issue",
                "list",
                "-R",
                self.repo,
                "--state",
                "open",
                "--label",
                "trunk-red",
                "--limit",
                "1",
                "--json",
                "url",
            ],
            deadline,
        )?;
        if let Some(issue) = issues.first() {
            return Err(format!("trunk-red issue {}", shown(&issue.url)).into());
        }
        Ok(())
    }

    fn push_run(&self, workflow: &str, head: &str, deadline: Instant) -> Result<Run, Error> {
        let path =
            format!("actions/workflows/{workflow}/runs?event=push&head_sha={head}&per_page=2");
        let answer: RunList = self.api(&path, deadline)?;
        let mut runs = answer.workflow_runs.into_iter();
        let Some(run) = runs.next() else {
            return Err(format!("expected one full push run on {head}").into());
        };
        let path = format!(".github/workflows/{workflow}");
        if runs.next().is_some()
            || answer.total_count != 1
            || run.event != "push"
            || run.path != path
            || run.head_branch != self.onto
            || run.head_sha != head
            || !run
                .head_repository
                .full_name
                .eq_ignore_ascii_case(self.repo)
        {
            return Err(format!(
                "full postsubmit on {head} has no completed first-attempt pass ({:?})",
                run.conclusion
            )
            .into());
        }
        Ok(run)
    }

    pub(super) fn failed(
        &self,
        workflow: &str,
        head: &str,
        deadline: Instant,
    ) -> Result<bool, Error> {
        let run = self.push_run(workflow, head, deadline)?;
        Ok(run.status == "completed" && run.conclusion.as_deref() == Some("failure"))
    }

    pub(super) fn run(
        &self,
        workflow: &str,
        head: &str,
        jobs: &BTreeSet<String>,
        deadline: Instant,
    ) -> Result<(), Error> {
        let run = self.push_run(workflow, head, deadline)?;
        if run.status != "completed"
            || run.conclusion.as_deref() != Some("success")
            || run.run_attempt != 1
        {
            return Err(format!(
                "full postsubmit on {head} has no completed first-attempt pass ({:?})",
                run.conclusion
            )
            .into());
        }
        let id = run.id;
        let answer: JobList = self.api(
            &format!("actions/runs/{id}/attempts/1/jobs?per_page=100"),
            deadline,
        )?;
        let list = answer.jobs;
        if jobs.is_empty() || answer.total_count != list.len() {
            return Err("incomplete postsubmit job inventory".into());
        }
        for name in jobs {
            let mut found = list.iter().filter(|j| &j.name == name);
            let job = found
                .next()
                .ok_or_else(|| format!("full postsubmit lacks {name}"))?;
            if found.next().is_some()
                || job.run_id != id
                || job.head_sha != head
                || job.status != "completed"
                || job.conclusion.as_deref() != Some("success")
            {
                return Err(
                    format!("full postsubmit job {name} has no exact pass on {head}").into(),
                );
            }
        }
        Ok(())
    }
}
