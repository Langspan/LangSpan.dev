use super::{checkout, disk, gate_log};
use crate::{
    Error,
    checks::integrate::{Ran, with_checkout},
    git::{self, landing_policy::Policy},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub enum Verdict {
    NotDeclared,
    Passed(PathBuf),
    Failed(PathBuf),
    Unfinished(PathBuf),
}

pub fn run(
    state_dir: &Path,
    root: &Path,
    (base, commit, tree): (&str, &str, &str),
) -> Result<Verdict, Error> {
    let deadline = Instant::now() + Duration::from_secs(60);
    if !git::landing_policy::declared(root, base, deadline) {
        return Ok(Verdict::NotDeclared);
    }
    let config = Policy::read(root, base, deadline)?;
    disk::has_room(state_dir)?;
    let log = gate_log::start(state_dir, tree)?;
    let file = crate::fs::local::private_file(&log, true)?;
    let limit = Duration::from_secs(config.timeout_s);
    let env = [("LANGSPAN_GATE_CHECKOUT", root)];
    let ran = with_checkout(root, commit, deadline, |dir| {
        checkout::run_policy(dir, base, &config.gate, limit, &file, &env)
    })?;
    Ok(match ran {
        Ran::Exited(0) => Verdict::Passed(log),
        Ran::Exited(_) => Verdict::Failed(log),
        Ran::Unfinished => Verdict::Unfinished(log),
    })
}
