//! A file's identity and hard-link count, the Windows counterpart of a Unix
//! file's device, inode and `nlink` (ADR 0055).
//!
//! Standard Rust keeps a Windows file's index unstable, so
//! `GetFileInformationByHandle` reads it here. The volume serial number and
//! the file index together name one file on the machine while it exists: a
//! directory removed and made again at the same path gets another index,
//! and a renamed file keeps its own.

use std::{
    fs::{File, OpenOptions},
    io,
    mem::MaybeUninit,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    GetFileInformationByHandle,
};

/// Which file a handle is open on, and how many names it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileId {
    /// The serial number of the volume holding the file.
    pub volume: u32,
    /// The file's index on that volume.
    pub index: u64,
    /// The file's hard links.
    pub links: u32,
}

/// The identity of the file `file` is open on.
pub fn file_id(file: &File) -> io::Result<FileId> {
    let mut information = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: the handle is open for the life of `file`, and the out pointer
    // is valid for one BY_HANDLE_FILE_INFORMATION.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), information.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, and on success it fills the structure.
    let information = unsafe { information.assume_init() };
    Ok(FileId {
        volume: information.dwVolumeSerialNumber,
        index: u64::from(information.nFileIndexHigh) << 32 | u64::from(information.nFileIndexLow),
        links: information.nNumberOfLinks,
    })
}

/// The identity of the file or directory at `path`, opened without read or
/// write access, so a file another process holds open still answers. A final
/// symbolic link or junction is followed only when `follow` is set; otherwise
/// the link itself is named.
pub fn file_id_at(path: &Path, follow: bool) -> io::Result<FileId> {
    let link = if follow {
        0
    } else {
        FILE_FLAG_OPEN_REPARSE_POINT
    };
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | link)
        .open(path)?;
    file_id(&file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("langspan-file-id-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn a_directory_made_again_at_its_path_is_another_file() {
        let root = scratch("again");
        let directory = root.join("state");
        fs::create_dir(&directory).unwrap();
        let first = file_id_at(&directory, false).unwrap();
        assert_eq!(file_id_at(&directory, false).unwrap(), first);
        fs::remove_dir(&directory).unwrap();
        fs::create_dir(&directory).unwrap();
        let second = file_id_at(&directory, false).unwrap();
        assert_eq!(second.volume, first.volume);
        assert_ne!(second.index, first.index);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_renamed_file_keeps_its_identity_and_an_open_handle_agrees() {
        let root = scratch("rename");
        let before = root.join("a.txt");
        fs::write(&before, b"x").unwrap();
        let open = File::open(&before).unwrap();
        let id = file_id(&open).unwrap();
        drop(open);
        let after = root.join("b.txt");
        fs::rename(&before, &after).unwrap();
        assert_eq!(file_id_at(&after, true).unwrap(), id);
        assert_eq!(id.links, 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_hard_link_is_counted_on_both_names() {
        let root = scratch("links");
        let file = root.join("a.txt");
        fs::write(&file, b"x").unwrap();
        fs::hard_link(&file, root.join("b.txt")).unwrap();
        let id = file_id_at(&file, true).unwrap();
        assert_eq!(id.links, 2);
        assert_eq!(file_id_at(&root.join("b.txt"), true).unwrap(), id);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_missing_path_is_not_found() {
        let root = scratch("missing");
        let error = file_id_at(&root.join("none"), false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        fs::remove_dir_all(&root).unwrap();
    }
}
