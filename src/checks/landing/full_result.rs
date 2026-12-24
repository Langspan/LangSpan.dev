use super::{Target, ask, checkout, command_id};
use crate::{Error, git};
use langspan_core::{CheckResult, Command, Outcome};
use serde::Deserialize;
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

const FULL_CHECK: &str = "full-gate";
const POLICY: &str = ".langspan/promotion.json";

#[derive(Deserialize)]
struct Verifier {
    full: Vec<String>,
    platform: String,
}

struct Evidence {
    verdict: &'static str,
    id: String,
}

/// Whether `revision`'s history ever held the full-check policy.
fn enrolled(root: &Path, revision: &str, deadline: Instant) -> Result<bool, Error> {
    let last = git::output(
        root,
        &["rev-list", "-1", revision, "--", POLICY],
        deadline,
        128,
    )?;
    Ok(!last.is_empty())
}

pub(super) fn diagnose(
    state: &Path,
    root: &Path,
    target: &Target,
    base: &str,
    mut log: &std::fs::File,
) -> Result<bool, Error> {
    let start = Instant::now();
    let deadline = start + Duration::from_secs(5);
    if !enrolled(root, base, deadline)? {
        return Ok(false);
    }
    let tree = checkout::policy_tree(root, base)?;
    let policy = git::output(
        root,
        &["show", &format!("{base}:{POLICY}")],
        deadline,
        65536,
    )?;
    let verifier: Verifier = serde_json::from_slice(&policy)?;
    let Outcome::Checks { checks } = ask(
        state,
        "read".into(),
        Command::CheckStatus {
            workspace_id: target.workspace_id.clone(),
            tree_oid: Some(tree.clone()),
        },
    )?
    .outcome
    else {
        return Err("unexpected reply to reading the base's full check".into());
    };
    let identity = format!("{} {} ", verifier.platform, command_id(&verifier.full));
    let record = checks.into_iter().map(|view| view.record).find(|r| {
        r.tree_oid == tree
            && r.name == FULL_CHECK
            && r.command.starts_with(&identity)
            && r.inputs.is_empty()
            && verifier.platform == std::env::consts::OS
            && !crate::text::redact::contains_secret(&verifier.full.join(" "))
    });
    let check = record.map(|record| {
        let verdict = match record.result {
            CheckResult::Passed {} => "passed",
            CheckResult::Failed { .. } => "failed",
            CheckResult::Inconclusive {} => "was inconclusive",
        };
        Evidence {
            verdict,
            id: record.check_id,
        }
    });
    if let Some(record) = check {
        writeln!(
            log,
            "langspan: full check on the base tree {} ({tree}, check {}, lookup {} ms).",
            record.verdict,
            record.id,
            start.elapsed().as_millis()
        )?;
    } else {
        writeln!(
            log,
            "langspan: no applicable full check on base tree {tree}."
        )?;
    }
    writeln!(
        log,
        "langspan: a selected test outside quarantine failed. The landing is refused."
    )?;
    Ok(true)
}
