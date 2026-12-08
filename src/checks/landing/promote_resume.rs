use super::{postsubmit::Github, *};
use crate::checks::landing::follow::recovery::Checkpoint;
use serde_json::Value;

pub(super) fn reconcile(
    state: &Path,
    root: &Path,
    remote: &str,
    hub: Github<'_>,
    checkpoint: &Checkpoint<'_>,
    snapshot: bool,
    deadline: Instant,
) -> Result<Option<Merged>, crate::Error> {
    if let Some(head) = checkpoint.unconfirmed_pr_head() {
        let branch = if snapshot {
            snapshot_branch(&head)
        } else {
            hub.onto.to_owned()
        };
        let rows: Vec<Open> = list_pulls(
            hub.gh,
            hub.repo,
            hub.into,
            "all",
            Some(&branch),
            OPEN_FIELDS,
            deadline,
        )?;
        if let Some(row) = rows.into_iter().next() {
            if row.head_ref_name != branch
                || row.head_ref_oid != head
                || row.is_cross_repository != Some(false)
            {
                return Err(
                    "unconfirmed promotion PR no longer matches the recorded snapshot".into(),
                );
            }
            checkpoint.candidate(root, &head, Some(&row.url))?;
        }
    }
    let Some(previous) = checkpoint.replay() else {
        return Ok(None);
    };
    let tip = integrate::remote_tip(root, remote, hub.onto, deadline)?;
    let base = integrate::remote_tip(root, remote, hub.into, deadline)?;
    let red = stopped_line(state, root, &tip, deadline)?;
    let mut confirmed_tip = false;
    let mut merged = None;
    if let Some((url, expected)) = previous {
        let (repository, number) = url
            .rsplit_once("/pull/")
            .ok_or("invalid journal pull request URL")?;
        if !repository.eq_ignore_ascii_case(&format!("https://github.com/{}", hub.repo)) {
            return Err("journal pull request belongs to another repository".into());
        }
        let number = number.parse::<u64>()?;
        let pr = queue::read_pull(hub, number, deadline)?;
        if pr.base_ref_name != hub.into || pr.head_ref_oid != expected || pr.is_cross_repository {
            return Err("journal pull request no longer matches the remote snapshot".into());
        }
        match pr.state.as_str() {
            "OPEN" if pr.base_ref_oid == base => {
                pr.queued()?;
                let revision = pr
                    .commits
                    .pointer("/nodes/0/commit")
                    .ok_or("missing pull request checks")?;
                if revision.get("oid").and_then(Value::as_str) != Some(&expected)
                    || revision.get("statusCheckRollup").is_none()
                {
                    return Err("missing check rollup for the journaled head".into());
                }
                checkpoint.expect_open(number, pr.head_ref_name);
                confirmed_tip = expected == tip
                    && revision
                        .pointer("/statusCheckRollup/state")
                        .and_then(Value::as_str)
                        == Some("SUCCESS");
            }
            "MERGED" => {
                let commit = pr.merge_commit.ok_or("missing merged commit")?;
                if !integrate::is_ancestor(root, &commit.oid, &base, deadline)? {
                    return Err("merged pull request has not reached the destination ref".into());
                }
                confirmed_tip = expected == tip;
                merged = Some(Merged {
                    number: Some(number),
                    base_ref_name: Some(pr.base_ref_name),
                    head_repository: Some(HeadRepository {
                        name_with_owner: hub.repo.to_owned(),
                    }),
                    head_ref_name: pr.head_ref_name,
                    is_cross_repository: false,
                    head_ref_oid: expected,
                    merged_at: pr.merged_at,
                    merge_commit: Some(commit),
                });
            }
            _ => return Err("promotion PR closed or its destination moved during recovery".into()),
        }
    }
    if red.as_deref() == Some(&tip) && !confirmed_tip {
        return Err(format!(
            "waiting for passing checks or a repair of the coordinator's failed head {tip}"
        )
        .into());
    }
    Ok(merged)
}
