//! Which file a path names (its device and inode), and how many hard links
//! it has. A file removed and made again at the same path is
//! another file by this identity.

use std::{io, os::unix::fs::MetadataExt, path::Path};

/// The identity of what is at `path`, not following a final link.
pub(crate) fn of_path(path: &Path) -> io::Result<(u64, u64)> {
    let metadata = std::fs::symlink_metadata(path)?;
    Ok((metadata.dev(), metadata.ino()))
}

/// The hard links of the file at `path`, following links.
pub(crate) fn links(path: &Path) -> io::Result<u64> {
    Ok(std::fs::metadata(path)?.nlink())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// The file system is what keeps a file's identity, so these use real
    /// files.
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
        // Moved aside rather than removed, so its inode stays in use
        // and can't be given to the new directory.
        let held = root.join("held");
        fs::rename(&directory, &held).unwrap();
        assert_eq!(of_path(&held).unwrap(), first);
        fs::create_dir(&directory).unwrap();
        assert_ne!(of_path(&directory).unwrap(), first);

        let file = root.join("a.txt");
        fs::write(&file, b"x").unwrap();
        assert_eq!(links(&file).unwrap(), 1);
        fs::hard_link(&file, root.join("b.txt")).unwrap();
        assert_eq!(links(&file).unwrap(), 2);
        let other = of_path(&root.join("b.txt")).unwrap();
        assert_eq!(other, of_path(&file).unwrap());
        fs::remove_dir_all(&root).unwrap();
    }
}
