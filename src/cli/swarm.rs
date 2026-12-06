//! The workspace and terminal arguments to the swarm launcher.
use langspan::cli::options::no_unused_options;
use langspan::cli::swarm_workspace as workspace;
use langspan::swarm::{self, StartRequest};
use std::collections::BTreeMap;
use std::path::Path;

const USAGE: &str = "usage: langspan swarm start --lead HOST [--with HOST,...], swarm attach [SWARM], swarm stop or swarm view [SWARM]";

pub(super) fn run(
    state: &Path,
    words: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    match words {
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
        ["stop"] => {
            no_unused_options(options)?;
            let stopped = swarm::stop(state, &workspace(state)?.workspace_id)?;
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

fn show_return(state: &Path, workspace: &str, id: Option<&str>) -> Result<(), langspan::Error> {
    if let Some(destination) = swarm::return_to_swarm(state, workspace, id)? {
        println!("{destination}");
    }
    Ok(())
}
