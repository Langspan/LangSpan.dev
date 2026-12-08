//! Evidence for a guided connection, scoped to the selected checkout and host.
//! The baseline excludes sessions that already existed when setup finished.

use crate::{Error, fs::local, ids::wire_id, ipc::client};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
struct Attempt {
    number: u128,
    existing: Vec<String>,
}

const MAX_BASELINE: u64 = 1024 * 1024;

fn directory(state: &Path, root: &Path, host: &str) -> PathBuf {
    state
        .join("setup-connections")
        .join(wire_id("guide", &[&root.to_string_lossy(), host]))
}

pub(crate) fn begin(state: &Path, root: &Path, host: &str) -> Result<(), Error> {
    let dir = directory(state, root, host);
    if local::read_private(&dir.join("before"), MAX_BASELINE)?.is_some() {
        return Ok(());
    }
    restart(state, root, host)
}

/// A changed configuration begins its own observation period.
pub(crate) fn restart(state: &Path, root: &Path, host: &str) -> Result<(), Error> {
    let dir = directory(state, root, host);
    match std::fs::remove_file(dir.join("before")) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let view = client::full_state(state)?;
    let old: Vec<_> = view
        .sessions()
        .values()
        .filter(|s| {
            s.session_id
                .split_once('.')
                .is_some_and(|(source, _)| source == host)
                && view
                    .workspaces()
                    .get(&s.workspace_id)
                    .is_some_and(|w| Path::new(&w.root) == root)
        })
        .map(|s| s.session_id.clone())
        .collect();
    let bytes = serde_json::to_vec(&Attempt {
        number: SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
        existing: old,
    })?;
    if bytes.len() as u64 > MAX_BASELINE {
        return Err("too many existing sessions to start connection verification".into());
    }
    local::replace_private(&dir, "before", &bytes)
}

pub(crate) fn progress(state: &Path, root: &Path, host: &str) -> Option<(bool, bool)> {
    let dir = directory(state, root, host);
    let attempt = attempt(&dir)?;
    let hook = receipt(&dir, "hook", attempt.number).is_some();
    let verified = receipt(&dir, "mcp", attempt.number).is_some();
    Some((hook || verified, verified))
}

fn attempt(dir: &Path) -> Option<Attempt> {
    let bytes = local::read_private(&dir.join("before"), MAX_BASELINE).ok()??;
    serde_json::from_slice(&bytes).ok()
}

fn receipt(dir: &Path, name: &str, attempt: u128) -> Option<String> {
    let bytes = local::read_private(&dir.join(name), 1024).ok()??;
    let (number, session): (u128, String) = serde_json::from_slice(&bytes).ok()?;
    (number == attempt).then_some(session)
}

fn record(dir: &Path, name: &str, number: u128, session: &str) {
    if let Ok(bytes) = serde_json::to_vec(&(number, session)) {
        let _ = local::replace_private(dir, name, &bytes);
    }
}

/// Only a successful native start hook reaches this point.
pub(crate) fn hook(state: &Path, root: &Path, source: &str, id: &str) {
    let dir = directory(state, root, source);
    let Some(attempt) = attempt(&dir) else { return };
    if !attempt.existing.iter().any(|s| s == id) && receipt(&dir, "mcp", attempt.number).is_none() {
        record(&dir, "hook", attempt.number, id);
    }
}

/// A successful MCP briefing for the same session and checkout as the start hook.
pub(crate) fn brief(state: &Path, cwd: Option<&Path>, id: &str, started: SystemTime) {
    let Some((host, _)) = id.split_once('.') else {
        return;
    };
    let Some(root) = cwd.and_then(|cwd| cwd.ancestors().find(|p| p.join(".git").exists())) else {
        return;
    };
    let dir = directory(state, root, host);
    let Some(attempt) = attempt(&dir) else { return };
    if started
        .duration_since(UNIX_EPOCH)
        .is_ok_and(|v| v.as_nanos() >= attempt.number)
        && receipt(&dir, "hook", attempt.number).as_deref() == Some(id)
    {
        record(&dir, "mcp", attempt.number, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_new_hook_and_its_fresh_mcp_server_complete_an_attempt() {
        let state = std::env::temp_dir().join(format!("ls-1036-{}", std::process::id()));
        local::private_directory(&state).unwrap();
        let root = state.join("checkout");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let dir = directory(&state, &root, "codex");
        let baseline = |number| {
            let value = Attempt {
                number,
                existing: vec!["codex.old".into()],
            };
            local::replace_private(&dir, "before", &serde_json::to_vec(&value).unwrap()).unwrap();
        };
        let status = || progress(&state, &root, "codex");
        let ask = |id, started| brief(&state, Some(&root), id, started);
        assert_eq!(status(), None);
        baseline(1);
        assert_eq!(status(), Some((false, false)));
        hook(&state, &root, "codex", "codex.old");
        hook(&state, &state, "codex", "codex.new");
        ask("codex.new", SystemTime::now());
        assert_eq!(status(), Some((false, false)));
        hook(&state, &root, "codex", "codex.new");
        ask("codex.old", SystemTime::now());
        ask("codex.new", UNIX_EPOCH);
        brief(&state, Some(&state), "codex.new", SystemTime::now());
        assert_eq!(status(), Some((true, false)));
        ask("codex.new", SystemTime::now());
        assert_eq!(status(), Some((true, true)));
        baseline(2);
        assert_eq!(status(), Some((false, false)));
        std::fs::remove_dir_all(state).unwrap();
    }
}
