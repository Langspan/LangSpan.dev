//! Owner-only files and directories, the Windows counterpart of modes 0600
//! and 0700 (ADR 0055).
//!
//! A path is created with a security descriptor that the current user owns
//! and whose DACL is protected (nothing inherited from the parent) and grants
//! full control to that user and SYSTEM only. A path is owner-only when it
//! still looks like that: [`is_owner_only`] refuses another owner, a missing
//! or unprotected DACL, an inherited entry, and a grant to any other account.
//! Paths are opened without following a final symbolic link or junction.

use std::{
    ffi::{OsStr, c_void},
    fs::{File, OpenOptions},
    io,
    mem::MaybeUninit,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr,
};

use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
            SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, GetAclInformation, GetLengthSid, GetSecurityDescriptorControl,
        IsValidAcl, IsValidSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
    },
    Storage::FileSystem::{
        CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_NORMAL,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_ALWAYS, OPEN_EXISTING,
    },
};

use crate::{
    acl::{entries_are_owner_only, invalid_data, sid_string},
    token::UserSid,
};

/// Creates one directory, `path`, that only the current user (and SYSTEM)
/// can use. Its entries are inherited by what is created inside it, marked
/// as inherited, so such a child is not itself owner-only by
/// [`is_owner_only`]. The parent must exist. An existing path is an error of
/// kind [`io::ErrorKind::AlreadyExists`]; it is not checked or changed.
pub fn create_private_directory(path: &Path) -> io::Result<()> {
    let descriptor = owner_only_descriptor(true)?;
    let attributes = security_attributes(&descriptor);
    let path = wide(path.as_os_str());
    // SAFETY: `path` is NUL-terminated UTF-16 and `attributes` points to a
    // security descriptor that outlives the call.
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Opens the file at `path` for reading without following a final symbolic
/// link or junction, which is opened itself instead. With `create`, the file
/// is also opened for writing and, if missing, created owner-only as in
/// [`create_private_directory`]. An existing file is never truncated, and its
/// permissions are not changed: check them with [`is_owner_only`].
pub fn open_private_file(path: &Path, create: bool) -> io::Result<File> {
    open_file(path, create.then_some(OPEN_ALWAYS))
}

/// Creates the file at `path`, owner-only as in [`open_private_file`], and
/// opens it for reading and writing. An existing path, a link included, is
/// an error of kind [`io::ErrorKind::AlreadyExists`]: the counterpart of
/// `create_new` with mode 0600.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    open_file(path, Some(CREATE_NEW))
}

/// Opens `path` without following a final link: for reading only when
/// `create` is `None`, else also for writing, creating a missing file
/// owner-only with that disposition.
fn open_file(path: &Path, create: Option<u32>) -> io::Result<File> {
    let descriptor = create.map(|_| owner_only_descriptor(false)).transpose()?;
    let attributes = descriptor.as_ref().map(security_attributes);
    let (access, disposition) = match create {
        Some(disposition) => (GENERIC_READ | GENERIC_WRITE, disposition),
        None => (GENERIC_READ, OPEN_EXISTING),
    };
    let path = wide(path.as_os_str());
    // SAFETY: `path` is NUL-terminated UTF-16, the security attributes are
    // null or point to a descriptor that outlives the call, and no template
    // file is passed.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            attributes.as_ref().map_or(ptr::null(), ptr::from_ref),
            disposition,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW succeeded, so `handle` is an open handle that
    // nothing else owns.
    Ok(File::from(unsafe { OwnedHandle::from_raw_handle(handle) }))
}

/// Opens a file or directory for reading its metadata and permissions,
/// without following a final symbolic link or junction.
pub fn open_no_follow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Whether `file` is owner-only: owned by the current user, with a DACL that
/// exists, is protected from inheritance, holds no inherited entry, and
/// grants access to that user and SYSTEM only. Entries that deny access are
/// allowed, and so is an empty DACL, which grants nothing. A missing (null)
/// DACL grants everyone everything, so it is not owner-only.
pub fn is_owner_only(file: &File) -> io::Result<bool> {
    let user = UserSid::current()?;
    let mut owner = MaybeUninit::<PSID>::uninit();
    let mut dacl = MaybeUninit::<*mut ACL>::uninit();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: the handle is open for the life of `file`, and every out
    // pointer is valid for one pointer-sized write. The owner and DACL point
    // into `descriptor`, which is freed only when `_descriptor` drops at the
    // end of this function.
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            owner.as_mut_ptr(),
            ptr::null_mut(),
            dacl.as_mut_ptr(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _descriptor = LocalBox(descriptor);
    // SAFETY: GetSecurityInfo succeeded, and on success it writes both out
    // pointers, since both kinds of information were requested.
    let (owner, dacl) = unsafe { (owner.assume_init(), dacl.assume_init()) };
    if owner.is_null() || descriptor.is_null() {
        return Err(invalid_data(
            "GetSecurityInfo returned no owner or descriptor",
        ));
    }
    // SAFETY: `owner` is a non-null SID pointer into `descriptor`, which is
    // alive; IsValidSid only reads it.
    if unsafe { IsValidSid(owner) } == 0 {
        return Err(invalid_data("the owner is not a valid SID"));
    }
    // SAFETY: IsValidSid accepted `owner`, so GetLengthSid reads only its
    // header and returns the SID's length, all of it inside `descriptor`.
    let owner_length = unsafe { GetLengthSid(owner) } as usize;
    // SAFETY: `owner` is valid for `owner_length` bytes, as GetLengthSid just
    // reported, and they are not written while `descriptor` lives.
    let owner = unsafe { std::slice::from_raw_parts(owner.cast::<u8>(), owner_length) };
    if owner != user.bytes() || dacl.is_null() {
        return Ok(false);
    }
    let mut control = 0u16;
    let mut revision = 0u32;
    // SAFETY: `descriptor` is the valid security descriptor GetSecurityInfo
    // returned, and both out pointers are valid.
    if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if control & SE_DACL_PROTECTED == 0 {
        return Ok(false);
    }
    // SAFETY: `dacl` is non-null and points to the DACL inside `descriptor`;
    // IsValidAcl only reads it.
    if unsafe { IsValidAcl(dacl) } == 0 {
        return Err(invalid_data("the DACL is not a valid ACL"));
    }
    let mut size = ACL_SIZE_INFORMATION {
        AceCount: 0,
        AclBytesInUse: 0,
        AclBytesFree: 0,
    };
    // SAFETY: `dacl` is a valid ACL, and `size` is a writable
    // ACL_SIZE_INFORMATION whose exact size is passed.
    if unsafe {
        GetAclInformation(
            dacl,
            ptr::from_mut(&mut size).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetAclInformation reports `AclBytesInUse` as the bytes of the
    // ACL, header included, that are in use; they are contiguous from
    // `dacl`, initialized, and not written while `descriptor` lives.
    let acl = unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), size.AclBytesInUse as usize) };
    entries_are_owner_only(acl, size.AceCount, user.bytes())
}

