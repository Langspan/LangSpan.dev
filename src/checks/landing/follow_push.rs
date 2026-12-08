use super::{
    local,
    recovery::{self, Recovery},
};
use crate::Error;
use std::path::Path;

pub(super) fn submit(dir: &Path, push: &Recovery) -> Result<bool, Error> {
    let lock = local::private_file(&dir.join("startup.lock"), true)?;
    lock.lock()?;
    let key = push.key()?;
    let waiting = dir.join("pending");
    if dir.join("accepted").join(key).try_exists()? || waiting.join(key).try_exists()? {
        return Ok(false);
    }
    local::replace_private(&waiting, key, &serde_json::to_vec(push)?)?;
    Ok(true)
}

pub(super) fn next(dir: &Path) -> Result<Option<Recovery>, Error> {
    let waiting = dir.join("pending");
    if !waiting.try_exists()? {
        return Ok(None);
    }
    let mut first: Option<Recovery> = None;
    for entry in std::fs::read_dir(waiting)? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.to_string_lossy().starts_with("lsh1-push-") {
            continue;
        }
        let push: Recovery = serde_json::from_reader(local::private_file(&entry.path(), false)?)?;
        if name.to_str() != Some(push.key()?) {
            return Err("promotion obligation differs from its push receipt".into());
        }
        if first
            .as_ref()
            .is_none_or(|p| push.deadline_ms < p.deadline_ms)
        {
            first = Some(push);
        }
    }
    Ok(first)
}

pub(super) fn activate(dir: &Path, root: Option<&Path>) -> Result<(), Error> {
    let Some(root) = root else { return Ok(()) };
    let Some(push) = next(dir)? else {
        return Ok(());
    };
    let state = recovery::latest(dir)?;
    if let Some(prior) = state
        .get("recovery")
        .and_then(|r| r.get("push_key"))
        .and_then(|v| v.as_str())
    {
        let waiting = dir.join("pending").join(valid_key(prior)?);
        if waiting.try_exists()? {
            accept(dir, prior)?;
        }
    }
    if recovery::unfinished(&state) {
        return Ok(());
    }
    let key = push.key()?;
    if dir.join("accepted").join(key).try_exists()? {
        return Ok(());
    }
    if root != push.root && root.canonicalize()? != push.root {
        return Err("promotion obligation belongs to another checkout".into());
    }
    let submitted =
        serde_json::json!({"state":"submitted","deadline_ms":push.deadline_ms,"recovery":push});
    local::replace_private(dir, "state.json", &serde_json::to_vec(&submitted)?)?;
    accept(dir, key)
}

fn accept(dir: &Path, key: &str) -> Result<(), Error> {
    let accepted = dir.join("accepted");
    local::private_directory(&accepted)?;
    std::fs::rename(dir.join("pending").join(key), accepted.join(key))?;
    Ok(())
}

impl Recovery {
    fn key(&self) -> Result<&str, Error> {
        valid_key(self.push_key.as_deref().unwrap_or_default())
    }
}

fn valid_key(key: &str) -> Result<&str, Error> {
    if key
        .strip_prefix("lsh1-push-")
        .is_some_and(|digest| digest.len() == 32 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        Ok(key)
    } else {
        Err("invalid promotion push identifier".into())
    }
}
