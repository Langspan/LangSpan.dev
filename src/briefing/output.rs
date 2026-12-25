//! Coordination between the output of a hook and older delivering briefs.
use std::{
    fs::{File, TryLockError},
    path::Path,
};

/// A held lock covers one agent. A failed attempt leaves the message for
/// the active hook or its retry. The next agent uses a different file.
pub(crate) fn try_lock(dir: &Path, session: &str) -> Result<Option<File>, crate::Error> {
    let locks = dir.join("message-output");
    crate::fs::local::private_directory(&locks)?;
    let file = crate::fs::local::private_file(
        &locks.join(crate::ids::wire_id(
            "session",
            &[langspan_core::agent(session)],
        )),
        true,
    )?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// The daemon processes briefs serially. Once this probe succeeds, an
/// incoming hook must still wait for this legacy brief's transaction.
pub(crate) fn defer_legacy(
    dir: &Path,
    state: &langspan_core::State,
    session: &str,
    deliver: bool,
    confirm: bool,
    has_inflight: bool,
) -> bool {
    deliver
        && !confirm
        && (has_inflight || state.has_messages())
        && state.sessions().contains_key(session)
        && !matches!(try_lock(dir, session), Ok(Some(_)))
}

#[cfg(test)]
mod tests {
    use super::try_lock;

    #[test]
    fn one_hook_at_a_time_gives_an_agent_its_messages_whatever_folder_it_works_in() {
        let dir = std::env::temp_dir().join(format!("ls-output-lock-{}", std::process::id()));
        crate::fs::local::private_directory(&dir).unwrap();
        let held = try_lock(&dir, "claude-code.one").unwrap();
        let is_free = |session| try_lock(&dir, session).unwrap().is_some();
        assert!(held.is_some() && !is_free("claude-code.one.w01234567"));
        assert!(is_free("claude-code.one.helper") && is_free("claude-code.two"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
