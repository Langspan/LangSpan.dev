//! `langspan dispatch run` and `dispatch status` (issue #883, ADR 0059): the
//! loop around `langspan::dispatch::pass`, the owner's switch and the host's
//! sign-in checked before each pass, and what is printed.

use crate::flags::number;
use langspan::cli::options::no_unused_options;
use langspan::dispatch::{self, Host, Pass, Setup};
use std::{collections::BTreeMap, path::PathBuf, process::Child, time::Duration};

/// The longest wait between passes.
const MAX_EVERY_S: u64 = 3600;
/// The most agents one dispatcher keeps working.
const MAX_AGENTS: u64 = 64;

/// Routes `langspan dispatch ...` subcommands.
pub(crate) async fn dispatch(
    state_dir: &std::path::Path,
    rest: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    match rest {
        ["run"] => run(state_dir, options, json).await,
        ["status"] => status(state_dir, options, json),
        ["worker-commit", action @ ("enable" | "disable" | "status")] => {
            worker_commit(state_dir, action, &[], options, json)
        }
        ["worker-commit", "request", extra_paths @ ..] => {
            worker_commit(state_dir, "request", extra_paths, options, json)
        }
        _ => Err(
            "usage: langspan dispatch run|status, dispatch worker-commit enable|disable|status [--root DIR] [--branch BRANCH], or dispatch worker-commit request --request-id ID -m MESSAGE [--path PATH]..."
                .into(),
        ),
    }
}

/// `dispatch worker-commit enable|disable|status|request`.
fn worker_commit(
    state_dir: &std::path::Path,
    action: &str,
    extra_paths: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let (root, branch, request_id, message, mut paths) = if action == "request" {
        let request_id = options.remove("--request-id");
        let message = options.remove("--message");
        let mut paths: Vec<String> = options
            .remove("--path")
            .map(|joined| joined.split('\n').map(str::to_owned).collect())
            .unwrap_or_default();
        paths.extend(extra_paths.iter().map(|p| (*p).to_owned()));
        (None, None, request_id, message, paths)
    } else {
        let root = options.remove("--root").map(PathBuf::from);
        let branch = options.remove("--branch");
        (root, branch, None, None, Vec::new())
    };
    no_unused_options(options)?;
    let (code, out) = dispatch::worker_commit(
        state_dir,
        action,
        root.as_deref(),
        branch.as_deref(),
        request_id.as_deref(),
        message.as_deref(),
        &paths,
        json,
    )?;
    paths.clear();
    println!("{out}");
    Ok(code)
}

/// `dispatch run`: one pass with `--once` or `--dry-run`, else a pass every
/// `--every-s` seconds until stopped.
async fn run(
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
        setup.models.host.check_home()?;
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
    type ActiveWorker = (Child, Option<Box<dyn FnOnce() -> Vec<String> + Send>>);
    let mut children: Vec<ActiveWorker> = Vec::new();
    loop {
        children.retain_mut(|(child, cleanup)| match child.try_wait() {
            Ok(None) => true,
            _ => {
                if let Some(finish) = cleanup.take() {
                    let _ = finish();
                }
                false
            }
        });
        if !dry_run && !granted(state_dir)? {
            eprintln!("{}", off(state_dir));
        } else {
            match dispatch::pass(&setup, dry_run) {
                Ok((mut pass, mut started)) => {
                    if once {
                        for (index, (child, cleanup)) in started.iter_mut().enumerate() {
                            if let Some(finish) = cleanup.take() {
                                let _ = child.wait();
                                let commits = finish();
                                if let Some(record) = pass.started.get_mut(index) {
                                    record.commits = commits;
                                }
                            }
                        }
                    } else {
                        children.extend(started);
                    }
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
        let next_pass = tokio::time::Instant::now() + Duration::from_secs(every_s);
        langspan::process::wait_for_deadline_async(next_pass).await;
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
    let kind = match options.remove("--host").as_deref() {
        None | Some("claude-code") => Host::ClaudeCode,
        Some("codex") => Host::Codex,
        Some("cursor") => Host::Cursor,
        Some(_) => return Err("--host takes claude-code, codex or cursor".into()),
    };
    let host = crate::wake::on_path(kind.program()).ok_or_else(|| {
        format!(
            "{} is missing from PATH. Install the selected host.",
            kind.program()
        )
    })?;
    let models = kind.models(options.remove("--model"), options.remove("--strong-model"))?;
    Ok(Setup {
        state_dir: state_dir.to_path_buf(),
        host,
        queue: PathBuf::from(queue),
        parked: options.remove("--parked").map(PathBuf::from),
        prompts,
        host_settings: options.remove("--host-settings").map(PathBuf::from),
        models,
        max: max as usize,
        refill: number(options, "--refill", 0)?.min(100) as usize,
        root,
    })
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
                "{say} #{} ({}, effort {}, attempt {}) on {}",
                pick.issue,
                pick.model,
                pick.effort,
                pick.attempt,
                pick.host.program()
            ),
            (_, Some(why)) if dry_run => println!("Skipped #{}: {why}", verdict.issue),
            _ => {}
        }
    }
    for started in &pass.started {
        let pid = started.process.as_ref().map_or(0, |p| p.pid);
        println!(
            "{say} #{} ({} {}, attempt {}, process {pid}); output in {}",
            started.issue,
            started.host.program(),
            started.model,
            started.attempt,
            started.log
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
fn status(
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
            "Working: #{} ({} {}, attempt {}, process {pid}); output in {}",
            record.issue,
            record.host.program(),
            record.model,
            record.attempt,
            record.log
        );
    }
    Ok(0)
}
