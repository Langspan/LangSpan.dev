//! Owner-only files and directories, the Windows counterpart of modes 0600
//! and 0700 (ADR 0055).
//!
//! A path is created with a protected DACL owned by the current user granting
//! full control to that user and SYSTEM only. [`is_owner_only`] refuses any
//! other owner, a missing or unprotected DACL, an inherited entry, or a grant
//! to any other account. Paths are opened without following a final link.

use std::{
    ffi::{OsStr, c_void},
    fs::{File, OpenOptions},
    io,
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

/// Creates one directory at `path` that only the current user (and SYSTEM)
/// can use. Children created inside inherit its entries, marked inherited, so
/// they are not themselves owner-only by [`is_owner_only`]. The parent must
/// exist; an existing path fails with [`io::ErrorKind::AlreadyExists`].
pub fn create_private_directory(path: &Path) -> io::Result<()> {
    let descriptor = owner_only_descriptor(true)?;
    let attributes = security_attributes(&descriptor);
    let path = wide(path.as_os_str());
    // SAFETY: `path` is NUL-terminated UTF-16 and `attributes` points to a
    // descriptor that outlives the call.
    check(unsafe { CreateDirectoryW(path.as_ptr(), &attributes) })
}

/// Opens the file at `path` for reading without following a final link or
/// junction. With `create`, opens for writing too and creates a missing file
/// owner-only as in [`create_private_directory`]. Existing files are never
/// truncated and keep their permissions: check them with [`is_owner_only`].
pub fn open_private_file(path: &Path, create: bool) -> io::Result<File> {
    open_file(path, create.then_some(OPEN_ALWAYS))
}

/// Creates a new owner-only file at `path` and opens it for reading and
/// writing. An existing path (including a link) fails with
/// [`io::ErrorKind::AlreadyExists`]: the counterpart of `create_new` (0600).
pub fn create_private_file(path: &Path) -> io::Result<File> {
    open_file(path, Some(CREATE_NEW))
}

fn open_file(path: &Path, create: Option<u32>) -> io::Result<File> {
    let descriptor = create.map(|_| owner_only_descriptor(false)).transpose()?;
    let attributes = descriptor.as_ref().map(security_attributes);
    let (access, disposition) = create.map_or((GENERIC_READ, OPEN_EXISTING), |disposition| {
        (GENERIC_READ | GENERIC_WRITE, disposition)
    });
    let path = wide(path.as_os_str());
    // SAFETY: `path` is NUL-terminated UTF-16, `attributes` is null or points
    // to a live descriptor, and no template file is passed.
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
    // SAFETY: CreateFileW succeeded, so `handle` is an open handle we own.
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

/// Whether `file` is owner-only: owned by the current user, with a non-null,
/// protected DACL that has no inherited entries and grants access to that user
/// and SYSTEM only. Deny entries and an empty DACL are allowed; a null DACL
/// grants everyone everything and is refused.
pub fn is_owner_only(file: &File) -> io::Result<bool> {
    let user = UserSid::current()?;
    let (mut owner, mut dacl, mut descriptor): (PSID, *mut ACL, PSECURITY_DESCRIPTOR) =
        (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: `file` is open and every out pointer is valid; `owner` and `dacl`
    // point into `descriptor`, freed only when `_descriptor` drops.
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _descriptor = LocalBox(descriptor);
    if owner.is_null() || descriptor.is_null() {
        return Err(invalid_data(
            "GetSecurityInfo returned no owner or descriptor",
        ));
    }
    // SAFETY: `owner` is a non-null SID pointer into live `descriptor`.
    if unsafe { IsValidSid(owner) } == 0 {
        return Err(invalid_data("the owner is not a valid SID"));
    }
    // SAFETY: IsValidSid accepted `owner`, so GetLengthSid returns its byte length.
    let owner_len = unsafe { GetLengthSid(owner) } as usize;
    // SAFETY: `owner` is readable for `owner_len` bytes while `_descriptor` lives.
    let owner = unsafe { std::slice::from_raw_parts(owner.cast::<u8>(), owner_len) };
    if owner != user.bytes() || dacl.is_null() {
        return Ok(false);
    }
    let (mut control, mut revision) = (0u16, 0u32);
    // SAFETY: `descriptor` is valid and both out pointers are writable.
    check(unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) })?;
    if control & SE_DACL_PROTECTED == 0 {
        return Ok(false);
    }
    // SAFETY: `dacl` is non-null and points into live `descriptor`.
    if unsafe { IsValidAcl(dacl) } == 0 {
        return Err(invalid_data("the DACL is not a valid ACL"));
    }
    let mut size = ACL_SIZE_INFORMATION::default();
    // SAFETY: `dacl` is valid and `size` matches `AclSizeInformation`.
    check(unsafe {
        GetAclInformation(
            dacl,
            ptr::from_mut(&mut size).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    })?;
    // SAFETY: `AclBytesInUse` contiguous bytes from `dacl` are initialized while `_descriptor` lives.
    let acl = unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), size.AclBytesInUse as usize) };
    entries_are_owner_only(acl, size.AceCount, user.bytes())
}