/// A security descriptor that grants full control to the current user and
/// SYSTEM only, owned by the current user and protected from inheritance. A
/// directory's entries are also inherited by what is created inside it.
pub(crate) fn owner_only_descriptor(directory: bool) -> io::Result<LocalBox> {
    let user = sid_string(UserSid::current()?.bytes())
        .ok_or_else(|| invalid_data("the user's SID is too short"))?;
    let inherit = if directory { "OICI" } else { "" };
    let sddl = wide(OsStr::new(&format!(
        "O:{user}D:P(A;{inherit};FA;;;{user})(A;{inherit};FA;;;SY)"
    )));
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated UTF-16 and the out pointer is valid;
    // the descriptor is freed with LocalFree when the LocalBox drops.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(LocalBox(descriptor))
}

pub(crate) fn security_attributes(descriptor: &LocalBox) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    }
}

pub(crate) fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// Memory that a Win32 call allocated for the caller to free with LocalFree.
pub(crate) struct LocalBox(pub(crate) *mut c_void);

impl Drop for LocalBox {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a call documented to allocate
            // with LocalAlloc, and it is freed once, here.
            unsafe { LocalFree(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, path::PathBuf};

    /// A new, empty directory under the system temporary directory, removed
    /// when dropped. Its ACL is inherited from there, so it is not
    /// owner-only.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "langspan-windows-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Real directories with real ACLs: the property is the operating
    /// system's, so no in-process substitute would show it.
    #[test]
    fn a_private_directory_is_owner_only_and_an_ordinary_one_is_not() {
        let scratch = Scratch::new("directory");
        let private = scratch.0.join("private");
        create_private_directory(&private).unwrap();
        assert!(is_owner_only(&open_no_follow(&private).unwrap()).unwrap());
        // What std creates inside inherits the entries, marked inherited.
        let inner = private.join("inner");
        fs::create_dir(&inner).unwrap();
        assert!(!is_owner_only(&open_no_follow(&inner).unwrap()).unwrap());

        let ordinary = scratch.0.join("ordinary");
        fs::create_dir(&ordinary).unwrap();
        assert!(!is_owner_only(&open_no_follow(&ordinary).unwrap()).unwrap());

        let again = create_private_directory(&private).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
    }

    /// Real files with real ACLs, as above.
    #[test]
    fn a_private_file_is_owner_only_and_an_ordinary_one_is_not() {
        let scratch = Scratch::new("file");
        let private = scratch.0.join("private.json");
        {
            let mut file = open_private_file(&private, true).unwrap();
            file.write_all(b"{}").unwrap();
            assert!(is_owner_only(&file).unwrap());
        }
        // Opened again, with or without create: not truncated, still private.
        for create in [false, true] {
            let reopened = open_private_file(&private, create).unwrap();
            assert!(is_owner_only(&reopened).unwrap());
            assert_eq!(reopened.metadata().unwrap().len(), 2);
        }

        let ordinary = scratch.0.join("ordinary.json");
        fs::write(&ordinary, b"{}").unwrap();
        let file = open_private_file(&ordinary, false).unwrap();
        assert!(!is_owner_only(&file).unwrap());
        // With create, an existing ordinary file keeps its ACL.
        let file = open_private_file(&ordinary, true).unwrap();
        assert!(!is_owner_only(&file).unwrap());

        let missing = open_private_file(&scratch.0.join("missing"), false).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    /// Real files with real ACLs, as above.
    #[test]
    fn a_created_file_is_new_and_owner_only() {
        let scratch = Scratch::new("create");
        let path = scratch.0.join("marker");
        let mut file = create_private_file(&path).unwrap();
        file.write_all(b"x").unwrap();
        assert!(is_owner_only(&file).unwrap());
        drop(file);
        let again = create_private_file(&path).unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::metadata(&path).unwrap().len(), 1, "not truncated");
    }
}
