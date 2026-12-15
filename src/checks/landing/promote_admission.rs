use super::{deadline, postsubmit::Github};
use crate::{
    Error,
    checks::{
        integrate,
        landing::{checkout, retention},
    },
    fs::local,
    git,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fmt,
    path::Path,
    time::{Duration, Instant},
};

const POLICY: &str = ".langspan/promotion.json";

#[derive(Debug)]
pub(crate) struct Held(pub String);

impl fmt::Display for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "promotion held: {}", self.0)
    }
}

impl std::error::Error for Held {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    workflow: String,
    jobs: BTreeSet<String>,
    hosted_policy: Vec<String>,
    full: Vec<String>,
    platform: String,
}

pub(super) struct Admission<'a> {
    pub state: &'a Path,
    pub root: &'a Path,
    pub remote: &'a str,
    pub hub: Github<'a>,
}

pub(in crate::checks::landing) fn enrolled(
    root: &Path,
    revision: &str,
    deadline: Instant,
) -> Result<bool, Error> {
    let last = git::output(
        root,
        &["rev-list", "-1", revision, "--", POLICY],
        deadline,
        128,
    )?;
    Ok(!last.is_empty())
}

impl super::Pull<'_> {
    pub(super) fn verify(&self, head: &str) -> Result<(), crate::Error> {
        if let Some(admission) = self.admission {
            admission.guard(Some(head), Some(self.main), true)?;
        }
        Ok(())
    }
}

pub(super) fn required_passed(required: &BTreeSet<String>, checks: &[super::Check]) -> bool {
    !required.is_empty()
        && required.iter().all(|name| {
            let mut matching = checks
                .iter()
                .filter(|c| c.name.as_ref().or(c.context.as_ref()) == Some(name));
            let Some(first) = matching.next() else {
                return false;
            };
            std::iter::once(first).chain(matching).all(|c| {
                match (&c.name, &c.context, &c.status, &c.conclusion, &c.state) {
                    (Some(_), None, Some(status), Some(conclusion), None) => {
                        status == "COMPLETED" && conclusion == "SUCCESS"
                    }
                    (None, Some(_), None, None, Some(state)) => state == "SUCCESS",
                    _ => false,
                }
            })
        })
}

pub(super) fn trusted_repair_definition(
    root: &Path,
    base: &str,
    head: &str,
    deadline: Instant,
) -> Result<(), Error> {
    let workflow = ".github/workflows/check.yml";
    if enrolled(root, base, deadline)? {
        let policy = Policy::read(root, base, deadline)?;
        if policy.workflow != "check.yml" {
            return Err("repair run is outside the trusted workflow".into());
        }
        return policy.definition(root, base, head, deadline);
    }
    unchanged_hosted_policy(root, base, head, workflow, &[], deadline)
}

fn unchanged_hosted_policy(
    root: &Path,
    base: &str,
    head: &str,
    workflow: &str,
    hosted_policy: &[String],
    deadline: Instant,
) -> Result<(), Error> {
    let paths = std::iter::once(workflow).chain(hosted_policy.iter().map(String::as_str));
    let paths: Vec<&str> = paths.collect();
    let mut inventory = vec![
        "--literal-pathspecs",
        "ls-tree",
        "--name-only",
        "-z",
        base,
        "--",
    ];
    inventory.extend(&paths);
    let present = git::output(root, &inventory, deadline, 65536)?;
    if !paths
        .iter()
        .all(|path| present.split(|b| *b == 0).any(|p| p == path.as_bytes()))
    {
        return Err("the trusted hosted policy lacks a declared verifier path".into());
    }
    let mut args = vec![
        "--literal-pathspecs",
        "diff",
        "--name-only",
        base,
        head,
        "--",
    ];
    args.extend(paths);
    let changed = git::output(root, &args, deadline, 65536)?;
    if !changed.is_empty() {
        return Err(format!(
            "the hosted workflow on {head} differs from the full verifier policy at {base}: {}",
            String::from_utf8_lossy(&changed).trim()
        )
        .into());
    }
    Ok(())
}

