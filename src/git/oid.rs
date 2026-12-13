//! A validated Git object ID: 40 hex digits in a SHA-1 repository or 64 in a
//! SHA-256 one. The text is kept as given, so uppercase hex stays uppercase,
//! matching the inline checks this type replaced.

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Oid(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidOid;

impl Oid {
    pub(crate) fn parse(_text: &str) -> Result<Self, InvalidOid> {
        Err(InvalidOid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA1: &str = "0123456789abcdef0123456789abcdef01234567";
    const SHA256: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn parse_accepts_lowercase_sha1_and_sha256_object_ids() {
        assert_eq!(Oid::parse(SHA1).map(|oid| oid.0), Ok(SHA1.to_owned()));
        assert_eq!(Oid::parse(SHA256).map(|oid| oid.0), Ok(SHA256.to_owned()));
    }

    #[test]
    fn parse_accepts_uppercase_hex_and_keeps_it_unnormalised() {
        let upper = SHA1.to_ascii_uppercase();
        assert_eq!(Oid::parse(&upper).map(|oid| oid.0), Ok(upper));
    }

    #[test]
    fn parse_rejects_lengths_next_to_sha1_and_sha256() {
        for length in [0, 39, 41, 63, 65] {
            let text = "a".repeat(length);
            assert_eq!(Oid::parse(&text), Err(InvalidOid), "{length}");
        }
    }

    #[test]
    fn parse_rejects_non_hex_and_surrounding_whitespace() {
        for text in [
            "g".repeat(40),
            format!("{}g", &SHA1[..39]),
            format!("{}\n", &SHA1[..39]),
            format!(" {}", &SHA256[..63]),
            "é".repeat(20),
        ] {
            assert_eq!(Oid::parse(&text), Err(InvalidOid), "{text:?}");
        }
    }
}
