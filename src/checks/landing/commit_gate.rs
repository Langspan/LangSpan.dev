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
/// `root`, so a gate can copy a build or import cache from it.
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
    let (ran, _) = integrate::with_checkout(root, commit, deadline, |dir| {
        checkout::run_policy(
            dir,
            base,
            &config.gate,
            limit,
            &file,
            &[("LANGSPAN_GATE_CHECKOUT", root)],
        )
    })?;
    Ok(match ran {
        integrate::Ran::Exited(0) => Verdict::Passed(log),
        integrate::Ran::Exited(_) => Verdict::Failed(log),
        integrate::Ran::Unfinished => Verdict::Unfinished(log),
    })
}
