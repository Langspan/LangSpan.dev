use super::UserHome;
use crate::cli::setup::inline;
use std::path::PathBuf;

pub fn open_workspace(home_option: Option<&String>) -> Result<u8, crate::Error> {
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
    crate::cli::setup::front::open(&home, &state)
}
