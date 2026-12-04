use super::{BUDGET, Promoted, admission::Admission, admission::Held, call};
use crate::Error;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use std::time::Instant;

const ENQUEUE: &str = "mutation($pr:ID!,$head:GitObjectID!){enqueuePullRequest(input:{pullRequestId:$pr,expectedHeadOid:$head}){mergeQueueEntry{id pullRequest{id headRefOid}}}}";
const PULL: &str = "query($owner:String!,$repo:String!,$n:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$n){id baseRefName baseRefOid headRefOid isCrossRepository state mergeQueueEntry{id}}}}";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    id: String,
    state: String,
    base_ref_name: String,
    base_ref_oid: String,
    head_ref_oid: String,
    is_cross_repository: bool,
    merge_queue_entry: Value,
}

fn queue_rule(rule: &Value) -> bool {
    rule.get("type").and_then(Value::as_str) == Some("merge_queue")
        && rule
            .pointer("/parameters/merge_method")
            .and_then(Value::as_str)
            == Some("MERGE")
        && rule
            .pointer("/parameters/grouping_strategy")
            .and_then(Value::as_str)
            == Some("ALLGREEN")
        && rule
            .pointer("/parameters/max_entries_to_build")
            .and_then(Value::as_u64)
            == Some(1)
        && rule
            .pointer("/parameters/max_entries_to_merge")
            .and_then(Value::as_u64)
            == Some(1)
}

fn qualified(rules: &Value) -> bool {
    let Some(rules) = rules.as_array() else {
        return false;
    };
    let checks: Vec<_> = rules
        .iter()
        .filter(|r| r.get("type").and_then(Value::as_str) == Some("required_status_checks"))
        .filter_map(|r| {
            r.pointer("/parameters/required_status_checks")
                .and_then(Value::as_array)
        })
        .flatten()
        .collect();
    rules.iter().any(queue_rule)
        && ["Content", "Linux", "Workflows"].iter().all(|&name| {
            checks
                .iter()
                .any(|c| c.get("context").and_then(Value::as_str) == Some(name))
        })
        && checks.iter().any(|c| {
            c.get("context").and_then(Value::as_str) == Some("Trunk hold")
                && c.get("integration_id").and_then(Value::as_u64) == Some(15368)
        })
}

impl Admission<'_> {
    fn enqueue(&self, number: u64, main: &str, head: &str) -> Result<(), Error> {
        let hub = &self.hub;
        let deadline = Instant::now() + BUDGET;
        let api = |path: &str| -> Result<Value, Error> {
            Ok(serde_json::from_slice(&call(
                hub.gh,
                &["api", &format!("repos/{}/{path}", hub.repo)],
                deadline,
            )?)?)
        };
        let rules = api(&format!("rules/branches/{}", hub.into))?;
        if !qualified(&rules)
            || api("actions/variables/LANGSPAN_QUEUE_BRANCH")?
                .get("value")
                .and_then(Value::as_str)
                != Some(hub.into)
        {
            return Err("qualified server-side merge condition is absent".into());
        }
        let (owner, repo) = hub.repo.split_once('/').ok_or("unreadable repository")?;
        let answer: Value = serde_json::from_slice(&call(
            hub.gh,
            &[
                "api",
                "graphql",
                "-f",
                &format!("query={PULL}"),
                "-f",
                &format!("owner={owner}"),
                "-f",
                &format!("repo={repo}"),
                "-F",
                &format!("n={number}"),
            ],
            deadline,
        )?)?;
        let pr: Pull = serde_json::from_value(
            answer
                .pointer("/data/repository/pullRequest")
                .cloned()
                .ok_or("missing pull request")?,
        )?;
        let id = pr.id;
        if id.is_empty()
            || pr.state != "OPEN"
            || pr.base_ref_name != hub.into
            || pr.base_ref_oid != main
            || pr.head_ref_oid != head
            || pr.is_cross_repository
        {
            return Err("pull request parents or ownership changed before enqueue".into());
        }
        if !pr.merge_queue_entry.is_null() {
            return if pr
                .merge_queue_entry
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
            {
                Ok(())
            } else {
                Err("unreadable merge queue membership".into())
            };
        }
        self.guard(Some(head), Some(main), true)?;
        let answer: Value = serde_json::from_slice(&call(
            hub.gh,
            &[
                "api",
                "graphql",
                "-f",
                &format!("query={ENQUEUE}"),
                "-f",
                &format!("pr={id}"),
                "-f",
                &format!("head={head}"),
            ],
            Instant::now() + BUDGET,
        )?)?;
        let entry = answer
            .pointer("/data/enqueuePullRequest/mergeQueueEntry")
            .ok_or("missing enqueue acknowledgement")?;
        if entry.pointer("/pullRequest/id").and_then(Value::as_str) != Some(&id)
            || entry
                .pointer("/pullRequest/headRefOid")
                .and_then(Value::as_str)
                != Some(head)
            || entry
                .get("id")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            return Err("GitHub did not acknowledge this snapshot's queue entry".into());
        }
        Ok(())
    }

    pub(super) fn queue(
        &self,
        number: u64,
        main: &str,
        head: &str,
        url: String,
        green: bool,
    ) -> Result<Promoted, Error> {
        if !green {
            return Err(Held("required checks have no complete positive result".into()).into());
        }
        self.enqueue(number, main, head)
            .map_err(|err| Held(err.to_string()))?;
        Ok(Promoted::Queued { url })
    }
}

/// Ask GitHub to squash-merge pull request `number` at `head` only; a
/// snapshot branch is spent once merged and is deleted with it.
pub(super) fn merge_pull(
    gh: &Path,
    repository: &str,
    number: &str,
    head: &str,
    snapshot: bool,
    auto: bool,
    deadline: Instant,
) -> Result<(), crate::Error> {
    let mut args = vec![
        "pr",
        "merge",
        number,
        "-R",
        repository,
        "--squash",
        "--match-head-commit",
        head,
    ];
    if snapshot {
        args.push("--delete-branch");
    }
    if auto {
        args.push("--auto");
    }
    call(gh, &args, deadline).map(drop)
}
