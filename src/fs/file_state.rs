//! The version of a workspace file as it is on disk, read within bounds.
use crate::ids::sha256;
use std::{fs, io, path::Path};

pub(crate) const MAX_VERSION_BYTES: u64 = 4 * 1024 * 1024;

/// The version of one workspace file as it is on disk now: its SHA-256, or
/// missing. `None` when it cannot be established within bounds (a symlink, a
/// special file, more than 4 MiB, unreadable); such a file's base is unknown.
pub(crate) fn file_state(root: &Path, key: &str) -> Option<langspan_core::FileState> {
    file_content(root, key).map(|content| version_of(content.as_deref()))
}

/// A workspace file's bytes, `Some(None)` when it does not exist, or `None`
/// when it cannot be read within the version bounds.
pub(crate) fn file_content(root: &Path, key: &str) -> Option<Option<Vec<u8>>> {
    read_within(root, key, MAX_VERSION_BYTES)
}

/// A workspace file's bytes when it is a regular file of at most `limit`
/// bytes, `Some(None)` when it does not exist, `None` otherwise. A symbolic
/// link at the path itself is not read.
pub(crate) fn read_within(root: &Path, key: &str, limit: u64) -> Option<Option<Vec<u8>>> {
    use std::io::Read;
    // Build component by component: on Windows a verbatim canonical root
    // (`\\?\...`) rejects `/` separators left inside a repo-relative key.
    let mut path = root.to_path_buf();
    for part in key.split('/') {
        path.push(part);
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(None),
        Err(_) => return None,
    };
    if !metadata.is_file() || metadata.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(Some(bytes))
}

pub(crate) fn version_of(bytes: Option<&[u8]>) -> langspan_core::FileState {
    match bytes {
        None => langspan_core::FileState::Missing,
        Some(bytes) => langspan_core::FileState::Present {
            digest: sha256::hex(&sha256::digest(bytes)),
            kind: langspan_core::FileKind::Regular,
        },
    }
}
