use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

pub(crate) const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;

fn settings_metadata(path: &Path) -> Result<Option<fs::Metadata>, crate::Error> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_symlink() => Err(format!(
            "refusing settings symlink {}; choose its intended target explicitly with --settings; nothing was changed",
            path.display()
        )
        .into()),
        Ok(metadata) if !metadata.is_file() => Err(format!(
            "settings path {} is not a regular file; nothing was changed",
            path.display()
        )
        .into()),
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("inspect {}: {error}", path.display()).into()),
    }
}

/// The file's exact bytes, with the symlink, type and size refusals.
pub(crate) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, crate::Error> {
    if settings_metadata(path)?.is_none() {
        return Ok(None);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("read {}: {error}", path.display()).into()),
    };
    if !file.metadata()?.is_file() {
        return Err(format!("settings path {} is not a regular file", path.display()).into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(format!("{} exceeds 1 MiB; nothing was changed", path.display()).into());
    }
    Ok(Some(bytes))
}

pub(crate) enum Written {
    Replaced,
    /// The file no longer held what was expected; this is what it holds.
    Changed(Option<Vec<u8>>),
}

/// Replaces `path` with `bytes` by renaming an owner-only temporary file
/// over it. On Unix the file keeps its mode (0600 when new); on Windows it
/// ends owner-only, since nothing carries the old file's ACL over.
pub(crate) fn write_bytes(
    path: &Path,
    from: Option<&[u8]>,
    bytes: &[u8],
    before_rename: &mut dyn FnMut(),
) -> Result<Written, crate::Error> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    let parent = path.parent().ok_or("settings path has no parent")?;
    #[cfg(unix)]
    let mode = settings_metadata(path)?
        .map(|metadata| metadata.permissions().mode() & 0o777)
        .unwrap_or(0o600);
    crate::fs::local::private_directories(parent)?;
    let temporary = parent.join(format!(
        ".{}.langspan-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("settings"),
        std::process::id()
    ));
    // Creation errors must not enter cleanup: the preexisting entry is not ours.
    let mut file = crate::fs::local::new_private_file(&temporary)?;
    let result = (|| -> Result<Written, crate::Error> {
        file.write_all(bytes)?;
        #[cfg(unix)]
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        // Closed before the rename: Windows can refuse to rename an open file.
        drop(file);
        before_rename();
        let now = read_bytes(path)?;
        if now.as_deref() != from {
            return Ok(Written::Changed(now));
        }
        fs::rename(&temporary, path)?;
        Ok(Written::Replaced)
    })();
    if !matches!(result, Ok(Written::Replaced)) {
        let _ = fs::remove_file(&temporary);
    }
    result
}
