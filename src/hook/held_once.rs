use super::{BreakCheck, Identities, Reply, Session, Writes};
use std::path::{Path, PathBuf};

impl Session<'_> {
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

pub(super) fn mark(dir: &Path, keys: &[String], operation_id: &str) -> Result<(), String> {
    crate::fs::local::private_directory(dir).map_err(|e| e.to_string())?;
    super::wait::prune(dir);
    for key in keys {
        crate::fs::local::replace_file(&mark_path(dir, key), operation_id.as_bytes(), false)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
