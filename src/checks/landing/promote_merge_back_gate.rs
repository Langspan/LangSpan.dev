use super::deadline;
use crate::checks::{integrate, landing::gate_log};
use langspan_core::{CheckResult, Command, Outcome};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

const GATE_RECORD: &str = "land-gate";
const SHELL_COULD_NOT_RUN_A_COMMAND: [i32; 2] = [126, 127];
const STEP_LINE: &str = "land-gate: ";
const STEP_STARTED_AT: &[u8; 20] = b"0000-00-00T00:00:00Z";
const STEP_LIMIT: &str = "(limit ";

enum Gate {
    Passed,
    Failed(PathBuf),
    CouldNotStart { log: PathBuf, tool: Option<String> },
}

pub(super) fn held(
    state_dir: &Path,
    root: &Path,
    target: &crate::checks::landing::Target,
    (commit, main, tree, inputs): (&str, &str, &str, Vec<String>),
    gate: &crate::checks::landing::Check,
) -> Result<Option<super::MergedBack>, crate::Error> {
    Ok(
        match failed_log(state_dir, root, target, (commit, tree, inputs), gate)? {
            Gate::Passed => None,
            Gate::Failed(log) => Some(super::MergedBack::GateFailed {
                commit: commit.to_owned(),
                main: main.to_owned(),
                log: log.display().to_string(),
            }),
            Gate::CouldNotStart { log, tool } => Some(super::MergedBack::NotNow {
                reason: could_not_start(commit, &log, tool),
            }),
        },
    )
}

fn could_not_start(commit: &str, log: &Path, tool: Option<String>) -> String {
    let cause = tool.map_or_else(
        || "it stopped before its first check".to_owned(),
        |tool| format!("`{tool}` is missing"),
    );
    format!(
        "the gate could not start on {commit}: {cause}, so no check ran. LangSpan recorded the run as inconclusive, not as a verdict on the tree, and a retry runs the gate again. Its output is in {}",
        log.display()
    )
}

fn failed_log(
    state_dir: &Path,
    root: &Path,
    target: &crate::checks::landing::Target,
    (commit, tree, inputs): (&str, &str, Vec<String>),
    gate: &crate::checks::landing::Check,
) -> Result<Gate, crate::Error> {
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
            CheckResult::Passed {} => return Ok(Gate::Passed),
            CheckResult::Failed { exit_code } => {
                if let Some(log) =
                    gate_log::path(&latest, &check.check_id).filter(|path| path.is_file())
                {
                    return Ok(Gate::Failed(log));
                }
                let (_, log) = gate_log::archive(&latest, tree)?;
                let mut file = crate::fs::local::private_file(&log, true)?;
                writeln!(
                    file,
                    "The gate already failed on tree {tree} (exit {exit_code}). The original run log is unavailable."
                )?;
                return Ok(Gate::Failed(log));
            }
            CheckResult::Inconclusive {} => {}
        }
    }
    crate::checks::landing::retention::check_floor(state_dir, None)?;
    let (id, log) = gate_log::start(&latest, tree)?;
    let limit = std::time::Duration::from_secs(gate.timeout_s);
    let mut file = crate::fs::local::private_file(&log, true)?;
    let started = Instant::now();
    let (ran, _) = integrate::with_checkout(root, commit, deadline::fresh_budget(), |dir| {
        crate::checks::landing::checkout::run_policy(dir, base, &gate.argv, limit, &file, &[])
    })?;
    let no_check_ran = match ran {
        integrate::Ran::Exited(exit_code) if exit_code != 0 => match steps(&log)? {
            Steps::Started => false,
            Steps::AnnouncedNone => true,
            Steps::Unannounced => SHELL_COULD_NOT_RUN_A_COMMAND.contains(&exit_code),
        },
        _ => false,
    };
    let result = match ran {
        _ if no_check_ran => CheckResult::Inconclusive {},
        integrate::Ran::Exited(0) => CheckResult::Passed {},
        integrate::Ran::Exited(exit_code) => CheckResult::Failed { exit_code },
        integrate::Ran::Unfinished => CheckResult::Inconclusive {},
    };
    let passed = result == CheckResult::Passed {};
    let mut missing = None;
    if !passed {
        gate_log::record_failure(&log, &target.onto)?;
        if let CheckResult::Failed { exit_code } = result {
            writeln!(
                file,
                "LangSpan recorded that the gate already failed on tree {tree} (exit {exit_code}). A retry reuses this result."
            )?;
        }
        if no_check_ran {
            missing = gate_log::failure_lines(&log)?
                .iter()
                .rev()
                .find_map(|line| missing_tool(line));
            writeln!(file, "{}", could_not_start(commit, &log, missing.clone()))?;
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
    Ok(match (passed, no_check_ran) {
        (true, _) => Gate::Passed,
        (false, true) => Gate::CouldNotStart { log, tool: missing },
        (false, false) => Gate::Failed(log),
    })
}

enum Steps {
    Started,
    AnnouncedNone,
    Unannounced,
}

fn steps(log: &Path) -> Result<Steps, crate::Error> {
    let mut reader = BufReader::new(crate::fs::local::private_file(log, false)?);
    let mut seen = Steps::Unannounced;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if (&mut reader).take(8192).read_until(b'\n', &mut bytes)? == 0 {
            return Ok(seen);
        }
        if bytes.last() != Some(&b'\n') {
            reader.skip_until(b'\n')?;
        }
        let line = String::from_utf8_lossy(&bytes);
        if let Some(step) = line.trim_end().strip_prefix(STEP_LINE) {
            if step_started(step) {
                return Ok(Steps::Started);
            }
            seen = Steps::AnnouncedNone;
        }
    }
}