/// Converts a Win32 `BOOL` return value (nonzero = success) into `io::Result`.
pub(crate) fn check(ok: i32) -> io::Result<()> {
    (ok != 0).then_some(()).ok_or_else(io::Error::last_os_error)
}

/// A security descriptor granting full control to the current user and SYSTEM
/// only, owned by the current user and protected from inheritance.
pub(crate) fn owner_only_descriptor(directory: bool) -> io::Result<LocalBox> {
    let user = sid_string(UserSid::current()?.bytes())
        .ok_or_else(|| invalid_data("the user's SID is too short"))?;
    let inherit = if directory { "OICI" } else { "" };
    let sddl = wide(OsStr::new(&format!(
        "O:{user}D:P(A;{inherit};FA;;;{user})(A;{inherit};FA;;;SY)"
    )));
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated UTF-16; `LocalBox` frees `descriptor` with LocalFree.
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    })?;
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

/// Memory allocated by Win32 that must be freed with `LocalFree`.
pub(crate) struct LocalBox(pub(crate) *mut c_void);

impl Drop for LocalBox {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: allocated with LocalAlloc by Win32; freed once here.
            unsafe { LocalFree(self.0) };
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{fs, io::Write, path::PathBuf};

    /// Temporary directory removed on drop; its inherited ACL is not owner-only.
    pub(crate) struct Scratch(pub(crate) PathBuf);

    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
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

    #[test]
    fn a_private_directory_is_owner_only_and_an_ordinary_one_is_not() {
        let scratch = Scratch::new("directory");
        let is_private = |p: &Path| is_owner_only(&open_no_follow(p).unwrap()).unwrap();
        let private = scratch.0.join("private");
        create_private_directory(&private).unwrap();
        assert!(is_private(&private));
        // Children created by std inherit the entries, marked inherited.
        let inner = private.join("inner");
        fs::create_dir(&inner).unwrap();
        assert!(!is_private(&inner));

        let ordinary = scratch.0.join("ordinary");
        fs::create_dir(&ordinary).unwrap();
        assert!(!is_private(&ordinary));

        assert_eq!(
            create_private_directory(&private).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn a_private_file_is_owner_only_and_an_ordinary_one_is_not() {
        let scratch = Scratch::new("file");
        let private = scratch.0.join("private.json");
        {
            let mut file = open_private_file(&private, true).unwrap();
            file.write_all(b"{}").unwrap();
            assert!(is_owner_only(&file).unwrap());
        }
        // Reopening with or without create keeps contents and ACL.
        for create in [false, true] {
            let reopened = open_private_file(&private, create).unwrap();
            assert!(is_owner_only(&reopened).unwrap());
            assert_eq!(reopened.metadata().unwrap().len(), 2);
        }

        let ordinary = scratch.0.join("ordinary.json");
        fs::write(&ordinary, b"{}").unwrap();
        for create in [false, true] {
            let file = open_private_file(&ordinary, create).unwrap();
            assert!(!is_owner_only(&file).unwrap());
        }

        assert_eq!(
            open_private_file(&scratch.0.join("missing"), false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_created_file_is_new_and_owner_only() {
        let scratch = Scratch::new("create");
        let path = scratch.0.join("marker");
        let mut file = create_private_file(&path).unwrap();
        file.write_all(b"x").unwrap();
        assert!(is_owner_only(&file).unwrap());
        drop(file);
        assert_eq!(
            create_private_file(&path).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 1, "not truncated");
    }
}
