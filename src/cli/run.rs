//! `langspan COMMAND`: which driver each command line goes to.

use crate::check::{auto_check, evidence, examples, flaky_tests};
use crate::flags::{ParsedOptions, flags_of, parse_options, state_dir};
use crate::help::HELP;
use crate::land::{integrate, landing_queue, ship};
use crate::local::{
    adopt, briefing_stats, conformance, demo, events_verify, git, notify, refusal_count, replay,
    status_line, status_mine, tokens, websocket,
};
use crate::request::request;
use crate::serve::{daemon, mcp};
use langspan::cli::doctor::{doctor, restore as doctor_restore};
use langspan::cli::options::no_unused_options;
use langspan::cli::setup::{Mode, guidance, hooks, hosts_report, setup, user_install};
use langspan::install::user_install::detect::UserHome;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[path = "wcp.rs"]
mod wcp;

fn run_live(
    state_dir: &std::path::Path,
    options: &std::collections::BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    no_unused_options(options)?;
    if json {
        return Err("Use langspan in a terminal or langspan status --json for a snapshot.".into());
    }
    langspan::cli::live::run(state_dir)
}

const PROMOTE_REMOVED: &str = "promote was removed: LangSpan no longer promotes an integration branch. In .langspan/land.json set \"promote\" to false and \"onto\" to the branch to land on, then use `langspan land`; for a branch that takes only pull requests, use `langspan ship BRANCH COMMIT... --pr`";

fn retired_dashboard(
    mut options: std::collections::BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    options.remove("--open");
    no_unused_options(&options)?;
    if json {
        return Err("--json is not valid for `dashboard`; use `langspan status --json` or `langspan watch --ndjson`".into());
    }
    println!("The browser dashboard was retired; run `langspan` for the terminal view.");
    Ok(0)
}

fn run_doctor(
    state_dir: &std::path::Path,
    rest: &[&str],
    home_option: Option<PathBuf>,
    options: &mut std::collections::BTreeMap<String, String>,
    apply: bool,
    json: bool,
) -> Result<u8, langspan::Error> {
    let root = options.remove("--root").map(PathBuf::from);
    no_unused_options(options)?;
    match rest {
        [] => {
            let home = UserHome::new(home_option)?;
            doctor(state_dir, root.as_deref(), &home, json)
        }
        ["restore", paths @ ..] => doctor_restore(state_dir, root.as_deref(), paths, apply, json),
        _ => Err("usage: langspan doctor [--root DIR] [--home DIR] or doctor restore [--root DIR] [--apply] [PATH...]".into()),
    }
}

#[cfg(test)]
#[path = "run/option_matrix.rs"]
mod option_matrix;
#[cfg(test)]
#[path = "run/option_table.rs"]
mod option_table;
#[path = "run/watch.rs"]
mod watch;

fn setup_command(
    options: &mut std::collections::BTreeMap<String, String>,
    apply: bool,
    json: bool,
) -> Result<u8, langspan::Error> {
    if apply {
        return Err(
            "`setup` asks before it changes anything; use --yes to skip the question".into(),
        );
    }
    if options.remove("--interactive").is_some() {
        options.remove("--home");
        no_unused_options(options)?;
        if json {
            return Err("--json is not valid for interactive setup".into());
        }
        println!("For TUI onboarding, run `langspan` in a terminal.");
        return Ok(0);
    }
    setup(options, json)
}

fn open_workspace(home: Option<&String>) -> Result<u8, langspan::Error> {
    langspan::cli::setup::open_workspace(home)
}

const DISPATCH_REMOVED: &str =
    "`langspan dispatch` was removed; `langspan swarm start` runs several agents at once.";

/// Whether the command is `dispatch`, read before the options: the ones an
/// old script passes went with the command.
fn names_dispatch(input: &[String]) -> bool {
    let mut words = input.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--json" => {}
            "--state-dir" => {
                words.next();
            }
            word => return word == "dispatch",
        }
    }
    false
}