impl Policy {
    fn definition(
        &self,
        root: &Path,
        base: &str,
        head: &str,
        deadline: Instant,
    ) -> Result<(), Error> {
        let workflow = format!(".github/workflows/{}", self.workflow);
        unchanged_hosted_policy(root, base, head, &workflow, &self.hosted_policy, deadline)?;
        let candidate = Self::read(root, head, deadline)?;
        if candidate.workflow != self.workflow
            || candidate.hosted_policy != self.hosted_policy
            || candidate.jobs != self.jobs
        {
            return Err(format!(
                "declared hosted policy in {POLICY} differs between {head} and trusted {base}"
            )
            .into());
        }
        Ok(())
    }

    fn read(root: &Path, base: &str, deadline: Instant) -> Result<Policy, Error> {
        let bytes = git::output(
            root,
            &["show", &format!("{base}:{POLICY}")],
            deadline,
            65536,
        )?;
        Self::parse(base, &bytes)
    }

    fn parse(base: &str, bytes: &[u8]) -> Result<Policy, Error> {
        let policy: Policy = serde_json::from_slice(bytes).map_err(|e| {
            crate::text::or_newer_at(base, &e, format!("{POLICY} at {base} is not valid: {e}"))
        })?;
        if policy.jobs.is_empty()
            || policy.hosted_policy.is_empty()
            || policy.full.is_empty()
            || policy.workflow.is_empty()
            || !policy
                .workflow
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("invalid full verification policy".into());
        }
        Ok(policy)
    }
}

