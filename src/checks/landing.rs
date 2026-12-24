mod checkout;
pub mod commit_gate;
#[cfg(unix)]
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
mod included;
#[cfg(unix)]
mod line;
#[cfg(unix)]
mod line_keeper;
#[cfg(unix)]
mod own_folder;
#[cfg(unix)]
pub use commits::land_commits;
#[cfg(unix)]
pub(crate) use line::line;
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

/// The command as it is recorded: redacted like check output, then one line
/// of at most 120 characters. Redaction comes first, so the cut cannot leave
/// part of a secret too short to be recognized.
pub fn command_line(argv: &[String]) -> String {
    crate::text::redact::redact(&argv.join(" "))
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(120)
        .collect()
}

/// The identity of a check's command, for comparing its test results: a
/// SHA-256 of its arguments, each preceded by its length, so two argument
/// vectors never share it (`command_line` cuts and joins them, so they can
/// share that). Sent only for a command that holds nothing redaction would
/// hide, so it reveals no more than the command line itself.
pub fn command_id(argv: &[String]) -> String {
    let mut message = b"langspan-check-command-v1".to_vec();
    for arg in argv {
        message.extend_from_slice(&(arg.len() as u64).to_be_bytes());
        message.extend_from_slice(arg.as_bytes());
    }
    crate::ids::sha256::hex(&crate::ids::sha256::digest(&message))
}
