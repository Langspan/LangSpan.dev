//! Once-only holds: a write held for something (a rename, issue #213; a
//! standing decision, issue #863) is held once per session and item, and
//! its repetition is let through. The same call delivered again is held
//! again.
//!
//! Each mark is one owner-only file under a directory of the state
//! directory, named by a digest of its key and holding the operation ID
//! that was held. Marks a day old are removed at a later mark.

use super::{BreakCheck, Identities, Reply, Session, Writes};
use std::path::{Path, PathBuf};

impl Session<'_> {
    /// The holds a write meets before it takes an admission: a name other
    /// worktrees' uncommitted files use, renamed (issue #213), checked
    /// only with `BreakCheck::Now`; a standing decision reversed (issue
    /// #863). `Ok` is the first hold; `Err` the notes for the diagnostic,
    /// and the write goes on to admission.
    pub(super) fn holds(
        &self,
        ids: &Identities,
        keys: &[String],
        (edits, contents): Writes,
        break_check: BreakCheck,
        (input, base): (&str, Option<&[langspan_core::ObservedFile]>),
    ) -> Result<Reply, Vec<String>> {
        let mut notes = Vec::new();
        if break_check == BreakCheck::Now
            && let Some(reply) = self.replayed_rename(ids, input)
        {
            return Ok(reply);
        }
        let Some(base) = base else {
            return Err(notes);
        };
        if break_check == BreakCheck::Now {
            match self.rename_hold(ids, keys, edits, contents, (input, base)) {
                Some(Ok(held)) => return Ok(held),
                Some(Err(note)) => notes.push(note),
                None => {}
            }
        }
        match self.decision_hold(ids, keys, edits, contents) {
            Some(Ok(held)) => Ok(held),
            Some(Err(note)) => {
                notes.push(note);
                Err(notes)
            }
            None => Err(notes),
        }
    }
}

pub(super) fn mark_path(dir: &Path, key: &str) -> PathBuf {
    let name = crate::ids::sha256::hex(&crate::ids::sha256::digest(key.as_bytes()));
    dir.join(name.get(..32).unwrap_or(&name))
}

/// Whether `key` can still be held: it has not been, or it was by this
/// same call (`operation_id`), delivered again.
pub(super) fn unheld(dir: &Path, key: &str, operation_id: &str) -> bool {
    use std::io::Read;
    let path = mark_path(dir, key);
    if std::fs::symlink_metadata(&path).is_err() {
        return true;
    }
    let mut held = String::new();
    crate::fs::local::private_file(&path, false)
        .ok()
        .and_then(|file| file.take(512).read_to_string(&mut held).ok())
        .is_some()
        && held == operation_id
}

/// Mark each of `keys` as held by `operation_id`.
pub(super) fn mark(dir: &Path, keys: &[String], operation_id: &str) -> Result<(), String> {
    crate::fs::local::private_directory(dir).map_err(|e| e.to_string())?;
    super::wait::prune(dir);
    for key in keys {
        crate::fs::local::replace_file(&mark_path(dir, key), operation_id.as_bytes(), false)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
