use super::{Check, Line, Merged, call, record_line, repair::Context, snapshot_branch};
use crate::git::oid::Oid;
use crate::{
    Error,
    checks::{integrate, landing::line},
    ipc::client,
};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Checks {
    head_ref_oid: String,
    status_check_rollup: Vec<Check>,
}

fn passed(repository: &str, required: &BTreeSet<String>, checks: &[Check]) -> bool {
    if !super::admission::required_passed(required, checks) {
        return false;
    }
    let prefix = format!("https://github.com/{repository}/actions/runs/").to_ascii_lowercase();
    required.iter().all(|name| {
        let matching: Vec<_> = checks
            .iter()
            .filter(|c| c.name.as_ref().or(c.context.as_ref()) == Some(name))
            .collect();
        if matching.len() == 1 {
            return true;
        }
        let mut runs = BTreeSet::new();
        let mut jobs = BTreeSet::new();
        matching.iter().all(|check| {
            check
                .details_url
                .as_deref()
                .filter(|url| url.to_ascii_lowercase().starts_with(&prefix))
                .and_then(super::diagnostic::parse_actions_job)
                .is_some_and(|(run, job)| runs.insert(run) && jobs.insert(job))
        })
    })
}

pub(super) fn green_merge<'a>(
    ctx: &Context<'_>,
    tip: &str,
    failed: Option<&str>,
    merged: &'a [Merged],
    job: Option<&str>,
) -> Result<Option<&'a Merged>, Error> {
    let hub = &ctx.hub;
    let mut candidates = Vec::new();
    for pr in merged {
        let head = &pr.head_ref_oid;
        let Some(commit) = pr.merge_commit.as_ref() else {
            continue;
        };
        if !pr.is_cross_repository
            && pr.number.is_some()
            && pr.merged_at.is_some()
            && pr.base_ref_name.as_deref() == Some(hub.into)
            && pr
                .head_repository
                .as_ref()
                .is_some_and(|h| h.name_with_owner.eq_ignore_ascii_case(hub.repo))
            && (pr.head_ref_name == hub.onto || pr.head_ref_name == snapshot_branch(head))
            && Oid::is_valid(head)
            && Oid::is_valid(&commit.oid)
        {
            candidates.push(pr);
        }
    }
    candidates.sort_by(|a, b| b.merged_at.cmp(&a.merged_at));
    let deadline = super::deadline::fresh_budget();
    let ancestor =
        |a: &str, b: &str| integrate::is_ancestor(ctx.root, a, b, deadline).unwrap_or(false);
    let Some(pr) = candidates.iter().copied().find(|pr| {
        let head = &pr.head_ref_oid;
        failed.is_none_or(|red| red != head && ancestor(red, head))
            && ancestor(head, tip)
            && pr
                .merge_commit
                .as_ref()
                .is_some_and(|c| ancestor(&c.oid, ctx.main))
    }) else {
        return Ok(None);
    };
    if candidates
        .iter()
        .filter(|other| other.head_ref_oid == pr.head_ref_oid)
        .count()
        != 1
    {
        return Ok(None);
    }
    let number = pr.number.ok_or("missing promotion number")?;
    let number_text = number.to_string();
    let args = [
        "pr",
        "view",
        &number_text,
        "-R",
        hub.repo,
        "--json",
        "headRefOid,statusCheckRollup",
    ];
    let raw = super::deadline::step(
        &format!("reading pull request #{number}"),
        super::deadline::call_limit(),
        |deadline| call(hub.gh, &args, deadline),
    )?;
    let checks: Checks = serde_json::from_slice(&raw)?;
    let Some(mut required) = super::required_checks_for_reconciliation(
        hub.gh,
        hub.repo,
        hub.into,
        std::time::Instant::now() + super::deadline::call_limit(),
    ) else {
        return Ok(None);
    };
    required.extend(job.map(str::to_owned));
    let accepted = checks.head_ref_oid == pr.head_ref_oid
        && passed(hub.repo, &required, &checks.status_check_rollup);
    hub.merged_checks(
        &pr.head_ref_oid,
        number,
        &checks.status_check_rollup,
        &required,
        accepted,
    );
    Ok((accepted && current(ctx, tip)?).then_some(pr))
}

pub(super) fn current(ctx: &Context<'_>, tip: &str) -> Result<bool, Error> {
    let remote = &ctx.config.remote;
    super::deadline::step(
        &format!(
            "checking {} and {} after promotion",
            ctx.hub.onto, ctx.hub.into
        ),
        super::deadline::budget(),
        |deadline| {
            Ok(
                integrate::remote_tip(ctx.root, remote, ctx.hub.onto, deadline)? == tip
                    && integrate::remote_tip(ctx.root, remote, ctx.hub.into, deadline)? == ctx.main,
            )
        },
    )
}

pub(super) fn merged_verdict(
    ctx: &Context<'_>,
    tip: &str,
    merged: &[Merged],
) -> Result<Option<Line>, Error> {
    let held = || {
        let (state, _) = client::status_from(ctx.state_dir, &["checks"])?;
        line::red(&state, ctx.root, tip, super::deadline::fresh_budget())
    };
    let red = held()?;
    let Some(pr) = green_merge(ctx, tip, red.as_deref(), merged, None)? else {
        return Ok(None);
    };
    if held()? != red {
        return Ok(None);
    }
    Ok(Some(record_line(
        ctx.state_dir,
        ctx.root,
        &pr.head_ref_oid,
        false,
        super::deadline::fresh_budget(),
    )))
}

#[cfg(test)]
#[path = "../../../tests/properties/landing_reconcile.rs"]
mod landing_properties;
