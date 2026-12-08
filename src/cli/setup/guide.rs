//! Interactive first run. The existing setup planner owns the preview, approval and writes.

use super::{UserHome, brand, setup_plan};
#[path = "native.rs"]
mod native;
pub use native::interactive;
#[path = "repository.rs"]
mod repository;
use crate::{install::Vendor, install::user_install::detect};
pub(super) use brand::heading;
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

fn answer(prompt: &str) -> Result<Option<String>, crate::Error> {
    Ok(input(prompt, 256)?.map(|line| line.to_ascii_lowercase()))
}

fn input(prompt: &str, limit: usize) -> Result<Option<String>, crate::Error> {
    print!("{}", brand::literal(prompt));
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .take(limit as u64)
        .read_line(&mut line)?;
    if line.len() == limit || !line.ends_with('\n') {
        return Ok(None);
    }
    Ok(Some(line.trim().to_owned()))
}

pub(super) fn display_name(host: Vendor) -> &'static str {
    match host {
        Vendor::ClaudeCode => "Claude Code",
        Vendor::Codex => "Codex",
        Vendor::Cursor => "Cursor",
        Vendor::Antigravity => "Antigravity",
        Vendor::Gemini => "Gemini CLI",
        Vendor::Hermes => "Hermes",
    }
}

/// Whether LangSpan is set up for this agent on this computer: through the
/// Claude Code plugin, or through user settings for this coordinator. Saved
/// settings count before the connection is verified.
fn connected(host: Vendor, report: &detect::HostReport, claude_plugin: bool) -> bool {
    host == Vendor::ClaudeCode && claude_plugin
        || report.user_install == detect::UserInstall::Current
}

fn host_status(host: Vendor, report: &detect::HostReport, claude_plugin: bool) -> &'static str {
    match report.user_install {
        _ if host == Vendor::ClaudeCode && claude_plugin => "Plugin installed",
        _ if connected(host, report, claude_plugin) => "Configured",
        detect::UserInstall::Outdated => "Needs update",
        detect::UserInstall::OtherStateDir => "Uses another coordinator",
        detect::UserInstall::Unknown => "Could not read settings",
        _ if report.present == Some(true) => "Detected",
        _ => "Not detected",
    }
}

fn pick(
    reports: &[(Vendor, detect::HostReport)],
    claude_plugin: bool,
    hermes: bool,
) -> Result<Vec<Vendor>, crate::Error> {
    heading("Choose agents");
    for (i, (host, report)) in reports.iter().enumerate() {
        let label = host_status(*host, report, claude_plugin);
        println!(
            "  {}  {:<13} {}",
            i + 1,
            display_name(*host),
            brand::status(label)
        );
    }
    if hermes {
        println!("  h  Set up Hermes profile hooks");
    }
    'prompt: loop {
        let Some(line) = answer("Names or numbers, comma-separated (q to quit) > ")? else {
            return Ok(Vec::new());
        };
        if line.is_empty() || line == "q" {
            return Ok(Vec::new());
        }
        if hermes && line == "h" {
            return Ok(vec![Vendor::Hermes]);
        }
        let mut picked = Vec::new();
        for name in line.split(',').map(str::trim) {
            let host = Vendor::ALL.into_iter().enumerate().find(|(i, host)| {
                name == (i + 1).to_string()
                    || name == host.name()
                    || name.eq_ignore_ascii_case(display_name(*host))
            });
            let Some((_, host)) = host else {
                println!("Unknown agent {name:?}. Enter your selection again.");
                continue 'prompt;
            };
            if !picked.contains(&host) {
                picked.push(host);
            }
        }
        return Ok(picked);
    }
}

fn activation(host: Vendor) -> &'static str {
    match host {
        Vendor::Codex => "Open /hooks in Codex and trust the LangSpan hooks.",
        Vendor::Cursor => "Approve the LangSpan MCP server in Cursor's MCP settings.",
        Vendor::ClaudeCode => "Review LangSpan in Claude Code with /hooks and /mcp.",
        _ => "Review /hooks and the MCP server list in the Antigravity CLI.",
    }
}

