use super::BUDGET;
use crate::integrate;
use langspan_core::{CheckResult, Command, Outcome};
use std::{path::Path, time::Instant};

const GATE_RECORD: &str = "land-gate";

/// Whether `gate` passes on exactly `commit`: the record for its tree when
/// one passed or failed (#1178), else a run in a temporary checkout, recorded.
pub(super) fn gate_passes(
    state_dir: &Path,
    root: &Path,
    workspace_id: &str,
    (commit, tree, inputs): (&str, &str, Vec<String>),
    gate: &super::super::Check,
    log: &Path,
) -> Result<bool, crate::Error> {
    let read = Command::LandingReadiness {
        workspace_id: workspace_id.to_owned(),
        name: GATE_RECORD.into(),
        tree_oid: tree.to_owned(),
    };
    let Outcome::Readiness { check, .. } =
        super::super::ask(state_dir, "read".into(), read)?.outcome
    else {
        return Err("unexpected reply to landing readiness".into());
    };
    let base = inputs.first().ok_or("merge-back has no policy base")?;
    let gate = super::gate::at_base(root, base, gate)?;
    let policy = super::super::checkout::policy_tree(root, base)?;
    let command = format!(
        "{} # policy-tree {policy}",
        super::super::command_line(&gate.argv)
    );
    match check
        .filter(|c| c.command == command)
        .map(|check| check.result)
    {
        Some(CheckResult::Passed {}) => return Ok(true),
        Some(CheckResult::Failed { exit_code }) => {
            use std::io::Write;
            let mut file = crate::fs::local::private_file(log, true).map_err(|e| e.to_string())?;
            writeln!(
                file,
                "langspan: the gate already failed (exit {exit_code}) on exactly tree {tree}; it is not run again on it"
            )?;
            return Ok(false);
        }
        _ => {}
    }
    let limit = std::time::Duration::from_secs(gate.timeout_s);
    let file = crate::fs::local::private_file(log, true)
        .and_then(|file| Ok(file.set_len(0).map(|()| file)?))
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let (ran, _) = integrate::with_checkout(root, commit, Instant::now() + BUDGET, |dir| {
        super::super::checkout::run_policy(dir, base, &gate.argv, limit, &file, &[])
    })?;
    let result = match ran {
        integrate::Ran::Exited(0) => CheckResult::Passed {},
        integrate::Ran::Exited(exit_code) => CheckResult::Failed { exit_code },
        integrate::Ran::Unfinished => CheckResult::Inconclusive {},
    };
    let passed = result == CheckResult::Passed {};
    let record = Command::RecordCheck {
        workspace_id: workspace_id.to_owned(),
        name: GATE_RECORD.into(),
        command,
        tree_oid: tree.to_owned(),
        head_oid: Some(commit.to_owned()),
        inputs,
        result,
        duration_ms: started.elapsed().as_millis().try_into().unwrap_or(u64::MAX),
        report: None,
        tests: None,
        rerun: None,
        writes_before: None,
        command_id: None,
        symbol_findings: None,
    };
    super::super::ask(
        state_dir,
        super::super::fresh_id("promote", "merge-back-gate", &[tree]),
        record,
    )?;
    Ok(passed)
}
