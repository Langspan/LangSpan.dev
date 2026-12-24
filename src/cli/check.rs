//! `langspan check run` and `check --mine`: recorded checks and a tree of one session's lines.

use crate::flags::number;
use langspan::cli::ask;
use langspan_core::Command;
use std::collections::BTreeMap;

pub(crate) fn check_name(
    options: &mut BTreeMap<String, String>,
) -> Result<String, langspan::Error> {
    Ok(options
        .remove("--name")
        .ok_or("--name NAME is required: it is how this check's evidence is found again")?)
}

pub(crate) fn unique(kind: &str, fields: &[&str]) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        .to_string();
    let mut all = fields.to_vec();
    all.push(&now);
    langspan::hook::wire_id(kind, &all)
}

fn recorded_command(name: &str, command: &[String]) -> String {
    let display = langspan::checks::landing::command_line(command);
    if name == "full-gate" && !langspan::text::redact::contains_secret(&command.join(" ")) {
        let digest = langspan::checks::landing::command_id(command);
        let platform = std::env::consts::OS;
        format!(
            "{platform} {digest} {}",
            display.chars().take(100).collect::<String>()
        )
    } else {
        display
    }
}

/// `check run`: bind one command's result to the exact working tree it ran
/// on.
pub(crate) fn evidence(
    state_dir: &std::path::Path,
    workspace: &str,
    command: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::integrate;
    use langspan_core::CheckResult;
    use std::time::{Duration, Instant};
    let root = langspan::checks::landing::workspace_root(state_dir, workspace)?;
    let snapshot = |root: &std::path::Path| {
        integrate::working_tree(root, Instant::now() + Duration::from_secs(120))
    };
    let name = check_name(options)?;
    let limit = Duration::from_secs(number(options, "--timeout-s", 1800)?);
    if command.is_empty() {
        return Err("give the check command after --, for example: -- cargo test".into());
    }
    let (head, before) = snapshot(&root)?;
    let (ran, duration_ms) = integrate::run_command(&root, command, limit)?;
    let (_, after) = snapshot(&root)?;
    let result = match ran {
        _ if before != after => CheckResult::Inconclusive {},
        integrate::Ran::Exited(0) => CheckResult::Passed {},
        integrate::Ran::Exited(exit_code) => CheckResult::Failed { exit_code },
        integrate::Ran::Unfinished => CheckResult::Inconclusive {},
    };
    let outcome = ask(
        state_dir,
        unique("check", &[workspace, &name, &before]),
        Command::RecordCheck {
            workspace_id: workspace.into(),
            name: name.clone(),
            command: recorded_command(&name, command),
            tree_oid: before.clone(),
            head_oid: head,
            inputs: Vec::new(),
            result: result.clone(),
            duration_ms,
            symbol_findings: None,
        },
    )?;
    if json {
        println!("{}", serde_json::to_string(&outcome)?);
    } else {
        match &result {
            CheckResult::Passed {} => println!("{name} passed on tree {before}."),
            CheckResult::Failed { exit_code } => {
                println!("{name} failed (exit {exit_code}) on tree {before}.")
            }
            CheckResult::Inconclusive {} if before != after => println!(
                "{name} is inconclusive: files changed while it ran, so its result is not about any one tree. Run it again."
            ),
            CheckResult::Inconclusive {} => {
                println!("{name} is inconclusive: the command did not finish.")
            }
        }
    }
    Ok(match result {
        CheckResult::Passed {} => 0,
        CheckResult::Failed { .. } => 1,
        CheckResult::Inconclusive {} => 5,
    })
}

/// `check --mine`: one command against this session's lines alone.
pub(crate) fn mine(
    state_dir: &std::path::Path,
    rest: &[&str],
    command: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    if json {
        return Err("option --json is not valid for this command".into());
    }
    if let Some(word) = rest.first() {
        return Err(format!(
            "argument {word} is not valid for langspan check --mine [--session ID] [--root DIR] -- COMMAND..."
        )
        .into());
    }
    let root = crate::local::root_dir(options)?;
    let session = options.remove("--session");
    let session = langspan::ownership::commit::running_session(state_dir, &root, session)?;
    langspan::ownership::commit::check_mine(state_dir, &root, session.named()?.0, command)
}