fn step_started(step: &str) -> bool {
    let at = step.as_bytes();
    let timed = at.get(STEP_STARTED_AT.len()) == Some(&b' ')
        && STEP_STARTED_AT.iter().zip(at).all(|(shape, c)| {
            if *shape == b'0' {
                c.is_ascii_digit()
            } else {
                c == shape
            }
        });
    let limited = step.rsplit_once(STEP_LIMIT).is_some_and(|(_, limit)| {
        limit
            .strip_suffix("s)")
            .is_some_and(|s| s.parse::<u64>().is_ok())
    });
    timed || limited
}

fn missing_tool(line: &str) -> Option<String> {
    let tool = if let Some((_, quoted)) = line.split_once("No such file or directory: '") {
        quoted.split_once('\'')?.0
    } else {
        let head = line
            .strip_suffix(": command not found")
            .or_else(|| line.strip_suffix(": not found"))?;
        head.rsplit(": ").next()?
    };
    let plain = !tool.is_empty()
        && tool.len() <= 128
        && tool
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '+'));
    plain.then(|| tool.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_starts_at_a_utc_time_or_with_a_limit() {
        assert!(step_started("2026-12-10T09:00:00Z content check"));
        assert!(step_started("2026-12-10T09:00:00Z cargo check (limit 40s)"));
        assert!(step_started("main-red check (limit 20s)"));
        assert!(!step_started(
            "failed: [Errno 2] No such file or directory: 'cargo'"
        ));
        assert!(!step_started("refused: trunk is red"));
        assert!(!step_started("2026-12-10 content check"));
        assert!(!step_started(
            "tools/gate-checks missing; using the Python checks"
        ));
    }

    const SAMPLE_TIME: &str = "2026-12-10T09:00:00Z";

    fn filled(literal: &str) -> String {
        let literal = literal
            .replace("$(date -u +%Y-%m-%dT%H:%M:%SZ)", SAMPLE_TIME)
            .replace("{utc}", SAMPLE_TIME);
        let mut out = String::new();
        let mut chars = literal.chars().peekable();
        while let Some(c) = chars.next() {
            let close = match (c, chars.peek()) {
                ('{', _) => Some('}'),
                ('$', Some('(')) => Some(')'),
                ('$', Some('{')) => Some('}'),
                ('$', Some(n)) if n.is_ascii_alphanumeric() || *n == '_' => None,
                _ => {
                    out.push(c);
                    continue;
                }
            };
            match close {
                Some(close) => {
                    for skipped in chars.by_ref() {
                        if skipped == close {
                            break;
                        }
                    }
                }
                None => {
                    while chars
                        .peek()
                        .is_some_and(|n| n.is_ascii_alphanumeric() || *n == '_')
                    {
                        chars.next();
                    }
                }
            }
            out.push('7');
        }
        out
    }

    fn step_starts_printed_by(source: &str) -> (String, Vec<String>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(source);
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let starts = source
            .lines()
            .filter_map(|line| {
                let (_, rest) = line.split_once(&format!("\"{STEP_LINE}"))?;
                let printed = filled(rest.split_once('"')?.0);
                step_started(&printed).then(|| line.trim().to_owned())
            })
            .collect();
        (source, starts)
    }

    #[test]
    fn the_gate_scripts_print_step_starts_that_step_started_recognises() {
        let (tier1, starts) = step_starts_printed_by("tools/gate-checks/src/cmd/tier1.rs");
        assert!(
            tier1.contains("\"{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z\""),
            "tier1 no longer stamps a step with UTC time; update step_started"
        );
        assert_eq!(
            starts,
            ["println!(\"land-gate: {utc} {step} (limit {seconds}s)\");"],
            "tier1's step-start lines changed; update step_started so a failure after a step started stays a failure"
        );
        let (_, starts) = step_starts_printed_by("tools/gate-checks/src/cmd/tier1/main_red.rs");
        assert_eq!(
            starts,
            ["println!(\"land-gate: main-red check (limit {MAIN_RED_SECONDS}s)\");"],
            "the main-red check's start line changed; update step_started so a failure after a step started stays a failure"
        );
        let (_, starts) = step_starts_printed_by("scripts/land-gate.sh");
        assert_eq!(
            starts,
            ["echo \"land-gate: $(date -u +%Y-%m-%dT%H:%M:%SZ) $1\" >&3"],
            "land-gate.sh's start_step line changed; update step_started so a failure after a step started stays a failure"
        );
    }

    #[test]
    fn the_missing_tool_is_named_from_python_or_the_shell() {
        let named = |line: &str| missing_tool(line);
        assert_eq!(
            named("land-gate: failed: No such file or directory: 'cargo'").as_deref(),
            Some("cargo")
        );
        assert_eq!(
            named("land-gate: failed: [Errno 2] No such file or directory: 'cargo'").as_deref(),
            Some("cargo")
        );
        assert_eq!(
            named("sh: line 1: actionlint: command not found").as_deref(),
            Some("actionlint")
        );
        assert_eq!(named("sh: 1: zizmor: not found").as_deref(), Some("zizmor"));
        assert_eq!(
            named("x: No such file or directory: '/opt/bin/node'").as_deref(),
            Some("/opt/bin/node")
        );
        assert_eq!(named("land-gate: cargo check failed (exit 101)"), None);
        assert_eq!(named("x: No such file or directory: 'a b'"), None);
    }
}

#[cfg(test)]
#[path = "../../../tests/properties/landing_steps.rs"]
mod landing_properties;
