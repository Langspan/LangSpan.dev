use super::deadline;
use crate::checks::{integrate, landing::gate_log};
use langspan_core::{CheckResult, Command, Outcome};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};

const GATE_RECORD: &str = "land-gate";

pub(super) fn failed_log(
    state_dir: &Path,
    root: &Path,
    target: &crate::checks::landing::Target,
    (commit, tree, inputs): (&str, &str, Vec<String>),
    gate: &crate::checks::landing::Check,
) -> Result<Option<PathBuf>, crate::Error> {
    let workspace_id = &target.workspace_id;
    let latest = gate_log::latest(state_dir, workspace_id);
    let read = Command::LandingReadiness {
        workspace_id: workspace_id.clone(),
        name: GATE_RECORD.into(),
        tree_oid: tree.to_owned(),
    };
    let Outcome::Readiness { check, .. } =
        crate::checks::landing::ask(state_dir, "read".into(), read)?.outcome
    else {
        return Err("unexpected reply to landing readiness".into());
    };
    let base = inputs.first().ok_or("merge-back has no policy base")?;
    let gate = super::gate::at_base(root, base, gate)?;
    let policy = crate::checks::landing::checkout::policy_tree(root, base)?;
    let command = format!(
        "{} # policy-tree {policy}",
        crate::checks::landing::command_line(&gate.argv)
    );
    if let Some(check) = check.filter(|c| c.command == command) {
        match check.result {
            CheckResult::Passed {} => return Ok(None),
            CheckResult::Failed { exit_code } => {
                if let Some(log) =
                    gate_log::path(&latest, &check.check_id).filter(|path| path.is_file())
                {
                    return Ok(Some(log));
                }
                let (_, log) = gate_log::archive(&latest, tree)?;
                let mut file = crate::fs::local::private_file(&log, true)?;
                writeln!(
                    file,
                    "The gate already failed on tree {tree} (exit {exit_code}). The original run log is unavailable."
                )?;
                return Ok(Some(log));
            }
            CheckResult::Inconclusive {} => {}
        }
    }
    let (id, log) = gate_log::start(&latest, tree)?;
    let limit = std::time::Duration::from_secs(gate.timeout_s);
    let mut file = crate::fs::local::private_file(&log, true)?;
    let started = Instant::now();
    let (ran, _) = integrate::with_checkout(root, commit, deadline::fresh_budget(), |dir| {
        crate::checks::landing::checkout::run_policy(dir, base, &gate.argv, limit, &file, &[])
    })?;
    let result = match ran {
        integrate::Ran::Exited(0) => CheckResult::Passed {},
        integrate::Ran::Exited(exit_code) => CheckResult::Failed { exit_code },
        integrate::Ran::Unfinished => CheckResult::Inconclusive {},
    };
    let passed = result == CheckResult::Passed {};
    if !passed {
        gate_log::record_failure(&log, &target.onto)?;
        if let CheckResult::Failed { exit_code } = result {
            writeln!(
                file,
                "LangSpan recorded that the gate already failed on tree {tree} (exit {exit_code}). A retry reuses this result."
            )?;
        }
    }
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
    crate::checks::landing::ask(state_dir, id, record)?;
    Ok((!passed).then_some(log))
}
