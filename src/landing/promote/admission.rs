use super::{BUDGET, postsubmit::Github};
use crate::{Error, fs::local, git, integrate, landing::checkout};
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

pub(in crate::landing) fn enrolled(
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

pub(super) fn prepare<'a>(
    state: &'a Path,
    root: &'a Path,
    config: &'a super::gate::Config,
    (gh, repo, into): (&'a Path, &'a str, &'a str),
    dry_run: bool,
) -> Result<(Option<Admission<'a>>, Option<super::MergedBack>), Error> {
    if dry_run {
        return Ok((None, None));
    }
    let remote = &config.remote;
    let onto = &config.onto;
    let guard = Admission {
        state,
        root,
        remote,
        hub: Github {
            gh,
            repo,
            onto,
            into,
        },
    };
    let guard = guard.enabled()?.then_some(guard);
    if let Some(a) = &guard {
        a.begin()?;
    }
    let sync = super::merge_back(state, root, remote, onto, into, (gh, repo), guard.as_ref());
    Ok((guard, sync))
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

pub(super) fn unchanged_repair_workload(
    root: &Path,
    failed: &str,
    head: &str,
    deadline: Instant,
) -> Result<(), Error> {
    let workflow = ".github/workflows/check.yml";
    if enrolled(root, failed, deadline)? {
        let policy = Policy::read(root, failed, deadline)?;
        return unchanged_hosted_policy(
            root,
            failed,
            head,
            workflow,
            &policy.hosted_policy,
            deadline,
        );
    }
    unchanged_hosted_policy(root, failed, head, workflow, &[], deadline)?;
    let source = git::output(
        root,
        &["show", &format!("{failed}:{workflow}")],
        deadline,
        1 << 20,
    )?;
    let references: BTreeSet<_> = std::str::from_utf8(&source)?
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| line.split(|c: char| !(c.is_alphanumeric() || "/_.-".contains(c))))
        .filter(|word| !word.is_empty())
        .collect();
    let diff = git::output(
        root,
        &[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            failed,
            head,
            "--",
        ],
        deadline,
        4 << 20,
    )?;
    for changed in std::str::from_utf8(&diff)?.split_terminator('\0') {
        if references.contains(changed)
            || Path::new(changed)
                .ancestors()
                .filter_map(|p| p.to_str())
                .filter(|p| !p.is_empty())
                .any(|p| references.contains(format!("./{p}").as_str()))
        {
            return Err(
                format!("the hosted workflow input {changed} changed since {failed}").into(),
            );
        }
    }
    Ok(())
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
    let mut args = vec!["--literal-pathspecs", "diff", "--quiet", base, head, "--"];
    args.extend(paths);
    let (status, _) = git::run_with_env(root, &args, &[], deadline, 4096)?;
    if !status.success() {
        return Err(format!(
            "the hosted workflow on {head} differs from the full verifier policy at {base}"
        )
        .into());
    }
    Ok(())
}

impl Policy {
    fn read(root: &Path, base: &str, deadline: Instant) -> Result<Policy, Error> {
        let bytes = git::output(
            root,
            &["show", &format!("{base}:{POLICY}")],
            deadline,
            65536,
        )?;
        let policy: Policy = serde_json::from_slice(&bytes)?;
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

    pub(super) fn begin(&self) -> Result<(), Error> {
        let disabled = self.hub.disarm(Instant::now() + BUDGET).map_err(|e| {
            Held(format!(
                "could not read or disarm outstanding auto-merge: {e}"
            ))
        })?;
        if !disabled.is_empty() {
            eprintln!(
                "disabled auto-merge on {disabled:?}: promotion requires current full proof and trunk state"
            );
        }
        self.guard(None, None, false)
    }

    pub(super) fn enabled(&self) -> Result<bool, Error> {
        let deadline = Instant::now() + BUDGET;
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
        let workflow = format!(".github/workflows/{}", policy.workflow);
        unchanged_hosted_policy(
            self.root,
            base,
            head,
            &workflow,
            &policy.hosted_policy,
            deadline,
        )?;
        self.hub.run(&policy.workflow, head, &policy.jobs, deadline)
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
            if serde_json::from_slice::<Value>(&record)? != identity {
                return Err(
                    "full verification record does not match this candidate and policy".into(),
                );
            }
            return Ok(());
        }
        let target = std::fs::canonicalize(&dir)?.join("cargo-target.noindex");
        local::private_directory(&target)?;
        let log_path = dir.join(format!("{key}.log"));
        let log = local::private_file(&log_path, true)?;
        log.set_len(0)?;
        let pass = integrate::with_checkout(self.root, head, Instant::now() + BUDGET, |dir| {
            if integrate::working_tree(dir, Instant::now() + BUDGET)?.1 != tree {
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
                && integrate::working_tree(dir, Instant::now() + BUDGET)?.1 == tree)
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
        let deadline = Instant::now() + BUDGET;
        let (tip, current_main) = self.refs(deadline)?;
        self.hub.line(deadline)?;
        let candidate = head.unwrap_or(&tip);
        if main.is_some_and(|m| m != current_main)
            || !integrate::is_ancestor(self.root, candidate, &tip, deadline)?
        {
            return Err("promotion parents moved".into());
        }
        let parent = format!("{candidate}^1");
        let policy_base = if git::output(
            self.root,
            &["ls-tree", &parent, "--", POLICY],
            deadline,
            4096,
        )?
        .is_empty()
        {
            current_main.clone()
        } else {
            parent
        };
        let policy = Policy::read(self.root, &policy_base, deadline)?;
        self.hosted_proof(&policy, &policy_base, &tip, deadline)?;
        if full {
            if !integrate::is_ancestor(self.root, &current_main, candidate, deadline)? {
                return Err("the snapshot must include the current default branch".into());
            }
            if candidate != tip {
                self.hosted_proof(&policy, &policy_base, candidate, deadline)?;
            }
            self.local_proof(&policy, candidate, &current_main, &policy_base)?;
            if self.refs(Instant::now() + BUDGET)? != (tip.clone(), current_main) {
                return Err("promotion parents changed during full verification".into());
            }
            let deadline = Instant::now() + BUDGET;
            self.hub.line(deadline)?;
            self.hub
                .run(&policy.workflow, &tip, &policy.jobs, deadline)?;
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
        let detail = match self.hub.disarm(Instant::now() + BUDGET) {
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

    pub(super) fn await_server(&self, green: bool) -> Held {
        if !green {
            return Held("required checks have no complete positive result".into());
        }
        Held(format!(
            "full verification passed; {} needs a server-side merge condition that orders a trunk-red report against an in-flight merge",
            self.hub.into
        ))
    }
}
