//! Coordination between the output of a hook and older delivering briefs.
use std::{
    fs::{File, TryLockError},
    path::Path,
};

/// A held lock covers one session. A failed attempt leaves the message for
/// the active hook or its retry. The next session uses a different file.
pub(crate) fn try_lock(dir: &Path, session: &str) -> Result<Option<File>, crate::Error> {
    let locks = dir.join("message-output");
    crate::fs::local::private_directory(&locks)?;
    let file = crate::fs::local::private_file(
        &locks.join(crate::ids::wire_id("session", &[session])),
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
        && (has_inflight || !state.messages().is_empty())
        && state.sessions().contains_key(session)
        && !matches!(try_lock(dir, session), Ok(Some(_)))
}