impl Admission<'_> {
    fn refs(&self, deadline: Instant) -> Result<(String, String), Error> {
        let tip = integrate::remote_tip(self.root, self.remote, self.hub.onto, deadline)?;
        let main = integrate::remote_tip(self.root, self.remote, self.hub.into, deadline)?;
        Ok((tip, main))
    }

    pub(super) fn disarm(&self) -> Result<(), Error> {
        let disabled = self.hub.disarm(deadline::fresh_budget()).map_err(|e| {
            Held(format!(
                "could not read or disarm outstanding auto-merge: {e}"
            ))
        })?;
        if !disabled.is_empty() {
            eprintln!(
                "disabled auto-merge on {disabled:?}: promotion requires current full proof and trunk state"
            );
        }
        Ok(())
    }

    pub(super) fn enabled(&self) -> Result<bool, Error> {
        let deadline = deadline::fresh_budget();
        let local_hint = enrolled(self.root, "HEAD", deadline)?;
        let enabled = (|| -> Result<bool, Error> {
            let (tip, main) = self.refs(deadline)?;
            Ok(local_hint
                || enrolled(self.root, &main, deadline)?
                || enrolled(self.root, &tip, deadline)?)
        })();
        enabled.map_err(|error| if local_hint { self.hold(error) } else { error })
    }

    fn hosted_proof(
        &self,
        policy: &Policy,
        base: &str,
        head: &str,
        deadline: Instant,
    ) -> Result<(), Error> {
        self.hub
            .run(&policy.workflow, head, &policy.jobs, deadline, || {
                policy.definition(self.root, base, head, deadline)
            })
    }

    fn local_proof(
        &self,
        policy: &Policy,
        head: &str,
        main: &str,
        base: &str,
    ) -> Result<(), Error> {
        if policy.platform != std::env::consts::OS {
            return Err(format!("the full verifier requires {}", policy.platform).into());
        }
        let tree = checkout::policy_tree(self.root, head)?;
        let policy_tree = checkout::policy_tree(self.root, base)?;
        let identity = serde_json::json!({"version":1, "repository":self.hub.repo, "head":head, "base":main,
            "tree":tree, "policy":policy_tree, "platform":policy.platform, "command":policy.full,"result":"passed"});
        let bytes = serde_json::to_vec(&identity)?;
        let key = crate::ids::wire_id("full", &[self.hub.repo, head, main, base]);
        let dir = self.state.join("promotion-proof");
        local::private_directory(&dir)?;
        let lock = local::private_file(&dir.join("lock"), true)?;
        lock.try_lock()
            .map_err(|_| "another full verification holds the verifier")?;
        if let Some(record) = local::read_private(&dir.join(&key), 65536)? {
            return saved(&dir.join(&key), &record, &identity);
        }
        retention::check_floor(self.state, Some(&lock))?;
        let cap = retention::limit("LANGSPAN_PROOF_TARGET_CAP_BYTES", 40_000_000_000)?;
        let target = proof_target(&dir, cap)?;
        let log_path = dir.join(format!("{key}.log"));
        let log = local::private_file(&log_path, true)?;
        log.set_len(0)?;
        let pass = integrate::with_checkout(self.root, head, deadline::fresh_budget(), |dir| {
            if integrate::working_tree(dir, deadline::fresh_budget())?.1 != tree {
                return Err("the verifier checkout differs from the candidate".into());
            }
            let (ran, _) = checkout::run_policy(
                dir,
                base,
                &policy.full,
                Duration::from_secs(7200),
                &log,
                &[
                    ("CARGO_TARGET_DIR", &target),
                    ("LANGSPAN_GATE_TARGET_DIR", &target),
                ],
            )?;
            Ok(ran == integrate::Ran::Exited(0)
                && integrate::working_tree(dir, deadline::fresh_budget())?.1 == tree)
        })?;
        if !pass {
            return Err(format!(
                "full verification failed on {head}; see {}",
                log_path.display()
            )
            .into());
        }
        local::replace_private(&dir, &key, &bytes)
    }

    fn inspect(&self, head: Option<&str>, main: Option<&str>, full: bool) -> Result<(), Error> {
        let deadline = deadline::fresh_budget();
        let (tip, current_main) = self.refs(deadline)?;
        self.hub.line(deadline)?;
        let candidate = head.unwrap_or(&tip);
        if main.is_some_and(|m| m != current_main)
            || !integrate::is_ancestor(self.root, candidate, &tip, deadline)?
        {
            return Err("promotion parents moved".into());
        }
        let policy_base = if enrolled(self.root, &current_main, deadline)? {
            current_main.clone()
        } else {
            format!("{candidate}^1")
        };
        let policy = Policy::read(self.root, &policy_base, deadline)?;
        if let Some(pushed) = self.hub.checkpoint.and_then(|c| c.pushed_oid())
            && pushed != tip
            && !integrate::is_ancestor(self.root, &pushed, &tip, deadline)?
        {
            return Err(format!(
                "integration tip {tip} does not contain the followed push {pushed}"
            )
            .into());
        }
        self.hosted_proof(&policy, &policy_base, &tip, deadline)?;
        if full {
            if !integrate::is_ancestor(self.root, &current_main, candidate, deadline)? {
                return Err("the snapshot must include the current default branch".into());
            }
            if candidate != tip {
                self.hosted_proof(&policy, &policy_base, candidate, deadline)?;
            }
            let parent = format!("{candidate}^1");
            let local_base = if git::output(
                self.root,
                &["ls-tree", &parent, "--", POLICY],
                deadline,
                4096,
            )?
            .is_empty()
            {
                &current_main
            } else {
                &parent
            };
            let local_policy = Policy::read(self.root, local_base, deadline)?;
            self.local_proof(&local_policy, candidate, &current_main, local_base)?;
            if self.refs(deadline::fresh_budget())? != (tip.clone(), current_main) {
                return Err("promotion parents changed during full verification".into());
            }
            let deadline = deadline::fresh_budget();
            self.hub.line(deadline)?;
            self.hosted_proof(&policy, &policy_base, &tip, deadline)?;
        }
        Ok(())
    }

    pub(super) fn guard(
        &self,
        head: Option<&str>,
        main: Option<&str>,
        full: bool,
    ) -> Result<(), Error> {
        self.inspect(head, main, full).map_err(|e| self.hold(e))
    }

    fn hold(&self, error: Error) -> Error {
        let detail = match self.hub.disarm(deadline::fresh_budget()) {
            Ok(ids) if ids.is_empty() => error.to_string(),
            Ok(ids) => format!("{error}; disabled auto-merge on {ids:?}"),
            Err(problem) => format!("{error}; could not confirm disarm: {problem}"),
        };
        Held(detail).into()
    }

    pub(super) fn should_retire(
        &self,
        open: &super::Open,
        tip: &str,
        main: &str,
        deadline: Instant,
    ) -> Result<bool, Error> {
        if open.head_ref_oid == tip {
            return Ok(false);
        }
        if open.is_cross_repository != Some(false)
            || open.head_ref_name != super::snapshot_branch(&open.head_ref_oid)
        {
            return Err(Held("snapshot ownership or identity is unreadable".into()).into());
        }
        let policy = Policy::read(self.root, &format!("{tip}^1"), deadline)?;
        Ok(
            !integrate::is_ancestor(self.root, main, &open.head_ref_oid, deadline)?
                || self
                    .hub
                    .failed(&policy.workflow, &open.head_ref_oid, deadline)?,
        )
    }
}

