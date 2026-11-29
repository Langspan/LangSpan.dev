//! Reading binary SIDs and ACL entries, with every offset bounds-checked.
//!
//! This is safe code over byte slices: the Win32 calls that produce the bytes
//! are in `owner_only` and `token`. It compiles on every platform for its
//! tests, so the parsing that decides what counts as owner-only is checked
//! on Unix too; on Windows the same tests run beside the Win32 ones.

use std::io;

/// An entry that grants access (`ACCESS_ALLOWED_ACE_TYPE`).
pub(crate) const ALLOWED: u8 = 0;
/// An entry that denies access (`ACCESS_DENIED_ACE_TYPE`).
pub(crate) const DENIED: u8 = 1;
/// The entry flag of an entry inherited from a parent (`INHERITED_ACE`).
pub(crate) const INHERITED: u8 = 0x10;

/// SYSTEM's SID, S-1-5-18, in binary form: revision 1, one subauthority,
/// the NT authority (5) as 6 big-endian bytes, and 18 as a little-endian u32.
pub(crate) const LOCAL_SYSTEM_SID: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];

/// Whether the `count` entries of an ACL, whose bytes in use are `acl`, are
/// owner-only for the binary SID `user`: none is inherited, and every entry
/// that grants access names `user` or SYSTEM. Entries that deny access are
/// allowed, and so is an ACL with no entries, which grants nothing. Any other
/// entry type is not owner-only. A malformed ACL is an error, never a read
/// outside `acl`.
pub(crate) fn entries_are_owner_only(acl: &[u8], count: u32, user: &[u8]) -> io::Result<bool> {
    let malformed = || invalid_data("the DACL has a malformed entry");
    // An ACL header is 8 bytes. Each entry starts with a 4-byte ACE_HEADER
    // (type, flags, little-endian size), and an ACCESS_ALLOWED_ACE stores its
    // SID after a 4-byte access mask.
    let mut offset = 8;
    for _ in 0..count {
        let [kind, flags, low, high] = *acl
            .get(offset..)
            .and_then(<[u8]>::first_chunk::<4>)
            .ok_or_else(malformed)?;
        let length = usize::from(u16::from_le_bytes([low, high]));
        if length < 4 {
            return Err(malformed());
        }
        let entry = acl.get(offset..offset + length).ok_or_else(malformed)?;
        offset += length;
        if flags & INHERITED != 0 {
            return Ok(false);
        }
        match kind {
            DENIED => {}
            ALLOWED => {
                let sid = entry.get(8..).and_then(sid_prefix).ok_or_else(malformed)?;
                if sid != user && sid != LOCAL_SYSTEM_SID {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// The binary SID at the start of `bytes`, if one fits there: an 8-byte
/// revision-1 header and the 4-byte subauthorities it counts, at most 15.
pub(crate) fn sid_prefix(bytes: &[u8]) -> Option<&[u8]> {
    let (&revision, &count) = (bytes.first()?, bytes.get(1)?);
    if revision != 1 || count > 15 {
        return None;
    }
    bytes.get(..8 + 4 * usize::from(count))
}

/// A binary SID from [`sid_prefix`] in string form, such as `S-1-5-18`, as
/// `ConvertSidToStringSidW` and SDDL write it; `None` if it is shorter than
/// a SID's 8-byte header.
pub(crate) fn sid_string(sid: &[u8]) -> Option<String> {
    let (&[revision, _, ref authority @ ..], subauthorities) = sid.split_first_chunk::<8>()?;
    let authority = authority
        .iter()
        .fold(0u64, |value, &byte| (value << 8) | u64::from(byte));
    let mut text = if authority < 1 << 32 {
        format!("S-{revision}-{authority}")
    } else {
        format!("S-{revision}-0x{authority:012X}")
    };
    for &part in subauthorities.as_chunks::<4>().0 {
        text.push_str(&format!("-{}", u32::from_le_bytes(part)));
    }
    Some(text)
}

pub(crate) fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A user SID as Windows gives one: S-1-5-21-1-2-3-1001.
    const USER: &[u8] = &[
        1, 5, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0xE9, 3, 0, 0,
    ];
    /// Everyone, S-1-1-0.
    const EVERYONE: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];

    /// An ACL's bytes: the 8-byte header, then `entries`, each a type, flags
    /// and SID for an entry with a zero access mask.
    fn acl(entries: &[(u8, u8, &[u8])]) -> (Vec<u8>, u32) {
        let mut bytes = vec![2, 0, 0, 0, 0, 0, 0, 0];
        for &(kind, flags, sid) in entries {
            let length = u16::try_from(8 + sid.len()).unwrap();
            bytes.extend([kind, flags]);
            bytes.extend(length.to_le_bytes());
            bytes.extend([0; 4]);
            bytes.extend(sid);
        }
        (bytes, u32::try_from(entries.len()).unwrap())
    }

    #[test]
    fn grants_to_the_user_and_system_only_are_owner_only() {
        for entries in [
            &[(ALLOWED, 0, USER), (ALLOWED, 0, LOCAL_SYSTEM_SID)][..],
            &[(DENIED, 0, EVERYONE), (ALLOWED, 0, USER)],
            &[],
        ] {
            let (bytes, count) = acl(entries);
            assert!(entries_are_owner_only(&bytes, count, USER).unwrap());
        }
    }

    #[test]
    fn a_grant_to_anyone_else_an_inherited_entry_or_another_type_is_not() {
        let audit = 2;
        for entries in [
            &[(ALLOWED, 0, USER), (ALLOWED, 0, EVERYONE)][..],
            &[(ALLOWED, INHERITED, USER)],
            &[(DENIED, INHERITED, EVERYONE)],
            &[(audit, 0, USER)],
        ] {
            let (bytes, count) = acl(entries);
            assert!(!entries_are_owner_only(&bytes, count, USER).unwrap());
        }
        // Another account in the user's domain differs only in its last part.
        let mut other = USER.to_vec();
        other[24] = 0xEA;
        let (bytes, count) = acl(&[(ALLOWED, 0, &other)]);
        assert!(!entries_are_owner_only(&bytes, count, USER).unwrap());
    }

    #[test]
    fn a_malformed_acl_is_an_error_not_a_read_past_its_end() {
        // More entries claimed than the bytes hold.
        let (bytes, _) = acl(&[(ALLOWED, 0, USER)]);
        let error = entries_are_owner_only(&bytes, 2, USER).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        // An entry whose size runs past the end, or is too small to move on.
        for size in [u16::MAX, 0, 3] {
            let (mut bytes, count) = acl(&[(ALLOWED, 0, USER)]);
            bytes[10..12].copy_from_slice(&size.to_le_bytes());
            let error = entries_are_owner_only(&bytes, count, USER).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
        // A SID that declares more subauthorities than its entry holds.
        let (mut bytes, count) = acl(&[(ALLOWED, 0, LOCAL_SYSTEM_SID)]);
        bytes[17] = 2;
        let error = entries_are_owner_only(&bytes, count, USER).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        // Shorter than the ACL header.
        let error = entries_are_owner_only(&[2, 0, 0], 1, USER).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn sids_read_and_print_as_windows_writes_them() {
        assert_eq!(sid_prefix(USER), Some(USER));
        let mut longer = USER.to_vec();
        longer.extend([9, 9]);
        assert_eq!(sid_prefix(&longer), Some(USER));
        assert_eq!(sid_prefix(&USER[..27]), None);
        assert_eq!(sid_prefix(&[2, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0]), None);
        assert_eq!(sid_prefix(&[1, 16]), None);

        assert_eq!(sid_string(USER).unwrap(), "S-1-5-21-1-2-3-1001");
        assert_eq!(sid_string(LOCAL_SYSTEM_SID).unwrap(), "S-1-5-18");
        assert_eq!(sid_string(EVERYONE).unwrap(), "S-1-1-0");
        // An authority of 2^32 or more is written in hexadecimal.
        let wide = [1, 0, 0, 1, 0, 0, 0, 0];
        assert_eq!(sid_string(&wide).unwrap(), "S-1-0x000100000000");
        assert_eq!(sid_string(&[1, 0, 0, 0, 0, 0, 0]), None);
    }
}