fn entry(input: &[String]) -> Result<Option<u8>, langspan::Error> {
    use std::io::{ErrorKind, IsTerminal, Write};
    if let [flag, state, action, workspace, key] = input
        && flag == "--state-dir"
        && matches!(action.as_str(), "land-supervise" | "land-resume")
    {
        langspan::checks::landing::gate::resume_submission(
            std::path::Path::new(state),
            workspace,
            key,
            action == "land-supervise",
        )?;
        return Ok(Some(0));
    }
    if std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && (input.is_empty() || matches!(input, [flag, _] if flag == "--home"))
    {
        if std::env::var_os("TERM").is_some_and(|term| term.is_empty() || term == "dumb") {
            print!("{HELP}");
            return Ok(Some(0));
        }
        return open_workspace(input.get(1)).map(Some);
    }
    if input.is_empty()
        || input
            .iter()
            .take_while(|word| word.as_str() != "--")
            .any(|word| word == "--help" || word == "-h")
    {
        if let Err(error) = std::io::stdout().lock().write_all(HELP.as_bytes())
            && error.kind() != ErrorKind::BrokenPipe
        {
            return Err(error.into());
        }
        return Ok(Some(0));
    }
    if names_dispatch(input) {
        return Err(DISPATCH_REMOVED.into());
    }
    if input == ["setup", "repository"] {
        return langspan::cli::setup::setup_repository().map(Some);
    }
    if input == ["--version"] {
        println!("langspan {}", env!("CARGO_PKG_VERSION"));
        return Ok(Some(0));
    }
    if crate::check::owns_check(input) {
        return crate::check::mine(input).map(Some);
    }
    Ok(None)
}

pub(crate) async fn run(input: Vec<String>) -> Result<u8, langspan::Error> {
    if let Some(code) = entry(&input)? {
        return Ok(code);
    }
    let parsed = parse_options(input)?;
    let action = match parsed.args.first().map(String::as_str) {
        Some("commit") if parsed.options.contains_key("--shared") => Some("commit --shared"),
        Some("commit") if parsed.options.contains_key("--mine") => Some("commit --mine"),
        Some("land") => Some("land"),
        _ => None,
    };
    let json = parsed.json;
    match run_parsed(parsed).await {
        Err(error)
            if let Some(action) = action
                && !json =>
        {
            crate::log_line(&format_args!("langspan {action}: {error}"));
            Ok(1)
        }
        other => other,
    }
}

fn before_state_dir(
    args: &[String],
    command_empty: bool,
    options: &mut std::collections::BTreeMap<String, String>,
    apply: bool,
    json: bool,
) -> Result<Option<u8>, langspan::Error> {
    let code = match args {
        [action] if matches!(action.as_str(), "install" | "uninstall") => {
            let mode = if apply { Mode::Apply } else { Mode::DryRun };
            user_install(action == "install", options, mode)?;
            0
        }
        [action] if action == "setup" => setup_command(options, apply, json)?,
        [action] if action == "demo" => demo(options, json)?,
        [action, rest @ ..] if action == "guidance" && command_empty => {
            guidance(rest, options, json, apply)?
        }
        _ => return Ok(None),
    };
    Ok(Some(code))
}

/// `hooks install|remove HOST`, if that is the command.
fn project_hooks(
    words: &[&str],
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
    apply: bool,
) -> Result<Option<u8>, langspan::Error> {
    if let ["hooks", "remove", host] = words
        && let Some(host) = langspan::install::Retired::from_name(host)
    {
        return langspan::cli::setup::remove_project(host, options, apply).map(Some);
    }
    if let ["hooks", action @ ("install" | "remove"), vendor] = words
        && let Some(vendor) = langspan::install::Vendor::named(vendor)?
    {
        let install = *action == "install";
        return hooks(vendor, install, state_dir.to_owned(), options, apply).map(Some);
    }
    Ok(None)
}

