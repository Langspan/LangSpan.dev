//! A promotion can finish on GitHub between local runs. Clear a stopped
//! line only for a verified merge of the integration branch's current tip.

use super::{Check, Line, MERGED_READ, Promotion, call, not_passed, record_line, snapshot_branch};
use crate::{Error, client, integrate, landing::line};
use serde::Deserialize;
use std::{collections::BTreeSet, path::Path, time::Instant};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergedPull {
    number: u64,
    merged_at: Option<String>,
    head_ref_oid: String,
    head_ref_name: String,
    base_ref_name: String,
    is_cross_repository: bool,
    head_repository: Option<HeadRepository>,
    merge_commit: Option<Commit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadRepository {
    name_with_owner: String,
}

#[derive(Deserialize)]
struct Commit {
    oid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Checks {
    head_ref_oid: String,
    status_check_rollup: Vec<Check>,
}

impl MergedPull {
    fn matches(&self, promotion: &Promotion, repository: &str) -> bool {
        self.merged_at.is_some()
            && self.head_ref_oid == promotion.head
            && self.base_ref_name == promotion.into
            && !self.is_cross_repository
            && self
                .head_repository
                .as_ref()
                .is_some_and(|head| head.name_with_owner.eq_ignore_ascii_case(repository))
            && (self.head_ref_name == promotion.onto
                || self.head_ref_name == snapshot_branch(&promotion.head))
    }
}

/// The rollup has check names but no issuing app identity. Leave app-bound
/// or malformed rules undecided, and require one passing result per name.
fn passed(required: &BTreeSet<String>, checks: &[Check]) -> bool {
    required.iter().all(|name| {
        let mut found = checks
            .iter()
            .filter(|check| check.name.as_ref().or(check.context.as_ref()) == Some(name));
        let Some(check) = found.next() else {
            return false;
        };
        let complete = match (
            check.state.as_deref(),
            check.status.as_deref(),
            check.conclusion.as_deref(),
        ) {
            (Some(_), None, None) => check.context.is_some() && check.name.is_none(),
            (None, Some("COMPLETED"), Some(_)) => check.name.is_some() && check.context.is_none(),
            _ => false,
        };
        found.next().is_none() && complete && not_passed(std::slice::from_ref(check)).0.is_empty()
    })
}

pub(super) fn merged_verdict(
    state_dir: &Path,
    root: &Path,
    remote: &str,
    gh: &Path,
    repository: &str,
    promotion: &Promotion,
    deadline: Instant,
) -> Result<Option<Line>, Error> {
    let held = || -> Result<Option<String>, Error> {
        let (state, _) = client::status_from(state_dir, &["checks"])?;
        line::red(&state, root, &promotion.head, deadline)
    };
    let Some(red) = held()? else { return Ok(None) };
    if red == promotion.head {
        return Ok(None);
    }
    let fields = "number,mergedAt,headRefOid,headRefName,baseRefName,isCrossRepository,headRepository,mergeCommit";
    let args = [
        "pr",
        "list",
        "-R",
        repository,
        "--base",
        &promotion.into,
        "--state",
        "merged",
        "-L",
        MERGED_READ,
        "--json",
        fields,
    ];
    let pulls: Vec<MergedPull> = serde_json::from_slice(&call(gh, &args, deadline)?)?;
    let mut matching = pulls.iter().filter(|pr| pr.matches(promotion, repository));
    let Some(pr) = matching.next() else {
        return Ok(None);
    };
    let Some(commit) = &pr.merge_commit else {
        return Ok(None);
    };
    let main = integrate::remote_tip(root, remote, &promotion.into, deadline)?;
    if matching.next().is_some()
        || commit.oid.len() != 40
        || !commit.oid.bytes().all(|b| b.is_ascii_hexdigit())
        || !integrate::is_ancestor(root, &commit.oid, &main, deadline)?
    {
        return Ok(None);
    }
    let args = [
        "pr",
        "view",
        &pr.number.to_string(),
        "-R",
        repository,
        "--json",
        "headRefOid,statusCheckRollup",
    ];
    let checks: Checks = serde_json::from_slice(&call(gh, &args, deadline)?)?;
    let Some(required) =
        super::required_checks_for_reconciliation(gh, repository, &promotion.into, deadline)
    else {
        return Ok(None);
    };
    if checks.head_ref_oid != promotion.head
        || !passed(&required, &checks.status_check_rollup)
        || integrate::remote_tip(root, remote, &promotion.onto, deadline)? != promotion.head
        || held()?.as_deref() != Some(red.as_str())
    {
        return Ok(None);
    }
    Ok(Some(record_line(
        state_dir,
        root,
        &promotion.head,
        false,
        deadline,
    )))
}
