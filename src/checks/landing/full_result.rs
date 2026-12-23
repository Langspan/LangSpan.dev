use super::{Target, ask, checkout, command_id};
use crate::git::oid::Oid;
use crate::{Error, git};
use langspan_core::{CheckResult, Command, Outcome};
use serde::Deserialize;
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant, UNIX_EPOCH},
};

const FULL_CHECK: &str = "full-gate";
const POLICY: &str = ".langspan/promotion.json";

#[derive(Deserialize)]
struct Verifier {
    full: Vec<String>,
    platform: String,
}

struct Evidence {
    at_ms: u128,
    verdict: &'static str,
    id: String,
}

#[derive(Deserialize)]
struct SavedProof {
    version: u32,
    repository: String,
    head: String,
    base: String,
    tree: String,
    policy: String,
    platform: String,
    command: Vec<String>,
    result: String,
}

impl Verifier {
    fn saved_proof(
        &self,
        state: &Path,
        root: &Path,
        target: &Target,
        tree: &str,
        deadline: Instant,
    ) -> Result<Option<Evidence>, Error> {
        let dir = state.join("promotion-proof");
        if !dir.try_exists()? || self.platform != std::env::consts::OS {
            return Ok(None);
        }
        crate::fs::local::check_private_directory(&dir)?;
        let url = git::output(
            root,
            &["config", "--get", &format!("remote.{}.url", target.remote)],
            deadline,
            4096,
        )?;
        let Some(repo) = git::github::repository(std::str::from_utf8(&url)?.trim()) else {
            return Ok(None);
        };
        let mut latest = None;
        for entry in dir.read_dir()? {
            if Instant::now() >= deadline {
                return Err("reading the saved full checks timed out".into());
            }
            let entry = entry?;
            let id = entry.file_name();
            let id = id.to_string_lossy();
            let Some(digest) = id.strip_prefix("lsh1-full-") else {
                continue;
            };
            if digest.len() != 32 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let path = entry.path();
            let Some(bytes) = crate::fs::local::read_private(&path, 65536)? else {
                continue;
            };
            let Ok(proof) = serde_json::from_slice::<SavedProof>(&bytes) else {
                continue;
            };
            if proof.version != 1
                || proof.tree != tree
                || proof.repository != repo
                || proof.platform != self.platform
                || proof.command != self.full
                || proof.result != "passed"
            {
                continue;
            }
            let key =
                |base: &str| crate::ids::wire_id("full", &[&repo, &proof.head, &proof.base, base]);
            let parent = format!("{}^1", proof.head);
            let Some(policy) = [proof.base.as_str(), &parent]
                .into_iter()
                .find(|base| key(base) == id)
            else {
                continue;
            };
            if !Oid::is_valid(&proof.base)
                || !Oid::is_valid(&proof.head)
                || checkout::policy_tree(root, policy).ok().as_ref() != Some(&proof.policy)
            {
                continue;
            }
            let at_ms = entry
                .metadata()?
                .modified()?
                .duration_since(UNIX_EPOCH)?
                .as_millis();
            if latest
                .as_ref()
                .is_none_or(|old: &Evidence| old.at_ms < at_ms)
            {
                latest = Some(Evidence {
                    at_ms,
                    verdict: "passed",
                    id: id.into_owned(),
                });
            }
        }
        Ok(latest)
    }
}

/// Whether `revision`'s history ever held the full-check policy.
pub(super) fn enrolled(root: &Path, revision: &str, deadline: Instant) -> Result<bool, Error> {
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
            at_ms: record.recorded_ms.into(),
            verdict,
            id: record.check_id,
        }
    });
    let proof = verifier.saved_proof(state, root, target, &tree, deadline)?;
    if let Some(record) = proof.into_iter().chain(check).max_by_key(|r| r.at_ms) {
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
