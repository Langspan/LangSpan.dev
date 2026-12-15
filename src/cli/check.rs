//! `langspan check run|status|flaky|auto` and `check --mine`: recorded checks and a tree of one session's lines.

use crate::flags::number;
use langspan::cli::ask;
use langspan::cli::options::no_unused_options;
use langspan::cli::render::print_human;
use langspan::protocol::{PROTOCOL_VERSION, Response};
use langspan_core::{Command, Outcome};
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
/// on. `check status`: say which records apply to the tree as it is now.
pub(crate) fn evidence(
    state_dir: &std::path::Path,
    workspace: &str,
    running: bool,
    command: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    use langspan::checks::integrate;
    use langspan_core::{Applicability, CheckResult};
    use std::time::{Duration, Instant};
    let root = langspan::checks::landing::workspace_root(state_dir, workspace)?;
    let snapshot = |root: &std::path::Path| {
        integrate::working_tree(root, Instant::now() + Duration::from_secs(120))
    };
    if !running {
        no_unused_options(options)?;
        let (_, tree) = snapshot(&root)?;
        let outcome = ask(
            state_dir,
            "read".into(),
            Command::CheckStatus {
                workspace_id: workspace.into(),
                tree_oid: Some(tree.clone()),
            },
        )?;
        if json {
            println!("{}", serde_json::to_string(&outcome)?);
            return Ok(0);
        }
        let Outcome::Checks { checks } = outcome else {
            return Err("unexpected reply to check status".into());
        };
        println!("Working tree {tree}.");
        if checks.is_empty() {
            println!("No check has been recorded for this workspace.");
        }
        for view in checks {
            let record = view.record;
            println!(
                "{} {:?}: {} on tree {}{}. {}",
                record.name,
                record.command,
                match record.result {
                    CheckResult::Passed {} => "passed".to_owned(),
                    CheckResult::Failed { exit_code } => format!("failed (exit {exit_code})"),
                    CheckResult::Inconclusive {} => "inconclusive".to_owned(),
                },
                record.tree_oid,
                if record.inputs.is_empty() {
                    String::new()
                } else {
                    format!(" (combination of {} commits)", record.inputs.len())
                },
                match view.applicability {
                    Applicability::Current => "Applies to the working tree as it is now.",
                    _ => "Does NOT apply to the working tree as it is now: the tree differs.",
                }
            );
        }
        return Ok(0);
    }
    let name = check_name(options)?;
    let limit = Duration::from_secs(number(options, "--timeout-s", 1800)?);
    no_unused_options(options)?;
    if command.is_empty() {
        return Err("give the check command after --, for example: -- cargo test".into());
    }
    let PreCheckSnapshot {
        writes_before,
        head,
        tree: before,
    } = snapshot_with_write_generation(
        || {
            langspan::ipc::client::status_from(state_dir, &["workspaces"])
                .ok()
                .map(|(state, _)| state.writes().get(workspace).copied().unwrap_or(0))
        },
        || snapshot(&root),
    )?;
    let (ran, duration_ms, output) = integrate::run_command_reading(&root, command, limit)?;
    let (_, after) = snapshot(&root)?;
    let result = match ran {
        _ if before != after => CheckResult::Inconclusive {},
        integrate::Ran::Exited(0) => CheckResult::Passed {},
        integrate::Ran::Exited(exit_code) => CheckResult::Failed { exit_code },
        integrate::Ran::Unfinished => CheckResult::Inconclusive {},
    };
    let tests = match (&result, &output) {
        (CheckResult::Inconclusive {}, _) | (_, None) => None,
        _ if writes_before.is_none() => None,
        _ if langspan::text::redact::contains_secret(&command.join(" ")) => None,
        (result, Some(bytes)) => langspan::checks::test_output::read(
            bytes,
            false,
            matches!(result, CheckResult::Passed {}),
            &[],
        ),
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
            report: None,
            writes_before: tests.as_ref().and(writes_before),
            command_id: tests
                .as_ref()
                .map(|_| langspan::checks::landing::command_id(command)),
            tests,
            rerun: None,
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

/// `check flaky`: the tests known to flip on unchanged code, or, with
/// `--forget`, clear what was learned about one of them.
pub(crate) fn flaky_tests(
    state_dir: &std::path::Path,
    workspace: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let name = options.remove("--name");
    let (request_id, command) = match options.remove("--forget") {
        Some(test) => (
            options
                .remove("--request-id")
                .ok_or("--forget requires --request-id ID; reuse it only for an identical retry")?,
            Command::ForgetFlakyTest {
                workspace_id: workspace.into(),
                name,
                test,
            },
        ),
        None => (
            "read".to_owned(),
            Command::FlakyTests {
                workspace_id: workspace.into(),
                name,
            },
        ),
    };
    no_unused_options(options)?;
    let outcome = ask(state_dir, request_id, command)?;
    if json {
        println!("{}", serde_json::to_string(&outcome)?);
        return Ok(0);
    }
    match outcome {
        Outcome::FlakyTests { tests, more, .. } => {
            if tests.is_empty() {
                println!("No test is known to flip on unchanged code in {workspace}.");
            }
            let ago = |ms: u64| match ms / 1000 {
                seconds @ 0..=89 => format!("{seconds}s"),
                seconds @ 90..=5399 => format!("{}m", seconds / 60),
                seconds @ 5400..=172_799 => format!("{}h", seconds / 3600),
                seconds => format!("{}d", seconds / 86_400),
            };
            for test in &tests {
                println!(
                    "{}  {:?}  runs {}  flips {}  last flip {} ago",
                    test.check_name,
                    test.test,
                    test.runs,
                    test.flips,
                    ago(test.last_flip_age_ms),
                );
            }
            if more {
                println!("(More are known; use --name NAME to list one check's, or --json.)");
            }
        }
        Outcome::FlakyTestForgotten {
            test, forgotten, ..
        } => {
            if forgotten {
                println!("Forgot what was learned about {test}; its next failure is not labeled.");
            } else {
                println!("Nothing was learned about {test}; nothing changed.");
            }
        }
        other => return Err(format!("unexpected reply: {other:?}").into()),
    }
    Ok(0)
}

/// `check auto`: turn the automatic check on, off, or show it.
pub(crate) fn auto_check(
    state_dir: &std::path::Path,
    workspace: &str,
    command: &[String],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let off = options.remove("--off").is_some();
    let outcome = if off {
        no_unused_options(options)?;
        if !command.is_empty() {
            return Err("--off takes no command".into());
        }
        ask(
            state_dir,
            unique("auto-check-off", &[workspace]),
            Command::AutoCheckDisable {
                workspace_id: workspace.into(),
            },
        )?
    } else if command.is_empty() && options.is_empty() {
        let (state, _) =
            langspan::ipc::client::status_from(state_dir, &["auto_checks", "workspaces"])?;
        if !state.workspaces().contains_key(workspace) {
            return Err(format!("workspace {workspace:?} is not registered").into());
        }
        match state.auto_checks().get(workspace) {
            Some(check) => Outcome::AutoCheck {
                check: check.clone(),
            },
            None => Outcome::AutoCheckDisabled {
                workspace_id: workspace.into(),
            },
        }
    } else {
        let name = check_name(options)?;
        let timeout_s = u32::try_from(number(options, "--timeout-s", 1800)?)
            .map_err(|_| "--timeout-s is at most 3600")?;
        no_unused_options(options)?;
        let (command, wider) = wider_check(command)?;
        if command.is_empty() {
            return Err("give the check command after --, for example: -- cargo test".into());
        }
        langspan::checks::auto_check::refuse_secrets(command)?;
        if let Some(wider) = &wider {
            langspan::checks::auto_check::refuse_secrets(&wider.argv)?;
        }
        let request = langspan::protocol::Request::new(
            unique("auto-check", &[workspace, &name]),
            Command::AutoCheckEnable {
                workspace_id: workspace.into(),
                name,
                argv: command.to_vec(),
                timeout_s,
                on_interface_change: wider.map(Box::new),
            },
        );
        let send = || -> Result<Response, langspan::Error> {
            Ok(langspan::ipc::client::call(state_dir, &request)?)
        };
        let words = ["check", "auto", workspace];
        let response = crate::request::owner_confirm::again_if_confirmed(
            state_dir,
            &request,
            &words,
            send()?,
            send,
        )?;
        match response.outcome {
            Outcome::Error { code, message } => return Err(format!("{code}: {message}").into()),
            outcome => outcome,
        }
    };
    if json {
        println!("{}", serde_json::to_string(&outcome)?);
        return Ok(0);
    }
    print_human(
        &Response {
            version: PROTOCOL_VERSION,
            request_id: String::new(),
            replayed: false,
            generation: 0,
            lease_valid: None,
            outcome,
        },
        state_dir,
    )?;
    Ok(0)
}

/// `COMMAND... --on-interface-change NAME [--timeout-s N] -- COMMAND2...`:
/// the regular command and the wider one, which runs whole after it when a
/// session's writes changed an indexed interface that other files mention.
fn wider_check(
    command: &[String],
) -> Result<(&[String], Option<langspan_core::WiderCheck>), langspan::Error> {
    const USAGE: &str = "give the wider check as --on-interface-change NAME [--timeout-s N] -- COMMAND..., after the regular command";
    let Some(at) = command
        .iter()
        .position(|arg| arg == "--on-interface-change")
    else {
        return Ok((command, None));
    };
    let (regular, rest) = command.split_at(at);
    let (name, mut rest) = match rest {
        [_, name, rest @ ..] if !name.starts_with("--") => (name.clone(), rest),
        _ => return Err(USAGE.into()),
    };
    let mut timeout_s = 1800;
    if let [flag, value, after @ ..] = rest
        && flag == "--timeout-s"
    {
        timeout_s = value
            .parse::<u32>()
            .ok()
            .filter(|seconds| (1..=langspan_core::MAX_AUTO_CHECK_TIMEOUT_S).contains(seconds))
            .ok_or("--timeout-s of the wider check is 1 to 3600 seconds")?;
        rest = after;
    }
    match rest {
        [separator, argv @ ..] if separator == "--" && !argv.is_empty() => Ok((
            regular,
            Some(langspan_core::WiderCheck {
                name,
                argv: argv.to_vec(),
                timeout_s,
            }),
        )),
        _ => Err(USAGE.into()),
    }
}

/// `example list WORKSPACE`: the worked examples finished, checked tasks left
/// (roadmap C11); `example retire WORKSPACE ID`: offer one no more.
pub(crate) fn examples(
    state_dir: &std::path::Path,
    workspace: &str,
    retire: Option<&str>,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let (request_id, command) = match retire {
        Some(example_id) => (
            options.remove("--request-id").ok_or(
                "example retire requires --request-id ID; reuse it only for an identical retry",
            )?,
            Command::RetireExample {
                workspace_id: workspace.into(),
                example_id: example_id.into(),
            },
        ),
        None => (
            "read".to_owned(),
            Command::Examples {
                workspace_id: workspace.into(),
                session_id: None,
            },
        ),
    };
    no_unused_options(options)?;
    let outcome = ask(state_dir, request_id, command)?;
    if json {
        println!("{}", serde_json::to_string(&outcome)?);
        return Ok(0);
    }
    let failed = matches!(outcome, Outcome::Error { .. });
    print_human(
        &Response {
            version: PROTOCOL_VERSION,
            request_id: String::new(),
            replayed: false,
            generation: 0,
            lease_valid: None,
            outcome,
        },
        state_dir,
    )?;
    Ok(u8::from(failed))
}

struct PreCheckSnapshot {
    writes_before: Option<u64>,
    head: Option<String>,
    tree: String,
}

fn snapshot_with_write_generation<E>(
    read_writes: impl FnOnce() -> Option<u64>,
    take_snapshot: impl FnOnce() -> Result<(Option<String>, String), E>,
) -> Result<PreCheckSnapshot, E> {
    let writes_before = read_writes();
    let (head, tree) = take_snapshot()?;
    Ok(PreCheckSnapshot {
        writes_before,
        head,
        tree,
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
    let session = crate::local::resolve_session(&state, &root, session)?;
    langspan::ownership::commit::check_mine(&state, &root, &session, &command)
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
    use std::cell::RefCell;

    #[test]
    fn snapshot_with_write_generation_reads_writes_before_snapshotting() {
        let order = RefCell::new(Vec::new());
        let snapped = snapshot_with_write_generation::<&str>(
            || {
                order.borrow_mut().push("writes");
                Some(7)
            },
            || {
                order.borrow_mut().push("snapshot");
                Ok((Some("head-oid".to_owned()), "tree-oid".to_owned()))
            },
        )
        .unwrap();
        assert_eq!(*order.borrow(), vec!["writes", "snapshot"]);
        assert_eq!(snapped.writes_before, Some(7));
        assert_eq!(snapped.head.as_deref(), Some("head-oid"));
        assert_eq!(snapped.tree, "tree-oid");
    }

    #[test]
    fn snapshot_with_write_generation_keeps_unreadable_generation_none() {
        let snapped =
            snapshot_with_write_generation::<&str>(|| None, || Ok((None, "tree-oid".to_owned())))
                .unwrap();
        assert_eq!(snapped.writes_before, None);
        assert_eq!(snapped.head, None);
    }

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
