//! Interactive first run. The existing setup planner owns the preview, approval and writes.

use super::{UserHome, guided_plan};
use crate::install::{Vendor, detect};
use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Read, Write};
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

pub(super) fn heading(text: &str) {
    let emphasize = std::io::stdout().is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var_os("TERM").is_some_and(|term| term != "dumb");
    if emphasize {
        println!("\n\x1b[1m{text}\x1b[0m");
    } else {
        println!("\n{text}");
    }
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

fn pick(home: &UserHome, state: &Path) -> Result<Vec<Vendor>, crate::Error> {
    heading("Choose agents");
    if super::found_hosts(home).is_empty() {
        println!("No coding agent detected. You can still select one.");
    }
    for (i, host) in Vendor::ALL.into_iter().enumerate() {
        let report = detect::inspect(host, home, state);
        let label = match report.user_install {
            detect::UserInstall::Current => "Configured",
            detect::UserInstall::Outdated => "Needs update",
            detect::UserInstall::OtherStateDir => "Uses another coordinator",
            detect::UserInstall::Unknown => "Could not read settings",
            _ if host == Vendor::Antigravity => "Choose explicitly",
            _ if report.present == Some(true) => "Detected",
            _ => "Not detected",
        };
        println!("  {}  {:<13} {label}", i + 1, display_name(host));
    }
    println!("Enter names or numbers separated by commas.");
    'prompt: loop {
        let line = answer("Agents (q to quit) > ")?;
        if line.is_empty() || line == "q" {
            return Ok(Vec::new());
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
    println!("  Settings       {settings}");
    println!("  Startup hook   {hook}");
    println!("  MCP briefing   {mcp}");
    println!();
}

fn report(host: Vendor, root: &Path, hook: bool, mcp: bool) {
    connection(
        host,
        "Saved",
        if hook { "Observed" } else { "Waiting" },
        if mcp { "Verified" } else { "Waiting" },
    );
    if mcp {
        println!("Ready to use in this checkout.");
        return;
    }
    if !hook {
        println!("{}", activation(host));
        println!(
            "Start a fresh {} session in this checkout",
            display_name(host)
        );
        println!("  {}", root.display());
        println!("Ask that session to run langspan_brief");
    } else {
        println!(
            "Ask your most recent {} session to run langspan_brief",
            display_name(host)
        );
    }
    println!("with the session ID from the LangSpan startup briefing.");
}

pub fn run(
    home_option: Option<&String>,
    demo: impl FnOnce() -> Result<u8, crate::Error>,
) -> Result<u8, crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    let cwd = std::env::current_dir()?.canonicalize()?;
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    heading("LangSpan setup");
    println!("Connected agents can see who is working on the same files.");
    if let Some(root) = root {
        for host in Vendor::ALL {
            if let Some((hook, mcp)) = crate::setup_connection::progress(&state, root, host.name())
                && detect::inspect(host, &home, &state).user_install == detect::UserInstall::Current
            {
                report(host, root, hook, mcp);
                println!();
            }
        }
    }
    println!("  1  Connect my coding agents\n  2  Try the demo first");
    loop {
        match answer("Choice (q to quit) > ")?.as_str() {
            "2" => return demo(),
            "1" => break,
            "" | "q" => return Ok(0),
            _ => println!("Enter 1 to connect or 2 to try the demo."),
        }
    }
    let mut hosts = pick(&home, &state)?;
    if hosts.contains(&Vendor::ClaudeCode) && plugin_enabled(&home)? {
        heading("Claude Code connection");
        println!("Claude Code already enables the LangSpan plugin.");
        println!("It provides the hooks and MCP server.");
        println!("{}", activation(Vendor::ClaudeCode));
        println!("Start a fresh Claude Code session in your checkout.");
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
    let mut options = BTreeMap::from([("--hosts".into(), names)]);
    if let Some(home) = home_option {
        options.insert("--home".into(), home.clone());
    }
    let files = |host| -> Result<_, crate::Error> {
        let paths = home.files(host);
        let hooks = crate::install::read_bytes(&paths.hooks)?;
        let mcp = crate::install::read_bytes(&paths.mcp)?;
        Ok((hooks, mcp))
    };
    let before = hosts
        .iter()
        .copied()
        .map(files)
        .collect::<Result<Vec<_>, _>>()?;
    if guided_plan(&mut options)? {
        for (host, (old_hooks, old_mcp)) in hosts.into_iter().zip(before) {
            let (hooks, mcp) = files(host)?;
            if host == Vendor::ClaudeCode && mcp.is_none() {
                connection(host, "Hooks saved", "Unchecked", "Needs setup");
                println!("Start Claude Code once to create its MCP settings.");
                println!("Then run langspan again and choose Claude Code.");
            } else {
                verify(host, root, &state, hooks != old_hooks || mcp != old_mcp);
            }
        }
    }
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
        crate::setup_connection::restart(state, root, host.name())
    } else {
        crate::setup_connection::begin(state, root, host.name())
    };
    match attempt {
        Ok(()) => {
            if let Some((hook, mcp)) = crate::setup_connection::progress(state, root, host.name()) {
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
                Some(crate::client::ClientError::Unavailable(_))
            ) {
                println!("Connection verification could not reach the coordinator.");
            } else {
                println!("Connection verification could not start.");
                println!("{error}");
            }
        }
    }
    println!("Run langspan doctor, then reopen this guide.");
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
