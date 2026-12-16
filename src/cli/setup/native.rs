use super::UserHome;
use crate::cli::setup::inline;
use std::path::PathBuf;

pub fn open_workspace(home_option: Option<&String>) -> Result<u8, crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    if cfg!(unix)
        && let Some((workspace, runs)) = swarms_to_return_to(&state)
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
    crate::cli::setup::front::open(&home, &state)
}

fn swarms_to_return_to(state: &std::path::Path) -> Option<(crate::hook::Config, Vec<String>)> {
    let asked = crate::protocol::Request::new("read", langspan_core::Command::Version);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(300);
    crate::ipc::client::call_until(state, &asked, deadline).ok()?;
    let workspace = crate::cli::swarm_workspace(state).ok()?;
    let runs = crate::swarm::review_runs(state, &workspace.workspace_id).ok()?;
    Some((workspace, runs))
}
