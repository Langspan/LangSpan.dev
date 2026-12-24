use super::{checkout, consent, disk, gate_log};
use crate::{
    Error,
    checks::integrate::{Ran, with_checkout},
    git::landing_policy::Policy,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub enum Verdict {
    NotDeclared,
    NotAgreed,
    Passed(PathBuf),
    Failed(PathBuf),
    Unfinished(PathBuf),
}

pub fn agrees(state_dir: &Path, root: &Path, commit: &str) -> bool {
    let policy = Policy::find(root, commit, Instant::now() + Duration::from_secs(60));
    matches!(policy, Ok(Some(policy)) if consent::agrees(state_dir, root, &policy))
}

pub fn run(
    state_dir: &Path,
    root: &Path,
    (base, commit, tree): (&str, &str, &str),
) -> Result<Verdict, Error> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let Some(config) = Policy::find(root, base, deadline)? else {
        return Ok(Verdict::NotDeclared);
    };
    if !consent::agrees(state_dir, root, &config) {
        return Ok(Verdict::NotAgreed);
    }
    disk::has_room(state_dir)?;
    let log = gate_log::start(state_dir, tree)?;
    let file = crate::fs::local::private_file(&log, true)?;
    let limit = Duration::from_secs(config.timeout_s);
    let ran = with_checkout(root, commit, deadline, |dir| {
        checkout::run_policy(dir, (&config, base, base), &config.gate, limit, &file, &[])
    })?;
    Ok(match ran {
        Ran::Exited(0) => Verdict::Passed(log),
        Ran::Exited(_) => Verdict::Failed(log),
        Ran::Unfinished => Verdict::Unfinished(log),
    })
}
