//! A process's user SID, read from its access token.

use std::{
    io,
    os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE},
    Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    },
};

use crate::acl::{invalid_data, sid_prefix};

/// A process's user SID in binary form.
#[derive(PartialEq, Eq)]
pub(crate) struct UserSid(Vec<u8>);

impl UserSid {
    pub(crate) fn current() -> io::Result<Self> {
        // SAFETY: GetCurrentProcess returns a pseudo-handle that is always
        // valid for the current process and needs no closing.
        Self::of_process(unsafe { BorrowedHandle::borrow_raw(GetCurrentProcess()) })
    }

    /// The user of process `pid`. Another user's process is usually refused
    /// with [`io::ErrorKind::PermissionDenied`].
    pub(crate) fn of_pid(pid: u32) -> io::Result<Self> {
        // SAFETY: OpenProcess takes no pointers; it returns a new handle that
        // nothing else owns, or null.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcess succeeded, so `raw` is an open handle we own.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        Self::of_process(process.as_handle())
    }

    /// The user of `process`, a handle opened with at least
    /// `PROCESS_QUERY_LIMITED_INFORMATION`. Another user's token is
    /// usually refused with [`io::ErrorKind::PermissionDenied`].
    pub(crate) fn of_process(process: BorrowedHandle<'_>) -> io::Result<Self> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: `process` is an open process handle for the borrow's
        // lifetime, and the out pointer is valid.
        if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcessToken succeeded, so `token` is an open handle
        // that nothing else owns.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut needed = 0u32;
        // SAFETY: with a null buffer of length zero the call writes nothing
        // but `needed`, the size it requires.
        let sized = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        // The sizing call must fail with ERROR_INSUFFICIENT_BUFFER; anything
        // else means `needed` is not a size to trust.
        let error = io::Error::last_os_error();
        if sized != 0 || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
            return Err(error);
        }
        if (needed as usize) < size_of::<TOKEN_USER>() {
            return Err(invalid_data("the token reported too small a TOKEN_USER"));
        }
        // u64 keeps the buffer 8-byte aligned for TOKEN_USER.
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        let length = buffer.len() * 8;
        let length_u32 =
            u32::try_from(length).map_err(|_| invalid_data("TOKEN_USER is too large"))?;
        // SAFETY: `buffer` is writable, 8-byte aligned and `length` bytes
        // long, at least the size the sizing call reported, and the token is
        // open with TOKEN_QUERY.
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length_u32,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the buffer is 8-byte aligned, initialized, and at least
        // size_of::<TOKEN_USER>() bytes long (checked above), and
        // GetTokenInformation wrote a TOKEN_USER at its start.
        let user = unsafe { buffer.as_ptr().cast::<TOKEN_USER>().read() };
        // SAFETY: the buffer's `length` bytes are initialized u64s, and any
        // initialized memory can be read as bytes.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length) };
        // The SID is stored in the same buffer, after the TOKEN_USER. It is
        // located by offset and read only through the bounds-checked slice.
        let outside = || invalid_data("the token's SID is outside its buffer");
        let offset = (user.User.Sid as usize)
            .checked_sub(buffer.as_ptr() as usize)
            .ok_or_else(outside)?;
        let sid = bytes
            .get(offset..)
            .and_then(sid_prefix)
            .ok_or_else(outside)?;
        Ok(Self(sid.to_vec()))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{acl::sid_string, owner_only::LocalBox};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;

    /// The SID read from the token prints as Windows' own conversion does,
    /// which checks both the token read and `sid_string` against Win32.
    #[test]
    fn the_user_sid_reads_as_windows_writes_it() {
        let user = UserSid::current().unwrap();
        let mut text = ptr::null_mut::<u16>();
        // SAFETY: a valid SID (the bytes are a whole SID) and a valid out
        // pointer; the string is freed with LocalFree when `_text` drops.
        let converted =
            unsafe { ConvertSidToStringSidW(user.bytes().as_ptr().cast_mut().cast(), &mut text) };
        assert_ne!(converted, 0, "{}", io::Error::last_os_error());
        let _text = LocalBox(text.cast());
        let mut length = 0;
        // SAFETY: on success the call returns a NUL-terminated string.
        while unsafe { *text.add(length) } != 0 {
            length += 1;
        }
        // SAFETY: the `length` units before the NUL are initialized.
        let expected = String::from_utf16(unsafe { std::slice::from_raw_parts(text, length) });
        assert_eq!(sid_string(user.bytes()), Some(expected.unwrap()));
    }

    /// The constants `acl` defines for every platform are Win32's.
    #[test]
    fn the_acl_constants_are_win32s() {
        use windows_sys::Win32::{
            Security::INHERITED_ACE,
            System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
        };
        assert_eq!(u32::from(crate::acl::ALLOWED), ACCESS_ALLOWED_ACE_TYPE);
        assert_eq!(u32::from(crate::acl::DENIED), ACCESS_DENIED_ACE_TYPE);
        assert_eq!(u32::from(crate::acl::INHERITED), INHERITED_ACE);
    }
}
