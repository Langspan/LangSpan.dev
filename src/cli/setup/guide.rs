//! Interactive first run. The existing setup planner owns the preview, approval and writes.

use super::{UserHome, setup_plan};
use crate::install::{Vendor, detect};
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};

fn answer(prompt: &str) -> Result<String, crate::Error> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().take(256).read_line(&mut line)?;
    if line.len() == 256 || (!line.is_empty() && !line.ends_with('\n')) {
        return Ok(String::new());
    }
    Ok(line.trim().to_ascii_lowercase())
}

fn pick(home: &UserHome, state: &Path) -> Result<Vec<Vendor>, crate::Error> {
    if super::found_hosts(home).is_empty() {
        println!(
            "No coding agent detected. Choose the agent you plan to use, or run langspan demo."
        );
    }
    println!("Which coding agents do you use?");
    for (i, host) in Vendor::ALL.into_iter().enumerate() {
        let report = detect::inspect(host, home, state);
        let label = if report.user_install == detect::UserInstall::Current {
            "configured"
        } else if host == Vendor::Antigravity {
            "select explicitly"
        } else if report.present == Some(true) {
            "detected"
        } else {
            "not detected"
        };
        println!("  {}. {} ({label})", i + 1, host.name());
    }
    let line = answer("Enter names or numbers separated by commas, or q to leave: ")?;
    let mut hosts = Vec::new();
    if line.is_empty() || line == "q" {
        return Ok(hosts);
    }
    for name in line.split(',').map(str::trim) {
        let host = Vendor::ALL
            .into_iter()
            .enumerate()
            .find(|(i, host)| name == host.name() || name == (i + 1).to_string())
            .map(|(_, host)| host)
            .ok_or_else(|| {
                format!("unknown selection {name:?}; run langspan and choose a listed agent")
            })?;
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    Ok(hosts)
}

fn activation(host: Vendor) -> &'static str {
    match host {
        Vendor::Codex => "Open /hooks in Codex and trust the LangSpan hooks.",
        Vendor::Cursor => "Approve the LangSpan MCP server in Cursor's MCP settings.",
        Vendor::ClaudeCode => "Open /hooks and /mcp in Claude Code and review LangSpan.",
        _ => {
            "Open /hooks in the Antigravity CLI to check the hooks, then open its MCP server list."
        }
    }
}

fn report(host: Vendor, state: &Path, root: &Path) {
    let (hook, mcp) =
        crate::setup_connection::progress(state, root, host.name()).unwrap_or_default();
    println!("{}: configuration written.", host.name());
    println!(
        "Hook observed in this checkout: {}.",
        if hook { "yes" } else { "pending" }
    );
    println!("MCP verified: {}.", if mcp { "yes" } else { "pending" });
    if !hook || !mcp {
        println!("{}", activation(host));
        println!(
            "Start a fresh {} session in {}. Ask: Use langspan_brief with the session ID in your LangSpan briefing. Who is working here?",
            host.name(),
            root.display()
        );
    }
}

pub fn run(
    home_option: Option<&String>,
    demo: impl FnOnce() -> Result<u8, crate::Error>,
) -> Result<u8, crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    let cwd = std::env::current_dir()?.canonicalize()?;
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    if let Some(root) = root {
        for host in Vendor::ALL {
            if crate::setup_connection::progress(&state, root, host.name()).is_some()
                && detect::inspect(host, &home, &state).user_install == detect::UserInstall::Current
            {
                report(host, &state, root);
            }
        }
    }
    println!("1. Connect my coding agents\n2. Try the demo first");
    match answer("Choose 1 or 2, or q to leave: ")?.as_str() {
        "2" => return demo(),
        "1" => {}
        "" | "q" => return Ok(0),
        _ => return Err("unknown choice; run langspan and choose 1 or 2".into()),
    }
    let mut hosts = pick(&home, &state)?;
    if hosts.contains(&Vendor::ClaudeCode) && plugin_enabled(&home)? {
        println!(
            "Claude Code already enables the LangSpan plugin. It supplies hooks and MCP. Skipping the Claude Code file install."
        );
        println!("{}", activation(Vendor::ClaudeCode));
        println!(
            "Open a fresh Claude Code session in your checkout and ask LangSpan who is working there."
        );
        hosts.retain(|host| *host != Vendor::ClaudeCode);
    }
    if hosts.is_empty() {
        return Ok(0);
    }
    let names = hosts
        .iter()
        .map(|host| host.name())
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "For {names}, hooks deliver peer briefings and check supported edits. MCP tools include langspan_status and langspan_brief."
    );
    if hosts.contains(&Vendor::ClaudeCode) && !home.files(Vendor::ClaudeCode).mcp.is_file() {
        println!(
            "Start Claude Code once to create its MCP settings, then run langspan again and select claude-code."
        );
    }
    let mut options = BTreeMap::from([("--hosts".into(), names)]);
    if let Some(home) = home_option {
        options.insert("--home".into(), home.clone());
    }
    let files = |host| {
        let paths = home.files(host);
        [paths.hooks, paths.mcp]
            .map(|path| crate::install::read_bytes(&path))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
    };
    let before = hosts
        .iter()
        .copied()
        .map(files)
        .collect::<Result<Vec<_>, _>>()?;
    if setup_plan(&mut options, false)? {
        for (host, previous) in hosts.into_iter().zip(before) {
            if let Some(root) = root {
                let verification = if files(host)? == previous {
                    crate::setup_connection::begin(&state, root, host.name())
                } else {
                    crate::setup_connection::restart(&state, root, host.name())
                };
                match verification {
                    Ok(()) => report(host, &state, root),
                    Err(error) => println!(
                        "{}: configuration written. Hook and MCP verification pending: {error}. Run langspan doctor, then launch langspan again in this checkout and select {}.",
                        host.name(),
                        host.name()
                    ),
                }
            } else {
                println!(
                    "{}: configuration written. {}",
                    host.name(),
                    activation(host)
                );
                println!(
                    "In your checkout, run langspan and select {} to start connection verification.",
                    host.name()
                );
            }
        }
    }
    Ok(0)
}

fn plugin_enabled(home: &UserHome) -> Result<bool, crate::Error> {
    let path = home.files(Vendor::ClaudeCode).hooks;
    Ok(crate::install::read(&path)?.is_some_and(|settings| {
        settings
            .pointer("/enabledPlugins/langspan@langspan")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
    }))
}