fn connection(host: Vendor, settings: &str, hook: &str, mcp: &str) {
    heading(&format!("{} connection", display_name(host)));
    // One row per state, so the difference between saved, observed and
    // verified is visible at a glance and as words without color.
    for (label, state) in [
        ("Settings", settings),
        ("Startup hook", hook),
        ("MCP briefing", mcp),
    ] {
        let mark = match state {
            "Saved" | "Observed" | "Verified" => brand::glyph("✓", "[ok]"),
            "Waiting" => brand::glyph("◌", "[..]"),
            _ => brand::glyph("○", "[  ]"),
        };
        println!("  {mark} {label:<12} {}", brand::status(state));
    }
}

/// One line for each state that changed since the connection was shown, so a
/// receipt adds a tick instead of repeating the whole block.
fn connection_changes(host: Vendor, before: (bool, bool), hook: bool, mcp: bool) {
    for (was, now, label, word) in [
        (before.0, hook, "Startup hook", "Observed"),
        (before.1, mcp, "MCP briefing", "Verified"),
    ] {
        if now && !was {
            let tick = brand::glyph("✓", "[ok]");
            println!("  {tick} {label:<12} {}", brand::status(word));
        }
    }
    if hook && mcp {
        println!(
            "\n  {} is connected. Run langspan to watch this checkout.\n",
            display_name(host)
        );
    }
}

fn report(host: Vendor, root: &Path, hook: bool, mcp: bool) {
    connection(
        host,
        "Saved",
        if hook { "Observed" } else { "Waiting" },
        if mcp { "Verified" } else { "Waiting" },
    );
    if mcp {
        println!(
            "\n  {} is connected. Run langspan to watch this checkout.",
            display_name(host)
        );
        println!();
        return;
    }
    // The next steps, numbered in the order the developer does them.
    println!();
    let mut step = 0;
    let mut next = |text: String| {
        step += 1;
        println!("  {step}. {text}");
    };
    if !hook {
        next(format!(
            "Start a fresh {} session in this checkout:",
            display_name(host)
        ));
        println!("       {}", brand::literal(root.display()));
    } else {
        next(format!("In your current {} session,", display_name(host)));
    }
    next(
        "Ask it: \"Use langspan_brief with your startup session ID. Who is working here?\"".into(),
    );
    next(activation(host).into());
}

