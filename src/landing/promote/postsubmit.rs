use super::{call, shown};
use crate::Error;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::BTreeSet, path::Path, time::Instant};

#[derive(Clone, Copy)]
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
    repository: Repository,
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
    id: Option<u64>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    steps: Vec<Step>,
    name: String,
    run_id: u64,
    head_sha: String,
    status: String,
    conclusion: Option<String>,
}

#[derive(Deserialize)]
struct Step {
    name: String,
    status: String,
    conclusion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct HostedProof {
    pub run_id: u64,
    pub job_id: u64,
    repository: String,
    workflow: String,
    platform: String,
    steps: Vec<String>,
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
            || run.id == 0
            || !run.repository.full_name.eq_ignore_ascii_case(self.repo)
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
                "expected a unique {workflow} push from {} on {head}",
                self.repo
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
        self.passing_jobs(workflow, head, jobs, deadline).map(drop)
    }

    fn passing_jobs(
        &self,
        workflow: &str,
        head: &str,
        jobs: &BTreeSet<String>,
        deadline: Instant,
    ) -> Result<Vec<Job>, Error> {
        let run = self.push_run(workflow, head, deadline)?;
        if run.status != "completed"
            || run.conclusion.as_deref() != Some("success")
            || run.run_attempt != 1
        {
            return Err(format!(
                "full postsubmit on {head} has no completed first-attempt pass (status {}, conclusion {:?})",
                run.status, run.conclusion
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
                    format!("expected one passing {name} on {head} from run {id}; got {} ({:?}) on {} from run {}", job.status, job.conclusion, job.head_sha, job.run_id).into(),
                );
            }
        }
        Ok(list
            .into_iter()
            .filter(|job| jobs.contains(&job.name))
            .collect())
    }

    pub(super) fn repair(
        &self,
        head: &str,
        name: &str,
        platform: &str,
        failed_head: &str,
        failed_url: &str,
        deadline: Instant,
    ) -> Result<HostedProof, Error> {
        let workflow = "check.yml";
        let job = self
            .passing_jobs(workflow, head, &BTreeSet::from([name.to_owned()]), deadline)?
            .pop()
            .ok_or("missing repair job")?;
        let job_id = job
            .id
            .filter(|id| *id > 0)
            .ok_or("missing hosted job identity")?;
        if !job.labels.iter().any(|label| {
            let label = label.split('-').next().unwrap_or(label);
            let os = if label.eq_ignore_ascii_case("ubuntu") {
                "linux"
            } else {
                label
            };
            os.eq_ignore_ascii_case(platform)
        }) {
            return Err(format!("{name} lacks a {platform} runner label").into());
        }
        let (run, id) = super::diagnostic::parse_actions_job(failed_url)
            .ok_or("missing failed job identity")?;
        let failed: Job = self.api(&format!("actions/jobs/{id}"), deadline)?;
        if failed.id != Some(id.parse()?)
            || failed.run_id != run.parse::<u64>()?
            || failed.head_sha != failed_head
            || failed.name != name
            || failed.status != "completed"
            || failed.conclusion.as_deref() != Some("failure")
        {
            return Err("failed job does not match the original promotion failure".into());
        }
        let mut steps = Vec::new();
        for prior in failed.steps {
            if prior.status == "completed" && prior.conclusion.as_deref() == Some("failure") {
                steps.push(prior.name.clone());
            }
            if steps.is_empty() && prior.conclusion.as_deref() == Some("skipped") {
                continue;
            }
            let mut matching = job.steps.iter().filter(|step| step.name == prior.name);
            if !matching.next().is_some_and(|step| {
                step.status == "completed" && step.conclusion.as_deref() == Some("success")
            }) || matching.next().is_some()
            {
                return Err(format!(
                    "{name} lacks a completed pass for step {} on {head}",
                    shown(&prior.name)
                )
                .into());
            }
        }
        if steps.is_empty() {
            return Err(format!("the original {name} job has no failed workload step").into());
        }
        Ok(HostedProof {
            run_id: job.run_id,
            job_id,
            repository: self.repo.to_owned(),
            workflow: workflow.to_owned(),
            platform: platform.to_owned(),
            steps,
        })
    }
}