fn proof_target(dir: &Path, cap: u64) -> Result<std::path::PathBuf, Error> {
    let target = std::fs::canonicalize(dir)?.join("cargo-target.noindex");
    retention::clean_target(&target, cap)?;
    Ok(target)
}

/// Whether the kept full verification record at `path` is `identity`.
fn saved(path: &Path, record: &[u8], identity: &Value) -> Result<(), Error> {
    let record: Value = serde_json::from_slice(record)?;
    if let (Some(kept), Some(known)) = (record.as_object(), identity.as_object())
        && let Some(unknown) = kept.keys().find(|key| !known.contains_key(*key))
    {
        let shown = path.display();
        return Err(format!("{shown} has `{unknown}`, a key this build doesn't write (a newer LangSpan, or an edited record); upgrade, or move {shown} aside").into());
    }
    if record != *identity {
        return Err("full verification record does not match this candidate and policy".into());
    }
    Ok(())
}

#[cfg(test)]
mod newer_tests {
    use super::*;

    #[test]
    fn oversized_proof_target_is_clean_before_verification() {
        let scratch = crate::checks::rewrite::Scratch::new().unwrap();
        let record = scratch.file("saved-proof", b"evidence").unwrap();
        let dir = record.parent().unwrap();
        let target = proof_target(dir, 64).unwrap();
        std::fs::write(target.join("old"), [42; 64]).unwrap();
        proof_target(dir, 64).unwrap();
        assert!(target.join("old").exists());
        std::fs::write(target.join("extra"), [42]).unwrap();
        let clean = proof_target(dir, 64).unwrap();
        assert_eq!(clean.read_dir().unwrap().count(), 0);
        assert_eq!(std::fs::read(record).unwrap(), b"evidence");
    }

    #[test]
    fn a_policy_with_a_key_this_build_lacks_names_the_file_at_the_revision() {
        let error = Policy::parse(
            "abc123",
            br#"{"workflow":"w.yml","jobs":["j"],"hosted_policy":["h"],"full":["f"],"platform":"macos","from_the_future":1}"#,
        )
        .err()
        .unwrap()
        .to_string();
        assert!(
            error.starts_with(
                ".langspan/promotion.json at abc123 is not valid: unknown field `from_the_future`"
            ) && error.ends_with("; if a newer LangSpan wrote it, upgrade, or change it at abc123"),
            "{error}"
        );
    }

    #[test]
    fn a_proof_record_with_keys_this_build_does_not_write_names_the_record() {
        let path = Path::new("/state/promotion-proof/lsh1-full-0");
        let identity = serde_json::json!({"version": 1, "result": "passed"});
        let newer = br#"{"version": 1, "result": "passed", "from_the_future": 1}"#;
        assert_eq!(
            saved(path, newer, &identity).unwrap_err().to_string(),
            "/state/promotion-proof/lsh1-full-0 has `from_the_future`, a key this build doesn't write (a newer LangSpan, or an edited record); upgrade, or move /state/promotion-proof/lsh1-full-0 aside"
        );
        assert!(saved(path, br#"{"version": 1, "result": "passed"}"#, &identity).is_ok());
        assert_eq!(
            saved(path, br#"{"version": 1, "result": "failed"}"#, &identity)
                .unwrap_err()
                .to_string(),
            "full verification record does not match this candidate and policy"
        );
    }
}
