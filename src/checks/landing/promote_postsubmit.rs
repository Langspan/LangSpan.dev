use super::{call, shown};
use crate::Error;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

#[derive(Clone, Copy)]
pub(super) struct Github<'a> {
    pub checkpoint: Option<&'a crate::checks::landing::follow::recovery::Checkpoint<'a>>,
    pub gh: &'a Path,
    pub repo: &'a str,
    pub onto: &'a str,
    pub into: &'a str,
    pub evidence: &'a RefCell<Vec<Observation>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(in crate::checks::landing) struct Observation {
    pub candidate: String,
    pub accepted: bool,
    predicate: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(flatten)]
    observed: BTreeMap<&'static str, Value>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct HostedProof {
    pub run_id: u64,
    pub job_id: u64,
    repository: String,
    workflow: String,
    #[serde(default)]
    sha: String,
    #[serde(default)]
    conclusion: String,
    platform: String,
    steps: Vec<String>,
}

impl Github<'_> {
    pub(super) fn inventory(
        &self,
        checkpoint: &crate::checks::landing::follow::recovery::Checkpoint<'_>,
        deadline: Instant,
    ) -> Result<(), Error> {
        let start = checkpoint.watch_since();
        #[derive(Deserialize)]
        struct Attempt {
            id: u64,
            run_attempt: u64,
        }
        #[derive(Deserialize)]
        struct Page {
            total_count: usize,
            workflow_runs: Vec<Attempt>,
        }
        let path = format!(
            "repos/{}/actions/runs?created=%3E%3D{start}&per_page=100",
            self.repo
        );
        let pages: Vec<Page> = self.json(&["api", &path, "--paginate", "--slurp"], deadline)?;
        let total = pages
            .first()
            .ok_or("missing hosted run inventory")?
            .total_count;
        let mut ids = BTreeSet::new();
        let mut attempts = BTreeSet::new();
        for page in pages {
            if page.total_count != total {
                return Err("hosted run inventory changed while reading".into());
            }
            for run in page.workflow_runs {
                if run.id == 0 || run.run_attempt == 0 || !ids.insert(run.id) {
                    return Err("ambiguous hosted run inventory".into());
                }
                for attempt in 1..=run.run_attempt {
                    attempts.insert((run.id, attempt));
                }
            }
        }
        if ids.len() != total {
            return Err("incomplete hosted run inventory".into());
        }
        checkpoint.reconcile_inventory(attempts)
    }

    pub(super) fn accepted_tip(&self, head: &str) -> bool {
        let observations = self.evidence.borrow();
        let mut matching = observations
            .iter()
            .filter(|r| r.candidate == head && r.observed.contains_key("expected_workflow"))
            .peekable();
        matching.peek().is_some() && matching.all(|r| r.accepted)
    }

    pub(super) fn merged_checks(
        &self,
        head: &str,
        number: u64,
        checks: &[super::Check],
        required: &BTreeSet<String>,
        accepted: bool,
    ) {
        let jobs=checks.iter().filter_map(|check| {
            let name=check.name.as_ref().or(check.context.as_ref())?;
            if !required.contains(name) {return None}
            let ids=check.details_url.as_deref().and_then(super::diagnostic::parse_actions_job);
            Some(json!({"name":name,"run_id":ids.as_ref().map(|p| &p.0),"job_id":ids.as_ref().map(|p| &p.1),"conclusion":check.conclusion.as_ref().or(check.state.as_ref())}))
        }).collect::<Vec<_>>();
        self.evidence.borrow_mut().push(Observation {
            candidate: head.to_owned(),
            accepted,
            predicate: "merged promotion head and all required checks match".into(),
            reason: (!accepted).then(|| {
                format!(
                    "PR #{number} must have distinct passing results for {required:?} at {head}"
                )
            }),
            observed: BTreeMap::from([("promotion", json!(number)), ("jobs", json!(jobs))]),
        });
    }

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
                if let Some(checkpoint) = self.checkpoint {
                    checkpoint.reserve("disarm")?;
                }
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
            return Err(
                format!("waiting for trunk-red issue {} to close", shown(&issue.url)).into(),
            );
        }
        Ok(())
    }

    fn push_run(
        &self,
        workflow: &str,
        head: &str,
        deadline: Instant,
        observed: &mut BTreeMap<&'static str, Value>,
    ) -> Result<Run, Error> {
        let path = format!(
            "actions/workflows/{workflow}/runs?event=push&branch={}&head_sha={head}&per_page=2",
            self.onto
        );
        let answer: RunList = self.api(&path, deadline)?;
        let mut runs = answer.workflow_runs.into_iter();
        let Some(run) = runs.next() else {
            return Err(format!("expected one full push run on {head}").into());
        };
        observed.extend([
            ("run_id", json!(run.id)),
            ("sha", json!(run.head_sha)),
            ("workflow", json!(run.path)),
            ("conclusion", json!(run.conclusion)),
            ("status", json!(run.status)),
            ("attempt", json!(run.run_attempt)),
            ("event", json!(run.event)),
            ("branch", json!(run.head_branch)),
            ("repository", json!(run.head_repository.full_name)),
            ("count", json!(answer.total_count)),
        ]);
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
        if let Some(checkpoint) = self.checkpoint {
            checkpoint.observed(run.id, run.run_attempt as u64)?;
        }
        Ok(run)
    }

    pub(super) fn failed(
        &self,
        workflow: &str,
        head: &str,
        deadline: Instant,
    ) -> Result<bool, Error> {
        let run = self.push_run(workflow, head, deadline, &mut BTreeMap::new())?;
        Ok(run.status == "completed" && run.conclusion.as_deref() == Some("failure"))
    }

    pub(super) fn run(
        &self,
        workflow: &str,
        head: &str,
        jobs: &BTreeSet<String>,
        deadline: Instant,
        definition: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.observe(
            workflow,
            head,
            "trusted verifier and all declared jobs pass",
            |observed| {
                self.passing_jobs(workflow, head, jobs, deadline, observed)?;
                definition()
            },
        )
    }

    fn observe<T>(
        &self,
        workflow: &str,
        head: &str,
        predicate: &str,
        check: impl FnOnce(&mut BTreeMap<&'static str, Value>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut observed = BTreeMap::from([("expected_workflow", json!(workflow))]);
        let result = check(&mut observed);
        let observed = Observation {
            candidate: head.to_owned(),
            accepted: result.is_ok(),
            predicate: predicate.to_owned(),
            reason: result.as_ref().err().map(ToString::to_string),
            observed,
        };
        let mut evidence = self.evidence.borrow_mut();
        if !evidence.contains(&observed) {
            evidence.push(observed);
        }
        result
    }

    fn passing_jobs(
        &self,
        workflow: &str,
        head: &str,
        jobs: &BTreeSet<String>,
        deadline: Instant,
        observed: &mut BTreeMap<&'static str, Value>,
    ) -> Result<Vec<Job>, Error> {
        let run = self.push_run(workflow, head, deadline, observed)?;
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
        observed.insert("jobs",json!(list.iter().filter(|job| jobs.contains(&job.name)).map(|job| json!({
            "job_id":job.id,"name":job.name,"sha":job.head_sha,"run_id":job.run_id,"conclusion":job.conclusion
        })).collect::<Vec<_>>()));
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

    #[allow(clippy::too_many_arguments)]
    pub(super) fn repair(
        &self,
        head: &str,
        name: &str,
        platform: &str,
        failed_head: &str,
        failed_url: &str,
        deadline: Instant,
        definition: impl FnOnce() -> Result<(), Error>,
    ) -> Result<HostedProof, Error> {
        let workflow = "check.yml";
        self.observe(
            workflow,
            head,
            "trusted verifier and original failed workload passes on replacement",
            |observed| {
                let job = self
                    .passing_jobs(
                        workflow,
                        head,
                        &BTreeSet::from([name.to_owned()]),
                        deadline,
                        observed,
                    )?
                    .pop()
                    .ok_or("missing repair job")?;
                definition()?;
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
                    if prior.status == "completed" && prior.conclusion.as_deref() == Some("failure")
                    {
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
                    return Err(
                        format!("the original {name} job has no failed workload step").into(),
                    );
                }
                Ok(HostedProof {
                    run_id: job.run_id,
                    job_id,
                    repository: self.repo.to_owned(),
                    workflow: workflow.to_owned(),
                    sha: job.head_sha,
                    conclusion: job.conclusion.ok_or("missing passing conclusion")?,
                    platform: platform.to_owned(),
                    steps,
                })
            },
        )
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    const GH: &str = r#"#!/bin/sh
case "$2" in *"&branch=main&"*) exec cat "$(dirname "$0")/main.json" ;; esac
exec cat "$(dirname "$0")/all.json"
"#;

    fn run(id: u64, branch: &str) -> Value {
        json!({"id": id, "repository": {"full_name": "acme/shop"},
               "head_repository": {"full_name": "acme/shop"}, "event": "push",
               "path": ".github/workflows/check.yml", "head_branch": branch,
               "head_sha": "a".repeat(40), "status": "completed",
               "conclusion": "success", "run_attempt": 1})
    }

    fn answer(runs: &[Value]) -> String {
        json!({"total_count": runs.len(), "workflow_runs": runs}).to_string()
    }

    fn push_run(name: &str, main: &[Value], all: &[Value]) -> Result<Run, Error> {
        let dir = std::env::temp_dir().join(format!("ls-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gh = dir.join("gh");
        std::fs::write(&gh, GH).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("main.json"), answer(main)).unwrap();
        std::fs::write(dir.join("all.json"), answer(all)).unwrap();
        let evidence = RefCell::new(Vec::new());
        let hub = Github {
            checkpoint: None,
            gh: &gh,
            repo: "acme/shop",
            onto: "main",
            into: "release",
            evidence: &evidence,
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        let result = hub.push_run("check.yml", &"a".repeat(40), deadline, &mut BTreeMap::new());
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn a_landed_commit_counts_only_the_onto_push_run() {
        let main = [run(42, "main")];
        let all = [run(41, "land/feature"), run(42, "main")];
        let found = push_run("landrun-one", &main, &all);
        assert_eq!(found.map(|run| run.id).ok(), Some(42));
    }

    #[test]
    fn two_onto_push_runs_for_one_sha_stay_ambiguous() {
        let runs = [run(42, "main"), run(43, "main")];
        let found = push_run("landrun-two", &runs, &runs);
        assert!(found.is_err());
    }
}