async fn run_parsed(parsed: ParsedOptions) -> Result<u8, langspan::Error> {
    let ParsedOptions {
        args,
        command,
        mut options,
        symbols,
        tags,
        json,
        apply,
    } = parsed;
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let before_command = &words[..words.len() - command.len()];
    let flags = flags_of(&words, before_command);
    flags.symbol.check("--symbol", symbols.len())?;
    flags.tag.check("--tag", tags.len())?;
    if let Some(code) = before_state_dir(&args, command.is_empty(), &mut options, apply, json)? {
        return Ok(code);
    }
    let home_option = options.remove("--home").map(PathBuf::from);
    let state_option = options.get("--state-dir").cloned();
    let state_dir = state_dir(&mut options)?;
    match before_command {
        ["doctor", rest @ ..]
            if command.is_empty() && (rest.is_empty() || rest.first() == Some(&"restore")) =>
        {
            return run_doctor(&state_dir, rest, home_option, &mut options, apply, json);
        }
        ["hosts"] => {
            no_unused_options(&options)?;
            let home = UserHome::new(home_option)?;
            let state_dir = std::path::absolute(home.state_dir(state_option))?;
            return hosts_report(&home, &state_dir, json);
        }
        ["check", "auto", workspace] => {
            return auto_check(&state_dir, workspace, &command, &mut options, json);
        }
        ["check", "flaky", workspace] if command.is_empty() => {
            return flaky_tests(&state_dir, workspace, &mut options, json);
        }
        ["example", "list", workspace] if command.is_empty() => {
            return examples(&state_dir, workspace, None, &mut options, json);
        }
        ["example", "retire", workspace, id] if command.is_empty() => {
            return examples(&state_dir, workspace, Some(id), &mut options, json);
        }
        ["check", "run", workspace] | ["check", "status", workspace] => {
            return evidence(
                &state_dir,
                workspace,
                before_command[1] == "run",
                &command,
                &mut options,
                json,
            );
        }
        ["land-queue", workspace] | ["land-cancel", workspace] if command.is_empty() => {
            return landing_queue(
                &state_dir,
                workspace,
                before_command[0] == "land-cancel",
                &mut options,
                json,
            );
        }
        ["watch"] => return watch::run(&state_dir, &mut options),
        ["statusline"] => return status_line(&state_dir, &mut options, json),
        ["count"] => return refusal_count(&state_dir, &mut options, json),
        ["git-trouble", workspace] if command.is_empty() => {
            return crate::local::git_trouble(&state_dir, workspace, &mut options, json);
        }
        ["briefing", "stats", workspace] if command.is_empty() => {
            return briefing_stats(&state_dir, workspace, &options, json);
        }
        ["events", "verify"] if command.is_empty() => {
            return events_verify(&state_dir, &options, json);
        }
        ["replay"] if command.is_empty() => return replay(&state_dir, &mut options, json),
        ["conformance", form @ ..] => return conformance(form, &command, &options, json),
        ["tokens"] => return tokens(&mut options, json),
        ["report", kind @ ("ledger" | "touches")] if command.is_empty() => {
            return crate::report::report(kind, &mut options, json);
        }
        ["notify", action] if command.is_empty() => {
            return notify(&state_dir, action, &mut options, json);
        }
        ["websocket", action @ ("token" | "revoke"), name] if command.is_empty() => {
            return websocket(&state_dir, action, name, &options, json);
        }
        ["commit" | "git-hook", ..] => return git(&state_dir, &words, apply, &mut options, json),
        ["ship", branch, commits @ ..] => return ship(branch, commits, apply, &mut options, json),
        ["promote", ..] => return Err(PROMOTE_REMOVED.into()),
        ["catch-up"] => return crate::land::catch_up(&state_dir, apply, &mut options, json),
        ["adopt"] | ["adopt", _] if words.len() == 2 => {
            return adopt(&state_dir, words[1], &mut options, json);
        }
        ["status"] if options.remove("--mine").is_some() => {
            return status_mine(&state_dir, &mut options, json);
        }
        ["land"] if !options.contains_key("--onto") && command.is_empty() => {
            return crate::land::land_commits(&state_dir, &[], &mut options, json);
        }
        ["integrate", "check", workspace, branches @ ..] | ["land", workspace, branches @ ..] => {
            return integrate(
                &state_dir,
                workspace,
                branches,
                (before_command[0] == "land").then_some(apply),
                &command,
                &mut options,
                json,
            );
        }
        _ => {}
    }
    if home_option.is_some() {
        return Err("--home is valid only for `install`, `uninstall`, `doctor` and `hosts`".into());
    }
    if let Some(code) = project_hooks(&words, &state_dir, &mut options, apply)? {
        return Ok(code);
    }
    if apply && !flags.apply {
        return Err(
            "--apply is valid only for `install`, `uninstall`, `hooks install|remove`, `land`, `compact`, `workspace remove` and `graph import`"
                .into(),
        );
    }
    match words.as_slice() {
        words
            if let Some(code) =
                wcp::run(&state_dir, words, command.is_empty(), &mut options, json)? =>
        {
            Ok(code)
        }
        ["live"] => run_live(&state_dir, &options, json),
        ["swarm", rest @ ..] => langspan::cli::swarm(&state_dir, rest, &mut options, json),
        ["dashboard"] => retired_dashboard(options, json),
        ["daemon"] => daemon(state_dir, &options).await,
        ["wcp"] => crate::serve::wcp(state_dir, &options).await,
        ["mcp"] => mcp(state_dir, options).await,
        ["review", rest @ ..] if command.is_empty() => {
            langspan::cli::review(&state_dir, rest, &mut options, json)
        }
        _ => request(state_dir, words, options, symbols, tags, apply, json),
    }
}
