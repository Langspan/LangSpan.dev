//! `langspan check run` and `check --mine`: recorded checks and a tree of one session's lines.

use crate::flags::number;
use langspan::cli::ask;
use langspan::cli::options::no_unused_options;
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
    no_unused_options(options)?;
    if command.is_empty() {
        return Err("give the check command after --, for example: -- cargo test".into());
    }
    let (head, before) = snapshot(&root)?;
    let (ran, duration_ms) = integrate::run_command(&root, command, limit, None)?;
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

pub(crate) fn owns_check(input: &[String]) -> bool {
    let mut mine = false;
    let mut skip_value = false;
    let mut command = None;
    for arg in input {
        if skip_value {
            skip_value = false;
            continue;
        }
        if arg == "--" {
            break;
        }
        if arg == "--mine" {
            mine = true;
            continue;
        }
        if crate::flags::takes_value(arg) == Some(true) {
            skip_value = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        if command.is_none() {
            command = Some(arg.as_str());
        }
    }
    mine && command == Some("check")
}

pub(crate) fn mine(input: &[String]) -> Result<u8, langspan::Error> {
    let crate::flags::ParsedOptions {
        args,
        command,
        mut options,
        symbols,
        tags,
        apply,
        json,
    } = crate::flags::parse_options(input.to_vec())?;
    if apply {
        return Err("option --apply is not valid for this command".into());
    }
    if json {
        return Err("option --json is not valid for this command".into());
    }
    if !symbols.is_empty() {
        return Err("option --symbol is not valid for this command".into());
    }
    if !tags.is_empty() {
        return Err("option --tag is not valid for this command".into());
    }
    mine_positionals(&args, &command)?;
    let state = crate::flags::state_dir(&mut options)?;
    options.remove("--mine");
    let root = crate::local::root_dir(&mut options)?;
    let session = options.remove("--session");
    langspan::cli::options::no_unused_options(&options)?;
    let session = langspan::ownership::commit::running_session(&state, &root, session)?;
    langspan::ownership::commit::check_mine(&state, &root, session.named()?.0, &command)
}

fn mine_positionals(args: &[String], command: &[String]) -> Result<(), langspan::Error> {
    let Some(before) = args
        .len()
        .checked_sub(command.len())
        .and_then(|end| args.get(..end))
    else {
        return Err(
            "argument is not valid for langspan check --mine [--session ID] [--root DIR] -- COMMAND..."
                .into(),
        );
    };
    let mut saw_check = false;
    for word in before {
        if !saw_check && word == "check" {
            saw_check = true;
            continue;
        }
        return Err(format!(
            "argument {word} is not valid for langspan check --mine [--session ID] [--root DIR] -- COMMAND..."
        )
        .into());
    }
    if saw_check {
        Ok(())
    } else {
        Err(
            "argument is not valid for langspan check --mine [--session ID] [--root DIR] -- COMMAND..."
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_mine_rejects_extra_positionals_and_json() {
        let err = |args: &[&str]| {
            mine(&args.iter().copied().map(str::to_owned).collect::<Vec<_>>())
                .unwrap_err()
                .to_string()
        };
        let extra = err(&[
            "check",
            "--mine",
            "foo",
            "--session",
            "s",
            "--root",
            "missing",
            "--state-dir",
            "missing",
            "--",
            "true",
        ]);
        assert!(extra.contains("argument foo"), "{extra}");
        let status = err(&[
            "check",
            "status",
            "w",
            "--mine",
            "--session",
            "s",
            "--root",
            "missing",
            "--state-dir",
            "missing",
        ]);
        assert!(status.contains("argument status"), "{status}");
        assert!(!status.contains("a command is required"), "{status}");
        let json = err(&[
            "check",
            "--mine",
            "--json",
            "--session",
            "s",
            "--root",
            "missing",
            "--state-dir",
            "missing",
            "--",
            "true",
        ]);
        assert_eq!(json, "option --json is not valid for this command");
    }
}
