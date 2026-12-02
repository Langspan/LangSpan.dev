//! Bounds-checked parsing of binary SIDs and ACL entries (compiled on all
//! platforms for tests; Win32 callers live in `owner_only` and `token`).

use std::{fmt::Write, io};

/// `ACCESS_ALLOWED_ACE_TYPE`.
pub(crate) const ALLOWED: u8 = 0;
/// `ACCESS_DENIED_ACE_TYPE`.
pub(crate) const DENIED: u8 = 1;
/// `INHERITED_ACE`.
pub(crate) const INHERITED: u8 = 0x10;
/// Binary SID for SYSTEM (`S-1-5-18`).
pub(crate) const LOCAL_SYSTEM_SID: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];

/// Returns whether the `count` entries in `acl` are owner-only for `user`:
/// no inherited entry, and every allow entry names `user` or SYSTEM. Deny
/// entries and an empty ACL are allowed; any other entry type is refused.
pub(crate) fn entries_are_owner_only(acl: &[u8], count: u32, user: &[u8]) -> io::Result<bool> {
    let malformed = || invalid_data("the DACL has a malformed entry");
    // Skip the 8-byte ACL header. Each ACE begins with a 4-byte header (type,
    // flags, LE size); ACCESS_ALLOWED_ACE puts the SID after a 4-byte mask.
    let mut rest = acl.get(8..).unwrap_or(&[]);
    for _ in 0..count {
        let &[kind, flags, low, high] = rest.first_chunk::<4>().ok_or_else(malformed)?;
        let length = usize::from(u16::from_le_bytes([low, high]));
        if length < 4 {
            return Err(malformed());
        }
        let (entry, tail) = rest.split_at_checked(length).ok_or_else(malformed)?;
        rest = tail;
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

/// Returns the revision-1 binary SID prefix of `bytes` (8-byte header + up to
/// 15 4-byte subauthorities).
pub(crate) fn sid_prefix(bytes: &[u8]) -> Option<&[u8]> {
    let (&revision, &count) = (bytes.first()?, bytes.get(1)?);
    if revision != 1 || count > 15 {
        return None;
    }
    bytes.get(..8 + 4 * usize::from(count))
}

/// Formats a binary SID as `S-1-5-18`, matching `ConvertSidToStringSidW`.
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
        let _ = write!(text, "-{}", u32::from_le_bytes(part));
    }
    Some(text)
}

pub(crate) fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S-1-5-21-1-2-3-1001.
    const USER: &[u8] = &[
        1, 5, 0, 0, 0, 0, 0, 5, 21, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0xE9, 3, 0, 0,
    ];
    /// S-1-1-0 (Everyone).
    const EVERYONE: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];

    fn acl(entries: &[(u8, u8, &[u8])]) -> (Vec<u8>, u32) {
        let mut bytes = vec![2, 0, 0, 0, 0, 0, 0, 0];
        for &(kind, flags, sid) in entries {
            bytes.extend([kind, flags]);
            bytes.extend(u16::try_from(8 + sid.len()).unwrap().to_le_bytes());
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
        let mut other = USER.to_vec();
        other[24] = 0xEA;
        let (bytes, count) = acl(&[(ALLOWED, 0, &other)]);
        assert!(!entries_are_owner_only(&bytes, count, USER).unwrap());
    }

    #[test]
    fn a_malformed_acl_is_an_error_not_a_read_past_its_end() {
        let assert_malformed = |bytes: &[u8], count| {
            assert_eq!(
                entries_are_owner_only(bytes, count, USER)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        };
        let (bytes, _) = acl(&[(ALLOWED, 0, USER)]);
        assert_malformed(&bytes, 2);
        for size in [u16::MAX, 0, 3] {
            let (mut bytes, count) = acl(&[(ALLOWED, 0, USER)]);
            bytes[10..12].copy_from_slice(&size.to_le_bytes());
            assert_malformed(&bytes, count);
        }
        let (mut bytes, count) = acl(&[(ALLOWED, 0, LOCAL_SYSTEM_SID)]);
        bytes[17] = 2;
        assert_malformed(&bytes, count);
        assert_malformed(&[2, 0, 0], 1);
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

        assert_eq!(sid_string(USER).as_deref(), Some("S-1-5-21-1-2-3-1001"));
        assert_eq!(sid_string(LOCAL_SYSTEM_SID).as_deref(), Some("S-1-5-18"));
        assert_eq!(sid_string(EVERYONE).as_deref(), Some("S-1-1-0"));
        let wide = [1, 0, 0, 1, 0, 0, 0, 0];
        assert_eq!(sid_string(&wide).as_deref(), Some("S-1-0x000100000000"));
        assert_eq!(sid_string(&[1, 0, 0, 0, 0, 0, 0]), None);
    }
}
