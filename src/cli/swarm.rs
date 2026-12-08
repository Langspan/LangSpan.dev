//! The workspace and terminal arguments to the swarm launcher.
use langspan::cli::options::no_unused_options;
use langspan::cli::swarm_workspace as workspace;
use langspan::swarm::{self, StartRequest};
use std::collections::BTreeMap;
use std::path::Path;

const USAGE: &str = "usage: langspan swarm start --lead HOST [--with HOST,...], swarm add --session SESSION --host claude-code --request-id ID, swarm end --session LEAD [--summary TEXT] --request-id ID, swarm attach [SWARM], swarm stop [SWARM] or swarm view [SWARM]";

pub(super) fn run(
    state: &Path,
    words: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    match words {
        ["add"] => return add(state, options, json),
        ["end"] => return end(state, options, json),
        ["start"] => {
            let lead = options
                .remove("--lead")
                .ok_or("swarm start requires --lead HOST")?;
            let with = options.remove("--with").map_or_else(Vec::new, |list| {
                list.split(',').map(str::to_owned).collect()
            });
            no_unused_options(options)?;
            let workspace = workspace(state)?;
            let launched = swarm::start(&StartRequest {
                state_dir: state,
                workspace_id: &workspace.workspace_id,
                root: &workspace.root,
                exe: &std::env::current_exe()?,
                lead: &lead,
                with: &with,
                size: crossterm::terminal::size().unwrap_or((80, 24)),
            })?;
            if let Err(error) = swarm::save_choice(state, &swarm::Choice { lead, with }) {
                eprintln!("Could not remember the swarm size: {error}");
            }
            if json {
                println!("{}", serde_json::to_string(&launched)?);
            } else {
                for notice in &launched.notices {
                    eprintln!("{notice}");
                }
                println!(
                    "Started swarm {} with {} agent(s).",
                    launched.swarm_id,
                    launched.members.len()
                );
                show_return(state, &workspace.workspace_id, Some(&launched.swarm_id))?;
            }
        }
        ["attach", id @ ..] if id.len() <= 1 => {
            no_unused_options(options)?;
            if json {
                return Err("swarm attach uses your terminal; omit --json".into());
            }
            show_return(state, &workspace(state)?.workspace_id, id.first().copied())?;
        }
        ["stop", id @ ..] if id.len() <= 1 => {
            no_unused_options(options)?;
            let stopped =
                swarm::stop_selected(state, &workspace(state)?.workspace_id, id.first().copied())?;
            if json {
                println!("{}", serde_json::to_string(&stopped)?);
            } else {
                println!(
                    "Stopped swarm {}. Closed {} pane(s).",
                    stopped.swarm_id,
                    stopped.killed.len()
                );
                if !stopped.left.is_empty() {
                    println!("Panes left open: {}", stopped.left.join(", "));
                }
            }
        }
        ["view", id @ ..] if id.len() <= 1 => {
            no_unused_options(options)?;
            if json {
                return Err("swarm view needs an interactive terminal; omit --json".into());
            }
            return langspan::cli::live::swarm(state, id.first().copied());
        }
        _ => return Err(USAGE.into()),
    }
    Ok(0)
}

fn end(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let by = options
        .remove("--session")
        .ok_or("swarm end requires --session LEAD")?;
    let id = options
        .remove("--request-id")
        .ok_or("swarm end requires --request-id ID")?;
    let summary = options.remove("--summary");
    no_unused_options(options)?;
    let swarm_id = std::env::var("LANGSPAN_SWARM")
        .map_err(|_| "Run swarm end from the joined lead's pane.")?;
    let request = langspan::protocol::Request::new(
        id,
        langspan_core::Command::SwarmEnd {
            swarm_id: swarm_id.clone(),
            by: Some(by.into()),
            confirmed: false,
            summary,
        },
    );
    let response = langspan::ipc::client::call(state, &request)?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else {
        println!("Ended swarm {swarm_id}. Its panes are open for review.");
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn add(
    state: &Path,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let by = options
        .remove("--session")
        .ok_or("swarm add requires --session SESSION")?;
    let host = options
        .remove("--host")
        .ok_or("swarm add requires --host claude-code")?;
    let id = options
        .remove("--request-id")
        .ok_or("swarm add requires --request-id ID")?;
    no_unused_options(options)?;
    let swarm_id = std::env::var("LANGSPAN_SWARM")
        .map_err(|_| "Run swarm add from the joined lead's pane.")?;
    let session_id = swarm::prepare_added_session(
        state,
        &workspace(state)?.workspace_id,
        &swarm_id,
        &host,
        &id,
    )?;
    let request = langspan::protocol::Request::new(
        id,
        langspan_core::Command::SwarmAdd {
            swarm_id,
            by: by.into(),
            host,
            session_id: session_id.clone(),
        },
    );
    let response = langspan::ipc::client::call(state, &request)?;
    if json {
        println!("{}", serde_json::to_string(&response)?);
    } else if let langspan_core::Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    } else if let langspan_core::Outcome::Swarm { swarm } = &response.outcome {
        let member = swarm
            .members
            .iter()
            .find(|m| m.reservation.session_id == session_id)
            .ok_or("The coordinator did not return the requested member.")?;
        println!(
            "Requested {} in swarm {}.",
            member.reservation.name, swarm.swarm_id
        );
    } else {
        langspan::cli::render::print_human(&response, state)?;
    }
    Ok(u8::from(matches!(
        response.outcome,
        langspan_core::Outcome::Error { .. }
    )))
}

fn show_return(state: &Path, workspace: &str, id: Option<&str>) -> Result<(), langspan::Error> {
    if let Some(destination) = swarm::return_to_swarm(state, workspace, id)? {
        println!("{destination}");
    }
    Ok(())
}
