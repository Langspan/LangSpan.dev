//! `langspan dispatch run` and `dispatch status` (issue #883, ADR 0059): the
//! loop around `langspan::dispatch::pass`, the owner's switch and the host's
//! sign-in checked before each pass, and what is printed.

use crate::flags::number;
use langspan::cli::options::no_unused_options;
use langspan::dispatch::{self, Models, Pass, Setup};
use std::{collections::BTreeMap, path::PathBuf, process::Child, time::Duration};

/// The longest wait between passes.
const MAX_EVERY_S: u64 = 3600;
/// The most agents one dispatcher keeps working.
const MAX_AGENTS: u64 = 64;

/// `dispatch run`: one pass with `--once` or `--dry-run`, else a pass every
/// `--every-s` seconds until stopped.
pub(crate) fn run(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let dry_run = options.remove("--dry-run").is_some();
    let once = options.remove("--once").is_some() || dry_run;
    let every_s = number(options, "--every-s", 120)?;
    if !(1..=MAX_EVERY_S).contains(&every_s) {
        return Err(format!("--every-s takes 1 to {MAX_EVERY_S} seconds").into());
    }
    let setup = setup(state_dir, options)?;
    no_unused_options(options)?;
    dispatch::check_settings(&setup)?;
    if !dry_run {
        sign_in()?;
        if !granted(state_dir)? {
            return Err(off(state_dir).into());
        }
    }
    // One loop per state directory: a second would start every agent twice.
    let _lock = if dry_run {
        None
    } else {
        Some(dispatch::lock(state_dir)?)
    };
    let mut children: Vec<Child> = Vec::new();
    loop {
        children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
        if !dry_run && !granted(state_dir)? {
            eprintln!("{}", off(state_dir));
        } else {
            match dispatch::pass(&setup, dry_run) {
                Ok((pass, started)) => {
                    children.extend(started);
                    print(&pass, dry_run, json)?;
                }
                // A pass that cannot read what it needs starts nothing; the
                // next one tries again.
                Err(error) if !once => eprintln!(
                    "{}",
                    serde_json::json!({"level": "warn", "event": "dispatch_pass_failed", "detail": error.to_string()})
                ),
                Err(error) => return Err(error),
            }
        }
        if once {
            return Ok(0);
        }
        std::thread::sleep(Duration::from_secs(every_s));
    }
}

fn setup(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
) -> Result<Setup, langspan::Error> {
    let root = match options.remove("--root") {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let queue = options.remove("--queue").ok_or(
        "--queue FILE is required: the issues to work through, one `ISSUE [NEEDS]` a line",
    )?;
    let max = number(options, "--max", 1)?;
    if !(1..=MAX_AGENTS).contains(&max) {
        return Err(format!("--max takes 1 to {MAX_AGENTS} agents").into());
    }
    let prompts = match options.remove("--prompt") {
        Some(list) => list.split(',').map(PathBuf::from).collect(),
        None => vec![root.join(".langspan/dispatch.md")],
    };
    let host = crate::wake::program(langspan_core::CLAUDE_CODE_HOST)
        .and_then(crate::wake::on_path)
        .ok_or(
            "claude is not on this PATH; dispatch starts Claude Code, found where `claude` runs",
        )?;
    Ok(Setup {
        state_dir: state_dir.to_path_buf(),
        host,
        queue: PathBuf::from(queue),
        parked: options.remove("--parked").map(PathBuf::from),
        prompts,
        host_settings: options.remove("--host-settings").map(PathBuf::from),
        models: Models {
            model: options.remove("--model").unwrap_or_else(|| "sonnet".into()),
            strong: options
                .remove("--strong-model")
                .unwrap_or_else(|| "opus".into()),
        },
        max: max as usize,
        refill: number(options, "--refill", 0)?.min(100) as usize,
        root,
    })
}

/// Agents run on their own sign-in: `CLAUDE_CONFIG_DIR` names a folder the
/// person signed the agents in with, never their own `~/.claude`. Only the
/// variable is read, never what the folder holds.
fn sign_in() -> Result<(), langspan::Error> {
    let own = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude"));
    match std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() && Some(&dir) != own.as_ref() => Ok(()),
        _ => Err("dispatched agents run on their own sign-in: set CLAUDE_CONFIG_DIR to an absolute folder other than ~/.claude, and sign Claude Code in there once (CLAUDE_CONFIG_DIR=DIR claude, then /login)".into()),
    }
}

fn granted(state_dir: &std::path::Path) -> Result<bool, langspan::Error> {
    langspan::daemon::dispatch_granted(state_dir)
        .map_err(|e| format!("cannot read the dispatch switch: {e}; nothing was started").into())
}

fn off(state_dir: &std::path::Path) -> String {
    format!(
        "dispatch is off: it starts agents unattended, which needs the owner's own action. Set \"dispatch\": true in {}; set it back to false to stop new starts",
        state_dir.join("config.json").display()
    )
}

fn print(pass: &Pass, dry_run: bool, json: bool) -> Result<(), langspan::Error> {
    if json {
        println!("{}", serde_json::to_string(pass)?);
        return Ok(());
    }
    let say = if dry_run { "Would start" } else { "Started" };
    for verdict in &pass.verdicts {
        match (&verdict.start, &verdict.skipped) {
            (Some(pick), _) if dry_run => println!(
                "{say} #{} ({}, effort {}, attempt {})",
                pick.issue, pick.model, pick.effort, pick.attempt
            ),
            (_, Some(why)) if dry_run => println!("Skipped #{}: {why}", verdict.issue),
            _ => {}
        }
    }
    for started in &pass.started {
        let pid = started.process.as_ref().map_or(0, |p| p.pid);
        println!(
            "{say} #{} ({}, attempt {}, process {pid}); output in {}",
            started.issue, started.model, started.attempt, started.log
        );
    }
    let queued = if dry_run { "Would queue" } else { "Queued" };
    for issue in &pass.queued {
        println!("{queued} #{issue}");
    }
    if dry_run {
        println!(
            "{} agent(s) working in {} on {}; nothing was started or queued",
            pass.working, pass.repository, pass.onto
        );
    }
    Ok(())
}

/// `dispatch status`: the switch, the loop holding the lock, and the agents
/// started here whose host still runs.
pub(crate) fn status(
    state_dir: &std::path::Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    let on = granted(state_dir)?;
    let records = dispatch::records(state_dir)?;
    let running = dispatch::running(&records);
    let loop_pid = dispatch::loop_holder(state_dir);
    if json {
        let value = serde_json::json!({"on": on, "loop": loop_pid, "started": records.len(), "running": running});
        println!("{value}");
        return Ok(0);
    }
    println!(
        "Dispatch is {}; {}; {} start(s) recorded",
        if on { "on" } else { "off" },
        loop_pid.map_or("no loop runs".into(), |pid| format!(
            "its loop is process {pid}"
        )),
        records.len()
    );
    for record in running {
        let pid = record.process.as_ref().map_or(0, |p| p.pid);
        println!(
            "Working: #{} ({}, attempt {}, process {pid}); output in {}",
            record.issue, record.model, record.attempt, record.log
        );
    }
    Ok(0)
}
