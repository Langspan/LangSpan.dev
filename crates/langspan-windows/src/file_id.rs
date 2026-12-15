//! A file's identity and hard-link count, the Windows counterpart of a Unix
//! device, inode and `nlink` (ADR 0055).

use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    GetFileInformationByHandle,
};

use crate::owner_only::check;

#[doc = "Bytes available to the caller on the volume containing this directory."]
pub fn available_bytes(directory: &Path) -> io::Result<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path = crate::owner_only::wide(directory.as_os_str());
    let mut bytes = 0;
    /* SAFETY: path is NUL-terminated and bytes is a writable output. The other outputs are optional. */
    check(unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut bytes,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    })?;
    Ok(bytes)
}

/// Which file a handle is open on, and how many names it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId {
    /// Serial number of the volume holding the file.
    pub volume: u32,
    /// File index on that volume.
    pub index: u64,
    /// Number of hard links to the file.
    pub links: u32,
}

/// Returns the identity of the file `file` is open on.
pub fn file_id(file: &File) -> io::Result<FileId> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` is open and `info` is a valid, writable output struct.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok(FileId {
        volume: info.dwVolumeSerialNumber,
        index: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        links: info.nNumberOfLinks,
    })
}

/// Returns the identity of `path`, opened without read or write access. A
/// final symbolic link or junction is followed only when `follow` is set.
pub fn file_id_at(path: &Path, follow: bool) -> io::Result<FileId> {
    let flags = FILE_FLAG_BACKUP_SEMANTICS
        | if follow {
            0
        } else {
            FILE_FLAG_OPEN_REPARSE_POINT
        };
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(flags)
        .open(path)?;
    file_id(&file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_only::tests::Scratch;
    use std::fs;

    #[test]
    fn a_directory_made_again_at_its_path_is_another_file() {
        let root = Scratch::new("file-id-again");
        let directory = root.0.join("state");
        fs::create_dir(&directory).unwrap();
        let first = file_id_at(&directory, false).unwrap();
        assert_eq!(file_id_at(&directory, false).unwrap(), first);
        fs::remove_dir(&directory).unwrap();
        fs::create_dir(&directory).unwrap();
        let second = file_id_at(&directory, false).unwrap();
        assert_eq!(second.volume, first.volume);
        assert_ne!(second.index, first.index);
    }

    #[test]
    fn a_renamed_file_keeps_its_identity_and_an_open_handle_agrees() {
        let root = Scratch::new("file-id-rename");
        let before = root.0.join("a.txt");
        fs::write(&before, b"x").unwrap();
        let id = file_id(&File::open(&before).unwrap()).unwrap();
        let after = root.0.join("b.txt");
        fs::rename(&before, &after).unwrap();
        assert_eq!(file_id_at(&after, true).unwrap(), id);
        assert_eq!(id.links, 1);
    }

    #[test]
    fn a_hard_link_is_counted_on_both_names() {
        let root = Scratch::new("file-id-links");
        let file = root.0.join("a.txt");
        let link = root.0.join("b.txt");
        fs::write(&file, b"x").unwrap();
        fs::hard_link(&file, &link).unwrap();
        let id = file_id_at(&file, true).unwrap();
        assert_eq!(id.links, 2);
        assert_eq!(file_id_at(&link, true).unwrap(), id);
    }

    #[test]
    fn a_missing_path_is_not_found() {
        let root = Scratch::new("file-id-missing");
        assert_eq!(
            file_id_at(&root.0.join("none"), false).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
}