pub fn run(home_option: Option<&String>) -> Result<u8, crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    let cwd = std::env::current_dir()?.canonicalize()?;
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    let hermes = super::hermes_guide::available(&home);
    let reports = Vendor::ALL.map(|host| (host, detect::inspect(host, &home, &state)));
    let claude = ClaudeSetup::inspect(&home);
    let claude_plugin = claude.as_ref().is_ok_and(|settings| settings.plugin);
    brand::intro(true)?;
    println!("Connected agents can see who is working on the same files.");
    swarm_requirement(&state);
    let mut verified = 0;
    for (host, status) in &reports {
        if *host == Vendor::ClaudeCode && claude_plugin {
            println!("Claude Code already enables the LangSpan plugin.");
        } else if status.user_install == detect::UserInstall::Current {
            if let Some((hook, mcp)) = root.and_then(|root| {
                crate::install::setup_connection::progress(&state, root, host.name())
            }) {
                connection(
                    *host,
                    "Saved",
                    if hook { "Observed" } else { "Waiting" },
                    if mcp { "Verified" } else { "Waiting" },
                );
                if mcp {
                    verified += 1;
                }
            } else {
                println!("{} already has LangSpan settings.", display_name(*host));
            }
        }
    }
    let recommended: Vec<_> = reports
        .iter()
        .filter(|(host, report)| {
            report.next_step.is_some()
                && (*host != Vendor::ClaudeCode
                    || claude.as_ref().is_ok_and(|settings| !settings.plugin))
        })
        .map(|(host, _)| *host)
        .collect();
    let offer_status_line = recommended.contains(&Vendor::ClaudeCode)
        && claude
            .as_ref()
            .is_ok_and(|settings| settings.offer_status_line);
    let (mut hosts, mut add_status_line) = if recommended.is_empty() {
        let detected = reports
            .iter()
            .filter(|(_, report)| report.present != Some(false))
            .count();
        if verified > 0 && verified == detected {
            println!("To review this checkout's landing policy, run langspan setup repository.");
            println!("To add another agent later, run langspan setup --hosts NAME.");
            return finish(&state, None);
        }
        if detected == 0 && !hermes {
            println!("No coding agent detected. You can still select one.");
        }
        (pick(&reports, claude_plugin, hermes)?, false)
    } else {
        let names = recommended
            .iter()
            .map(|host| display_name(*host))
            .collect::<Vec<_>>();
        let names = match names.split_last() {
            Some((last, others)) if !others.is_empty() => {
                format!("{} and {last}", others.join(", "))
            }
            _ => names.join(""),
        };
        println!("  {}  Set up {names} (detected here)", brand::primary("1"));
        if offer_status_line {
            println!("     Includes LangSpan's Claude Code status line.");
        }
        println!("  2  Choose agents myself");
        if hermes {
            println!("  h  Set up Hermes profile hooks");
        }
        loop {
            let Some(choice) = answer("Choice [1] (q to quit) > ")? else {
                return Ok(0);
            };
            match choice.as_str() {
                "q" => return Ok(0),
                "h" if hermes => break (vec![Vendor::Hermes], false),
                "2" => break (pick(&reports, claude_plugin, hermes)?, false),
                "" | "1" => break (recommended, offer_status_line),
                _ => println!(
                    "Enter 1 to set up the detected agents, 2 to choose agents, or q to quit."
                ),
            }
        }
    };
    if hosts == [Vendor::Hermes] {
        return if super::hermes_guide::run(&home, &state)? {
            finish(&state, root)
        } else {
            Ok(0)
        };
    }
    if hosts.contains(&Vendor::ClaudeCode) {
        let current = ClaudeSetup::inspect(&home)?;
        add_status_line &= current.offer_status_line;
        if current.plugin {
            if !claude_plugin {
                println!("Claude Code already enables the LangSpan plugin.");
                println!("{}", activation(Vendor::ClaudeCode));
            }
            println!("Use the plugin in a fresh Claude Code session in your checkout.");
            hosts.retain(|host| *host != Vendor::ClaudeCode);
        }
    }
    if hosts.is_empty() {
        return Ok(0);
    }
    apply_hosts(&home, &state, root, home_option, hosts, add_status_line)
}

fn swarm_requirement(state: &Path) {
    #[cfg(unix)]
    if let Err(error) = crate::tmux::Tmux::detect(state) {
        println!("Claude Code swarms: {error}");
    }
    #[cfg(not(unix))]
    let _ = state;
}

fn apply_hosts(
    home: &UserHome,
    state: &Path,
    root: Option<&Path>,
    home_option: Option<&String>,
    hosts: Vec<Vendor>,
    add_status_line: bool,
) -> Result<u8, crate::Error> {
    if let (super::PlanResult::Applied, before) = plan_hosts(
        home,
        home_option,
        &hosts,
        add_status_line,
        super::Guide::Plain,
    )? {
        for (host, (old_hooks, old_mcp)) in hosts.into_iter().zip(before) {
            let (hooks, mcp) = host_files(home, host)?;
            if host == Vendor::ClaudeCode && mcp.is_none() {
                connection(host, "Hooks saved", "Unchecked", "Needs setup");
                println!("Start Claude Code once to create its MCP settings.");
                println!("Then run langspan again and choose Claude Code.");
            } else {
                verify(host, root, state, hooks != old_hooks || mcp != old_mcp);
            }
        }
        return finish(state, root);
    }
    Ok(0)
}

