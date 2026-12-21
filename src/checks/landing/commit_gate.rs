//! The repository's declared gate (`.langspan/land.json`, ADR 0054), run on
//! one commit before `commit --shared` moves the branch to it.

use super::{checkout, gate, gate_log, retention};
use crate::checks::integrate;
use crate::git::landing_policy::CONFIG_PATH;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// How the gate ended on the commit, with its log.
pub enum Verdict {
    /// `base` has no `.langspan/land.json`: no gate is declared.
    NotDeclared,
    Passed(PathBuf),
    Failed(PathBuf),
    /// It ran out of time, or could not be waited for.
    Unfinished(PathBuf),
}

/// Run the gate `base` declares on `commit` (whose tree is `tree`), in a
/// temporary checkout of it, with the policy taken from `base` so a commit
/// can't change its own gate. `LANGSPAN_GATE_CHECKOUT` names the checkout at
/// `root`, so a gate can copy a build or import cache from it. The gate's
/// base (`LANGSPAN_GATE_BASE`, and the policy) is the one `land` would use
/// when `landing_inputs` finds it, so a gate that checks the commits from
/// its base checks every unlanded one; otherwise it is `base`. The pass is
/// recorded against the base the gate ran with.
pub fn run(
    state_dir: &Path,
    root: &Path,
    workspace_id: &str,
    (base, commit, tree): (&str, &str, &str),
) -> Result<Verdict, crate::Error> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let spec = format!("{base}:{CONFIG_PATH}");
    let declared = crate::git::run_with_env(root, &["cat-file", "-e", &spec], &[], deadline, 64)
        .is_ok_and(|(status, _)| status.success());
    if !declared {
        return Ok(Verdict::NotDeclared);
    }
    let config = gate::read(root, base, deadline)?;
    retention::check_floor(state_dir, None)?;
    let (_, log) = gate_log::start(&gate_log::latest(state_dir, workspace_id), tree)?;
    let file = crate::fs::local::private_file(&log, true)?;
    let limit = Duration::from_secs(config.timeout_s);
    let inputs = landing_inputs(root, base, commit, &config.gate)
        .unwrap_or_else(|| vec![base.to_owned(), commit.to_owned()]);
    let (ran, duration_ms) = integrate::with_checkout(root, commit, deadline, |dir| {
        checkout::run_policy(
            dir,
            &inputs[0],
            &config.gate,
            limit,
            &file,
            &[("LANGSPAN_GATE_CHECKOUT", root)],
        )
    })?;
    if ran == integrate::Ran::Exited(0) {
        record_pass(
            state_dir,
            root,
            workspace_id,
            (inputs, commit, tree),
            &config.gate,
            duration_ms,
        )?;
    }
    Ok(match ran {
        integrate::Ran::Exited(0) => Verdict::Passed(log),
        integrate::Ran::Exited(_) => Verdict::Failed(log),
        integrate::Ran::Unfinished => Verdict::Unfinished(log),
    })
}

/// The inputs `land` would gate `commit` with (issue #1883): the fetched
/// tip of the integration branch `base` names, then the commits from it to
/// `commit`, oldest first. `None`, so the gate runs and its pass is
/// recorded against `base`, when the tip can't be fetched, isn't an ancestor of `base`, or would
/// run a gate policy other than `base`'s.
fn landing_inputs(root: &Path, base: &str, commit: &str, gate: &[String]) -> Option<Vec<String>> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let local = gate::read(root, base, deadline).ok()?;
    let tip = integrate::remote_tip(root, &local.remote, &local.onto, deadline).ok()?;
    if tip == base
        || !integrate::is_ancestor(root, &tip, base, deadline).ok()?
        || !checkout::same_policy(root, (&tip, base), gate, deadline).ok()?
    {
        return None;
    }
    let range = format!("{tip}..{commit}");
    let listed = crate::git::output(root, &["rev-list", "--reverse", &range], deadline, 1 << 20);
    let listed = String::from_utf8(listed.ok()?).ok()?;
    Some(
        std::iter::once(tip)
            .chain(listed.lines().map(str::to_owned))
            .collect(),
    )
}

/// Record the gate's pass on `tree` as `land` records its own (issue
/// #1883): under the name `land-gate`, the command with the policy tree of
/// the base the gate ran with, `inputs[0]`, and `inputs` as its inputs. A
/// `land` whose combined result is exactly this tree on this base then
/// reuses it instead of running the gate again.
fn record_pass(
    state_dir: &Path,
    root: &Path,
    workspace_id: &str,
    (inputs, commit, tree): (Vec<String>, &str, &str),
    gate: &[String],
    duration_ms: u64,
) -> Result<(), crate::Error> {
    use langspan_core::{CheckResult, Command, Outcome};
    let command = format!(
        "{} # policy-tree {}",
        super::command_line(gate),
        checkout::policy_tree(root, &inputs[0])?
    );
    let reply = super::ask(
        state_dir,
        super::fresh_id("commit-shared", "gate", &[tree]),
        Command::RecordCheck {
            workspace_id: workspace_id.to_owned(),
            name: "land-gate".into(),
            command,
            tree_oid: tree.to_owned(),
            head_oid: Some(commit.to_owned()),
            inputs,
            result: CheckResult::Passed {},
            duration_ms,
            report: None,
            tests: None,
            rerun: None,
            writes_before: None,
            command_id: None,
            symbol_findings: None,
        },
    )?;
    match reply.outcome {
        Outcome::CheckRecorded { .. } => Ok(()),
        _ => Err("unexpected reply to recording the gate's pass".into()),
    }
}
