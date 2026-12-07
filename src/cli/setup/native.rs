//! Onboarding in the current terminal, using the same install plan as plain setup.
use super::{
    ClaudeSetup, UserHome, Vendor, brand, connection_changes, detect, display_name, host_files,
    plan_hosts, report, repository, verify,
};
use crate::cli::setup::{Guide, PlanResult, hermes_guide, inline, offer_dashboard};
use std::path::{Path, PathBuf};

/// The setup guide. With `front_door`, what a bare `langspan` opens: the
/// terminal interface on a machine where an agent is set up (by `langspan
/// setup` or the Claude Code plugin), otherwise the setup guide, whose
/// finished setup opens the interface instead of asking what to do next.
pub fn interactive(home_option: Option<&String>, front_door: bool) -> Result<u8, crate::Error> {
    if front_door {
        let home = UserHome::new(home_option.map(PathBuf::from))?;
        let state = std::path::absolute(home.state_dir(None))?;
        if cfg!(unix)
            && let Ok(workspace) = crate::cli::swarm_workspace(&state)
            && let Ok(runs) = crate::swarm::review_runs(&state, &workspace.workspace_id)
            && !runs.is_empty()
        {
            let labels: Vec<_> = runs
                .iter()
                .map(|id| format!("Return to swarm {id}"))
                .collect();
            let choices: Vec<_> = labels
                .iter()
                .map(String::as_str)
                .chain(["Open LangSpan"])
                .collect();
            match inline::choice("This workspace", &choices)? {
                Some(i) if let Some(id) = runs.get(i) => {
                    if let Some(command) =
                        crate::swarm::return_to_swarm(&state, &workspace.workspace_id, Some(id))?
                    {
                        println!("{command}");
                    }
                    return Ok(0);
                }
                None => return Ok(0),
                _ => {}
            }
        }
        let plugin = ClaudeSetup::inspect(&home).is_ok_and(|claude| claude.plugin);
        let set_up = Vendor::ALL
            .into_iter()
            .any(|host| super::connected(host, &detect::inspect(host, &home, &state), plugin));
        if set_up {
            return crate::cli::live::run(&state);
        }
    }
    run(home_option, front_door).map_err(|error| brand::literal(error).into())
}

fn run(home_option: Option<&String>, land: bool) -> Result<u8, crate::Error> {
    // A terminal too small for the inline guide is too small for the
    // interface too: the plain guide offers it instead.
    if !inline::supported() {
        return super::run(home_option);
    }
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    let cwd = std::env::current_dir()?.canonicalize()?;
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    let reports = Vendor::ALL.map(|host| (host, detect::inspect(host, &home, &state)));
    let claude = ClaudeSetup::inspect(&home);
    let plugin = claude.as_ref().is_ok_and(|config| config.plugin);
    // The mark opens every run with room for it, drawn a row at a time only
    // the first time on this computer; a short terminal gets one line.
    if !brand::room_for_mark() {
        brand::mark_line("Connect agents to this checkout.");
    } else {
        brand::intro(!state.exists())?;
        println!("Connect your coding agents to see who is working in this checkout.");
    }
    super::swarm_requirement(&state);
    if let Some(result) = resume(&home, &state, root, &reports)? {
        return Ok(result);
    }
    let mut labels = reports
        .iter()
        .map(|(host, report)| {
            let status = super::host_status(*host, report, plugin);
            format!("{:<14} {status}", display_name(*host))
        })
        .collect::<Vec<_>>();
    let mut selected = reports
        .iter()
        .map(|(host, r)| {
            r.next_step.is_some()
                && (*host != Vendor::ClaudeCode || claude.as_ref().is_ok_and(|c| !c.plugin))
        })
        .collect::<Vec<_>>();
    if hermes_guide::available(&home) {
        labels.push("Hermes         Profile hooks".into());
        selected.push(false);
    }
    loop {
        inline::step(1, 3);
        if inline::menu(
            "Choose agents",
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
            Some(&mut selected),
            false,
            None,
        )?
        .selected()
        .is_none()
        {
            return Ok(0);
        }
        let hosts = reports
            .iter()
            .zip(&selected)
            .filter(|((host, _), enabled)| **enabled && !(*host == Vendor::ClaudeCode && plugin))
            .map(|((host, _), _)| *host)
            .collect::<Vec<_>>();
        if plugin && selected[0] {
            println!(
                "Claude Code already enables the LangSpan plugin. Open a fresh Claude Code session."
            );
        }
        if !hosts.is_empty() {
            let status_line = hosts.contains(&Vendor::ClaudeCode)
                && claude
                    .as_ref()
                    .map_err(|e| e.to_string())?
                    .offer_status_line;
            inline::step(2, 3);
            let (decision, before) =
                plan_hosts(&home, home_option, &hosts, status_line, Guide::Inline)?;
            match decision {
                PlanResult::Back => continue,
                PlanResult::Cancelled => return Ok(0),
                PlanResult::Applied => {}
            }
            // Establish all baselines before the owner opens the first fresh agent session.
            for (&host, old) in hosts.iter().zip(before) {
                let now = host_files(&home, host)?;
                if host == Vendor::ClaudeCode && now.1.is_none() {
                    continue;
                }
                if let Some(root) = root {
                    let start = if old != now {
                        crate::install::setup_connection::restart
                    } else {
                        crate::install::setup_connection::begin
                    };
                    if let Err(error) = start(&state, root, host.name()) {
                        println!(
                            "{} settings saved. Connection verification could not start: {}",
                            display_name(host),
                            brand::literal(error)
                        );
                    }
                }
            }
            for host in hosts {
                if host == Vendor::ClaudeCode && host_files(&home, host)?.1.is_none() {
                    println!(
                        "Claude Code hooks saved. Start Claude Code once to create its MCP settings, then run setup again."
                    );
                } else if !connect(host, root, &state)? {
                    return Ok(0);
                }
            }
        }
        break;
    }
    if selected.get(reports.len()) == Some(&true) {
        hermes_guide::run(&home, &state)?;
    }
    if land {
        return crate::cli::live::run(&state);
    }
    finish(&home, root, &state)
}

