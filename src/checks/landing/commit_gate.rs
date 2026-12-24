use super::{checkout, disk, gate_log};
use crate::{
    Error,
    checks::integrate::{Ran, with_checkout},
    git::landing_policy::Policy,
    ownership::own_folder::agreed_check,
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

pub fn run(
    state_dir: &Path,
    root: &Path,
    (base, commit, tree): (&str, &str, &str),
) -> Result<Verdict, Error> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let Some(config) = Policy::find(root, base, deadline)? else {
        return Ok(Verdict::NotDeclared);
    };
    if agreed_check(state_dir, root).as_ref() != Some(&config.gate) {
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
