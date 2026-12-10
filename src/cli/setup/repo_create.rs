//! Publish complete new policy files. A concurrent creator wins without being overwritten.
use crate::Error;
use std::{
    fs,
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) fn policy(root: &Path, bytes: &[u8]) -> Result<(), Error> {
    new_file(root, "land.json", bytes)
}

pub(super) fn quarantine(root: &Path) -> Result<bool, Error> {
    let empty = crate::install::json_bytes(&serde_json::json!({"version": 1, "tests": []}))?;
    match new_file(root, "quarantine.json", &empty) {
        Ok(()) => Ok(true),
        Err(error) if already_exists(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

fn already_exists(error: &Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::AlreadyExists)
}

fn temporary() -> String {
    format!(
        ".land-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(unix)]
fn new_file(root: &Path, file: &str, bytes: &[u8]) -> Result<(), Error> {
    use rustix::{
        fs::{AtFlags, Mode, OFlags, linkat, mkdirat, openat, unlinkat},
        io::Errno,
    };
    let root = fs::File::open(root)?;
    match mkdirat(&root, ".langspan", Mode::from_raw_mode(0o700)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    // Resolve against an open directory, so replacing .langspan with a symlink
    // while the user approves cannot redirect a write outside the checkout.
    let dir = openat(
        &root,
        ".langspan",
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW,
        Mode::empty(),
    )?;
    let name = temporary();
    let stage = openat(
        &dir,
        name.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let mut stage = fs::File::from(stage);
    let result = (|| -> Result<(), Error> {
        stage.write_all(bytes)?;
        stage.sync_all()?;
        linkat(&dir, name.as_str(), &dir, file, AtFlags::empty()).map_err(std::io::Error::from)?;
        Ok(())
    })();
    let cleanup = unlinkat(&dir, name.as_str(), AtFlags::empty());
    result?;
    cleanup?;
    Ok(())
}

#[cfg(windows)]
fn new_file(root: &Path, file: &str, bytes: &[u8]) -> Result<(), Error> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let dir = root.join(".langspan");
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT. Share read
    // and write, not delete: the checked directory cannot be replaced while held.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .custom_flags(0x02200000)
        .open(&dir)?;
    let info = held.metadata()?;
    if !info.is_dir() || info.file_attributes() & 0x400 != 0 {
        return Err(".langspan must be a regular directory in this checkout.".into());
    }
    let name = dir.join(temporary());
    let mut stage = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&name)?;
    let result = (|| -> std::io::Result<()> {
        stage.write_all(bytes)?;
        stage.sync_all()?;
        drop(stage);
        fs::hard_link(&name, dir.join(file))
    })();
    let cleanup = fs::remove_file(name);
    result?;
    cleanup?;
    Ok(())
}
