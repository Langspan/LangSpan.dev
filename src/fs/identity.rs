//! Which file a path or handle names, and how many hard links it has: the
//! device and inode on Unix, the volume serial number and file index on
//! Windows (ADR 0055). A file removed and made again at the same path is
//! another file by this identity.

use std::{fs::File, io, path::Path};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

/// The identity of the file `file` is open on.
#[cfg(unix)]
pub(crate) fn of_file(file: &File) -> io::Result<(u64, u64)> {
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

/// The identity of the file `file` is open on.
#[cfg(windows)]
pub(crate) fn of_file(file: &File) -> io::Result<(u64, u64)> {
    let id = langspan_windows::file_id(file)?;
    Ok((u64::from(id.volume), id.index))
}

/// The identity of what is at `path`, not following a final link.
#[cfg(unix)]
pub(crate) fn of_path(path: &Path) -> io::Result<(u64, u64)> {
    let metadata = std::fs::symlink_metadata(path)?;
    Ok((metadata.dev(), metadata.ino()))
}

/// The identity of what is at `path`, not following a final link.
#[cfg(windows)]
pub(crate) fn of_path(path: &Path) -> io::Result<(u64, u64)> {
    let id = langspan_windows::file_id_at(path, false)?;
    Ok((u64::from(id.volume), id.index))
}

/// The hard links of the file at `path`, following links.
#[cfg(unix)]
pub(crate) fn links(path: &Path) -> io::Result<u64> {
    Ok(std::fs::metadata(path)?.nlink())
}

/// The hard links of the file at `path`, following links.
#[cfg(windows)]
pub(crate) fn links(path: &Path) -> io::Result<u64> {
    Ok(u64::from(langspan_windows::file_id_at(path, true)?.links))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The file system is what keeps a file's identity, so these use real
    /// files. The same assertions hold on Unix and on Windows.
    #[test]
    fn identity_follows_the_file_not_the_path() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let root = std::env::temp_dir().join(format!("ls-id-{}-{nanos}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let directory = root.join("state");
        fs::create_dir(&directory).unwrap();
        let first = of_path(&directory).unwrap();
        assert_eq!(of_path(&directory).unwrap(), first);
        // Moved aside rather than removed, so its inode or index stays in use
        // and can't be given to the new directory.
        let held = root.join("held");
        fs::rename(&directory, &held).unwrap();
        assert_eq!(of_path(&held).unwrap(), first);
        fs::create_dir(&directory).unwrap();
        assert_ne!(of_path(&directory).unwrap(), first);

        let file = root.join("a.txt");
        fs::write(&file, b"x").unwrap();
        assert_eq!(
            of_file(&File::open(&file).unwrap()).unwrap(),
            of_path(&file).unwrap()
        );
        assert_eq!(links(&file).unwrap(), 1);
        fs::hard_link(&file, root.join("b.txt")).unwrap();
        assert_eq!(links(&file).unwrap(), 2);
        let other = of_path(&root.join("b.txt")).unwrap();
        assert_eq!(other, of_path(&file).unwrap());
        fs::remove_dir_all(&root).unwrap();
    }
}
