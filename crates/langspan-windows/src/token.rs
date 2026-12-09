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

use crate::{
    acl::{invalid_data, sid_prefix},
    owner_only::check,
};

/// Opens process `pid` with `PROCESS_QUERY_LIMITED_INFORMATION | access`.
pub(crate) fn open_process(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: OpenProcess takes no pointers and returns a new handle or null.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | access, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcess succeeded, so `raw` is an open handle we own.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// A process's user SID in binary form.
#[derive(PartialEq, Eq)]
pub(crate) struct UserSid(Vec<u8>);

impl UserSid {
    pub(crate) fn current() -> io::Result<Self> {
        // SAFETY: GetCurrentProcess returns a pseudo-handle always valid for this process.
        Self::of_process(unsafe { BorrowedHandle::borrow_raw(GetCurrentProcess()) })
    }

    pub(crate) fn of_pid(pid: u32) -> io::Result<Self> {
        Self::of_process(open_process(pid, 0)?.as_handle())
    }

    pub(crate) fn of_process(process: BorrowedHandle<'_>) -> io::Result<Self> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: `process` is open for the borrow's lifetime and `token` is a valid out pointer.
        check(unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) })?;
        // SAFETY: OpenProcessToken succeeded, so `token` is an open handle we own.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut needed = 0u32;
        // SAFETY: a null buffer of length 0 writes only `needed`.
        let sized = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        let error = io::Error::last_os_error();
        if sized != 0 || error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
            return Err(error);
        }
        if (needed as usize) < size_of::<TOKEN_USER>() {
            return Err(invalid_data("the token reported too small a TOKEN_USER"));
        }
        const { assert!(align_of::<TOKEN_USER>() <= align_of::<u64>()) };
        let mut buffer = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
        let length = buffer.len() * size_of::<u64>();
        let length_u32 =
            u32::try_from(length).map_err(|_| invalid_data("TOKEN_USER is too large"))?;
        // SAFETY: `buffer` is 8-byte aligned, writable for `length` bytes, and `token` has TOKEN_QUERY.
        check(unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                length_u32,
                &mut needed,
            )
        })?;
        // SAFETY: `buffer` is 8-byte aligned, initialized, and at least `TOKEN_USER` bytes long.
        let user = unsafe { buffer.as_ptr().cast::<TOKEN_USER>().read() };
        // SAFETY: `buffer`'s `length` bytes are initialized u64s.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length) };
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
    use windows_sys::Win32::{
        Security::{Authorization::ConvertSidToStringSidW, INHERITED_ACE},
        System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
    };

    #[test]
    fn the_user_sid_reads_as_windows_writes_it() {
        let user = UserSid::current().unwrap();
        let mut text = ptr::null_mut::<u16>();
        // SAFETY: `user.bytes()` is a valid SID; `_text` frees `text` with LocalFree.
        let ok =
            unsafe { ConvertSidToStringSidW(user.bytes().as_ptr().cast_mut().cast(), &mut text) };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        let _text = LocalBox(text.cast());
        let mut len = 0;
        // SAFETY: ConvertSidToStringSidW returns a NUL-terminated UTF-16 string.
        while unsafe { *text.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: the `len` units before NUL are initialized.
        let expected =
            String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) }).unwrap();
        assert_eq!(sid_string(user.bytes()), Some(expected));
    }

    #[test]
    fn the_acl_constants_are_win32s() {
        assert_eq!(u32::from(crate::acl::ALLOWED), ACCESS_ALLOWED_ACE_TYPE);
        assert_eq!(u32::from(crate::acl::DENIED), ACCESS_DENIED_ACE_TYPE);
        assert_eq!(u32::from(crate::acl::INHERITED), INHERITED_ACE);
    }
}
