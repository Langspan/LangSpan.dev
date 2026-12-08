use super::{Promoted, admission::Admission, admission::Held, call, deadline, postsubmit::Github};
use crate::Error;
use serde::Deserialize;
use serde_json::Value;
use std::time::Instant;

#[derive(Debug)]
pub(in crate::checks::landing) struct UncertainEnqueue(u64);

impl std::fmt::Display for UncertainEnqueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the repository owner must reconcile the prior enqueue for PR {}",
            self.0
        )
    }
}

impl std::error::Error for UncertainEnqueue {}

const ENQUEUE: &str = "mutation($pr:ID!,$head:GitObjectID!){enqueuePullRequest(input:{pullRequestId:$pr,expectedHeadOid:$head}){mergeQueueEntry{id pullRequest{id headRefOid}}}}";
const PULL: &str = "query($owner:String!,$repo:String!,$n:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$n){id baseRefName baseRefOid headRefName headRefOid isCrossRepository state mergedAt mergeCommit{oid} mergeQueueEntry{id} commits(last:1){nodes{commit{oid statusCheckRollup{state}}}}}}}";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Pull {
    id: String,
    pub(super) state: String,
    pub(super) base_ref_name: String,
    pub(super) base_ref_oid: String,
    pub(super) head_ref_oid: String,
    pub(super) head_ref_name: String,
    pub(super) is_cross_repository: bool,
    merge_queue_entry: Value,
    pub(super) merge_commit: Option<super::MergeCommit>,
    pub(super) merged_at: Option<String>,
    pub(super) commits: Value,
}

impl Pull {
    pub(super) fn queued(&self) -> Result<bool, Error> {
        if self.merge_queue_entry.is_null() {
            return Ok(false);
        }
        self.merge_queue_entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|_| true)
            .ok_or_else(|| "unreadable merge queue membership".into())
    }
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

pub(super) fn read_pull(hub: Github<'_>, number: u64, deadline: Instant) -> Result<Pull, Error> {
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
    Ok(serde_json::from_value(
        answer
            .pointer("/data/repository/pullRequest")
            .cloned()
            .ok_or("missing pull request")?,
    )?)
}

fn clear_reservation(hub: Github<'_>, path: &str, intent: &str) -> Result<Vec<u8>, Error> {
    deadline::step(
        "clearing enqueue reservation",
        deadline::call_limit(),
        |deadline| {
            call(
                hub.gh,
                &["api", &format!("{path}/{intent}"), "-X", "DELETE"],
                deadline,
            )
        },
    )
}

impl Admission<'_> {
    fn enqueue(&self, number: u64, main: &str, head: &str) -> Result<(), Error> {
        let hub = &self.hub;
        let deadline = deadline::fresh_budget();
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
        let pr = read_pull(*hub, number, deadline)?;
        let id = &pr.id;
        if id.is_empty()
            || pr.state != "OPEN"
            || pr.base_ref_name != hub.into
            || pr.base_ref_oid != main
            || pr.head_ref_oid != head
            || pr.is_cross_repository
        {
            return Err("pull request parents or ownership changed before enqueue".into());
        }
        let branch = crate::ids::sha256::hex(hub.into.as_bytes());
        let prefix = format!("langspan/queue/{branch}/enqueue/{number}/");
        let (intent, confirmed) = hub
            .checkpoint
            .map(|c| c.enqueue_receipt())
            .unwrap_or_default();
        let path = format!("repos/{}/git/refs", hub.repo);
        let finish = |intent: &str| clear_reservation(*hub, &path, intent);
        if pr.queued()? {
            if let Some(checkpoint) = hub.checkpoint {
                let entry = pr
                    .merge_queue_entry
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("missing queue entry")?;
                if confirmed.as_deref().is_some_and(|id| id != entry) {
                    return Err(UncertainEnqueue(number).into());
                }
                checkpoint.confirm_entry(entry)?;
                if let Some(intent) = intent {
                    let refs: Vec<Value> =
                        serde_json::from_value(api(&format!("git/matching-refs/{prefix}"))?)?;
                    if intent.starts_with(&prefix)
                        && refs.iter().any(|r| {
                            r.get("ref") == Some(&Value::from(format!("refs/{intent}")))
                                && r.pointer("/object/sha").and_then(Value::as_str) == Some(head)
                        })
                    {
                        finish(&intent)?;
                    }
                }
            }
            return Ok(());
        }
        let outstanding: Vec<Value> =
            serde_json::from_value(api(&format!("git/matching-refs/{prefix}"))?)?;
        if intent.is_some() || confirmed.is_some() || !outstanding.is_empty() {
            return Err(UncertainEnqueue(number).into());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let intent = format!("{prefix}{stamp}-{}", std::process::id());
        let reservation: Value = serde_json::from_slice(&call(
            hub.gh,
            &[
                "api",
                &path,
                "-f",
                &format!("ref=refs/{intent}"),
                "-f",
                &format!("sha={head}"),
            ],
            deadline::fresh_budget(),
        )?)?;
        if reservation.get("ref").and_then(Value::as_str) != Some(format!("refs/{intent}").as_str())
            || reservation.pointer("/object/sha").and_then(Value::as_str) != Some(head)
        {
            return Err("enqueue reservation was not confirmed".into());
        }
        if let Err(error) = self.guard(Some(head), Some(main), true) {
            finish(&intent)?;
            return Err(error);
        }
        if let Some(checkpoint) = hub.checkpoint
            && let Err(error) = checkpoint.reserve_enqueue(&intent)
        {
            finish(&intent)?;
            return Err(error);
        }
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
            deadline::fresh_budget(),
        )?)?;
        let entry = answer
            .pointer("/data/enqueuePullRequest/mergeQueueEntry")
            .ok_or("missing enqueue acknowledgement")?;
        if entry.pointer("/pullRequest/id").and_then(Value::as_str) != Some(id.as_str())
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
        if let Some(checkpoint) = hub.checkpoint {
            checkpoint.confirm_entry(
                entry
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or("missing queue entry")?,
            )?;
        }
        finish(&intent)?;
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
        self.enqueue(number, main, head).map_err(|err| {
            if err.is::<UncertainEnqueue>() {
                err
            } else {
                Held(err.to_string()).into()
            }
        })?;
        Ok(Promoted::Queued { url })
    }
}