/// Resume only receipts from the active checkout and the currently configured host.
fn resume(
    home: &UserHome,
    state: &Path,
    root: Option<&Path>,
    reports: &[(Vendor, detect::HostReport)],
) -> Result<Option<u8>, crate::Error> {
    let mut resume = Vec::new();
    if let Some(root) = root {
        for (host, status) in reports {
            if status.user_install == detect::UserInstall::Current
                && let Some(progress) =
                    crate::install::setup_connection::progress(state, root, host.name())
            {
                resume.push((*host, progress));
            }
        }
    }
    if !resume.is_empty() {
        inline::no_step();
        let pending = resume
            .iter()
            .filter(|(_, (hook, mcp))| !hook || !mcp)
            .map(|(host, _)| *host)
            .collect::<Vec<_>>();
        if pending.is_empty() {
            println!(
                "{} verified in this checkout.",
                resume
                    .iter()
                    .map(|(host, _)| display_name(*host))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        let action = if pending.is_empty() {
            "Open LangSpan".to_owned()
        } else {
            format!("Continue connecting {}", display_name(pending[0]))
        };
        match inline::choice(
            "Your connections",
            &[&action, "Choose agents", "More actions", "Done"],
        )? {
            Some(0) if pending.is_empty() => return crate::cli::live::run(state).map(Some),
            Some(0) => {
                for host in pending {
                    if !connect(host, root, state)? {
                        return Ok(Some(0));
                    }
                }
                return finish(home, root, state).map(Some);
            }
            Some(1) => {}
            Some(2) => return more(home, root, state).map(Some),
            _ => return Ok(Some(0)),
        }
    }
    Ok(None)
}

fn connect(host: Vendor, root: Option<&Path>, state: &Path) -> Result<bool, crate::Error> {
    inline::step(3, 3);
    let Some(root) = root else {
        verify(host, None, state, false);
        return Ok(true);
    };
    let mut shown = None;
    loop {
        let progress = crate::install::setup_connection::progress(state, root, host.name());
        if let Some((hook, mcp)) = progress {
            match shown {
                None => report(host, root, hook, mcp),
                Some(before) => connection_changes(host, before, hook, mcp),
            }
            shown = Some((hook, mcp));
            if hook && mcp {
                return Ok(true);
            }
        } else {
            println!(
                "{} settings saved. Verification unavailable. Run langspan doctor.",
                display_name(host)
            );
            return Ok(true);
        }
        match inline::menu(
            "Waiting for the agent",
            &["Continue setup", "Exit and resume later"],
            None,
            false,
            Some(&|| {
                crate::install::setup_connection::progress(state, root, host.name()) != progress
            }),
        )? {
            inline::Answer::Changed => {}
            inline::Answer::Selected(0) => return Ok(true),
            _ => return Ok(false),
        }
    }
}

fn finish(home: &UserHome, root: Option<&Path>, state: &Path) -> Result<u8, crate::Error> {
    inline::no_step();
    match inline::choice("Setup", &["Open LangSpan", "More actions", "Done"])? {
        Some(0) => crate::cli::live::run(state),
        Some(1) => more(home, root, state),
        _ => Ok(0),
    }
}

fn more(home: &UserHome, root: Option<&Path>, state: &Path) -> Result<u8, crate::Error> {
    match inline::choice(
        "More actions",
        &["Open browser dashboard", "Review repository policy", "Done"],
    )? {
        Some(0) => offer_dashboard(home, state)?,
        Some(1) if let Some(root) = root => repository::offer(root)?,
        Some(1) => println!("Run langspan setup repository in a Git checkout."),
        _ => {}
    }
    Ok(0)
}
