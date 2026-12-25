#[cfg(unix)]
mod authors;
mod checkout;
#[cfg(unix)]
mod clone;
pub mod commit_gate;
mod commits;
#[cfg(unix)]
pub(crate) mod consent;
mod disk;
#[cfg(unix)]
mod folder_move;
#[cfg(unix)]
mod found_check;
mod gate_log;
#[cfg(unix)]
mod held;
#[cfg(unix)]
mod included;
#[cfg(unix)]
mod line;
#[cfg(unix)]
mod line_keeper;
#[cfg(unix)]
mod own_folder;
mod share;
#[cfg(unix)]
pub use commits::land_commits;
#[cfg(unix)]
pub(crate) use line::{line, waiting_here};
#[cfg(unix)]
pub(crate) use line_keeper::{Clearer, Keeper};

use crate::{
    ipc::client,
    protocol::{Request, Response},
};
use langspan_core::{Command, Outcome};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const GIT_BUDGET: Duration = Duration::from_secs(120);

/// One request to the daemon. A domain error becomes an error here.
pub(crate) fn ask(
    state_dir: &Path,
    request_id: String,
    command: Command,
) -> Result<Response, crate::Error> {
    let response = client::call(state_dir, &Request::new(request_id, command))?;
    if let Outcome::Error { code, message } = &response.outcome {
        return Err(format!("{code}: {message}").into());
    }
    Ok(response)
}

/// The registered root of `workspace`.
pub fn workspace_root(state_dir: &Path, workspace: &str) -> Result<PathBuf, crate::Error> {
    let ask = client::asking(state_dir, Instant::now() + Duration::from_secs(5));
    let state = client::records_of(&["workspace"], &[workspace].into(), ask)?;
    state
        .workspaces()
        .get(workspace)
        .map(|workspace| PathBuf::from(&workspace.root))
        .ok_or_else(|| {
            format!("workspace {workspace:?} is not registered; see `langspan status`").into()
        })
}