fn plan_hosts(
    home: &UserHome,
    home_option: Option<&String>,
    hosts: &[Vendor],
    add_status_line: bool,
    guide: super::Guide,
) -> Result<(super::PlanResult, Vec<HostFiles>), crate::Error> {
    let names = hosts
        .iter()
        .map(|host| host.name())
        .collect::<Vec<_>>()
        .join(",");
    let mut options = BTreeMap::from([("--hosts".into(), names)]);
    if add_status_line {
        options.insert("--statusline".into(), "on".into());
    }
    if let Some(home) = home_option {
        options.insert("--home".into(), home.clone());
    }
    let before = hosts
        .iter()
        .copied()
        .map(|host| host_files(home, host))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((setup_plan(&mut options, false, Some(guide))?, before))
}

type HostFiles = (Option<Vec<u8>>, Option<Vec<u8>>);
fn host_files(home: &UserHome, host: Vendor) -> Result<HostFiles, crate::Error> {
    let paths = home.files(host);
    Ok((
        crate::fs::settings_file::read_bytes(&paths.hooks)?,
        crate::fs::settings_file::read_bytes(&paths.mcp)?,
    ))
}

/// Review or configure this repository without repeating host setup.
pub fn setup_repository() -> Result<u8, crate::Error> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("Run langspan setup repository in an interactive terminal.".into());
    }
    let cwd = std::env::current_dir()?;
    let root = crate::git::identity(
        &cwd,
        std::time::Instant::now() + std::time::Duration::from_secs(2),
    )
    .map_err(|error| format!("Run langspan setup repository in a Git checkout. {error}"))?
    .root;
    match repository::offer(&root) {
        Err(e) if end_of_input(&e) => Ok(0),
        result => result.map(|()| 0),
    }
}

fn end_of_input(error: &crate::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)
}

fn finish(state: &Path, checkout: Option<&Path>) -> Result<u8, crate::Error> {
    if let Some(root) = checkout
        && let Err(error) = repository::offer(root)
    {
        // A terminal Ctrl-D ends this run; a second prompt would wait for a second Ctrl-D.
        if end_of_input(&error) {
            return Ok(0);
        }
        println!("Repository setup stopped. {}", brand::literal(error));
    }
    super::offer_live(state)?;
    Ok(0)
}

fn verify(host: Vendor, root: Option<&Path>, state: &Path, changed: bool) {
    let Some(root) = root else {
        connection(host, "Saved", "Unchecked", "Unchecked");
        println!("{}", activation(host));
        println!("To verify, run langspan in your Git checkout");
        println!("and choose {}.", display_name(host));
        return;
    };
    let attempt = if changed {
        crate::install::setup_connection::restart(state, root, host.name())
    } else {
        crate::install::setup_connection::begin(state, root, host.name())
    };
    match attempt {
        Ok(()) => {
            if let Some((hook, mcp)) =
                crate::install::setup_connection::progress(state, root, host.name())
            {
                report(host, root, hook, mcp);
                return;
            }
            connection(host, "Saved", "Unchecked", "Unchecked");
            println!("Could not read the verification record.");
        }
        Err(error) => {
            connection(host, "Saved", "Unchecked", "Unchecked");
            if matches!(
                error.downcast_ref(),
                Some(crate::ipc::client::ClientError::Unavailable(_))
            ) {
                println!("Connection verification could not reach the coordinator.");
            } else {
                println!("Connection verification could not start.");
                println!("{}", brand::literal(error));
            }
        }
    }
    println!("Run langspan doctor, then reopen this guide.");
}

struct ClaudeSetup {
    plugin: bool,
    offer_status_line: bool,
}

impl ClaudeSetup {
    fn inspect(home: &UserHome) -> Result<Self, crate::Error> {
        let files = home.files(Vendor::ClaudeCode);
        let settings = crate::install::read(&files.hooks)?;
        let plugin = settings.as_ref().is_some_and(|settings| {
            settings
                .pointer("/enabledPlugins/langspan@langspan")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
        });
        let offer_status_line = !plugin
            && files.mcp.is_file()
            && settings
                .as_ref()
                .and_then(|settings| settings.get("statusLine"))
                .is_none_or(crate::install::user_install::is_langspan_status_line);
        Ok(Self {
            plugin,
            offer_status_line,
        })
    }
}
