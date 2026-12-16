use crate::{Error, fs::local};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const CHECKOUTS: usize = 8;
const MAX_AGE: Duration = Duration::from_secs(48 * 3600);

pub(super) fn limit(name: &str, default: u64) -> Result<u64, Error> {
    match std::env::var(name) {
        Ok(value) => value
            .parse()
            .map_err(|_| format!("{name} must be a byte count").into()),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(error.into()),
    }
}

fn available(state: &Path) -> Result<u64, Error> {
    #[cfg(debug_assertions)]
    if let Ok(value) = std::env::var("LANGSPAN_TEST_STATE_VOLUME") {
        let (free, _) = value.split_once('/').ok_or("expected free/total bytes")?;
        return Ok(free.parse()?);
    }
    #[cfg(unix)]
    {
        let volume = rustix::fs::statvfs(state)?;
        Ok(volume.f_bavail.saturating_mul(volume.f_frsize))
    }
    #[cfg(windows)]
    {
        Ok(langspan_windows::available_bytes(state)?)
    }
}

fn bytes(root: &Path) -> io::Result<u64> {
    let mut pending = vec![root.to_owned()];
    let mut total = 0u64;
    while let Some(path) = pending.pop() {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if meta.is_dir() {
            for entry in path.read_dir()? {
                pending.push(entry?.path());
            }
        } else if meta.is_file() {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

fn try_lock(path: &Path) -> Result<Option<File>, Error> {
    let file = local::private_file(path, true)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

fn caches(parent: &Path) -> Result<Vec<(SystemTime, PathBuf)>, Error> {
    local::private_directory(parent)?;
    let mut list = Vec::new();
    for entry in parent.read_dir()? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix("lsh1-gate-"))
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            continue;
        }
        let path = entry.path();
        local::check_private_directory(&path)?;
        list.push((entry.metadata()?.modified()?, path));
    }
    list.sort_unstable();
    Ok(list)
}

pub(super) fn clean_target(target: &Path, cap: u64) -> Result<(), Error> {
    local::private_directory(target)?;
    if bytes(target)? > cap {
        fs::remove_dir_all(target)?;
        local::private_directory(target)?;
    }
    Ok(())
}

fn reclaim_target(state: &Path, proof_lock: Option<&File>) -> Result<(), Error> {
    let proof = state.join("promotion-proof");
    if !proof.try_exists()? {
        return Ok(());
    }
    local::check_private_directory(&proof)?;
    let _lock = if proof_lock.is_some() {
        None
    } else {
        let Some(lock) = try_lock(&proof.join("lock"))? else {
            return Ok(());
        };
        Some(lock)
    };
    let target = proof.join("cargo-target.noindex");
    if target.try_exists()? {
        local::check_private_directory(&target)?;
        fs::remove_dir_all(target)?;
    }
    Ok(())
}

pub(super) fn check_floor(state: &Path, proof_lock: Option<&File>) -> Result<(), Error> {
    before_build(state, None, proof_lock).map(|_| ())
}

pub(super) fn before_build(
    state: &Path,
    cache_key: Option<&str>,
    proof_lock: Option<&File>,
) -> Result<Option<(PathBuf, File)>, Error> {
    let floor = limit("LANGSPAN_STATE_FLOOR_BYTES", 50_000_000_000)?;
    if cache_key.is_none() && available(state)? >= floor {
        return Ok(None);
    }
    let guard = local::private_file(&state.join("gate-retention.lock"), true)?;
    guard.lock()?;
    let parent = state.join("gate-checkouts");
    let wanted = cache_key.map(|key| parent.join(key));
    let entries = caches(&parent)?;
    let mut others = entries
        .iter()
        .filter(|(_, p)| Some(p) != wanted.as_ref())
        .count();
    let capacity = CHECKOUTS - usize::from(wanted.is_some());
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(crate::store::wall_now_ms());
    let mut free = available(state)?;
    for (used, path) in entries {
        let other = Some(&path) != wanted.as_ref();
        let expired = now.duration_since(used).unwrap_or_default() > MAX_AGE;
        if !expired && free >= floor && !(other && others > capacity) {
            continue;
        }
        if let Some(_held) = try_lock(&path.join("lock"))? {
            fs::remove_dir_all(&path)?;
            others -= usize::from(other);
            if free < floor {
                free = available(state)?;
            }
        }
    }
    if free < floor {
        reclaim_target(state, proof_lock)?;
        free = available(state)?;
        if free < floor {
            let mut areas = Vec::new();
            for area in ["gate-checkouts", "promotion-proof", "journal"] {
                let size = bytes(&state.join(area))
                    .map_or_else(|e| e.to_string(), |n| format!("{n} bytes"));
                areas.push(format!("{area}: {size}"));
            }
            return Err(format!(
                "state disk floor: {free} bytes available after pruning; {floor} required. {}",
                areas.join(", ")
            )
            .into());
        }
    }
    let Some(path) = wanted else { return Ok(None) };
    if others >= CHECKOUTS && !path.try_exists()? {
        return Ok(None);
    }
    local::private_directory(&path)?;
    Ok(try_lock(&path.join("lock"))?.map(|file| (path, file)))
}
