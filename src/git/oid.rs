//! A validated Git object ID: 40 hex digits in a SHA-1 repository or 64 in a
//! SHA-256 one. The text is kept as given, so uppercase hex stays uppercase,
//! matching the inline checks this type replaced.

use std::{fmt, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Oid(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidOid;

impl Oid {
    pub(crate) fn parse(text: &str) -> Result<Self, InvalidOid> {
        Self::is_valid(text)
            .then(|| Self(text.to_owned()))
            .ok_or(InvalidOid)
    }

    pub(crate) fn is_valid(text: &str) -> bool {
        matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn into_string(self) -> String {
        self.0
    }
}

impl FromStr for Oid {
    type Err = InvalidOid;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl TryFrom<&str> for Oid {
    type Error = InvalidOid;

    fn try_from(text: &str) -> Result<Self, Self::Error> {
        Self::parse(text)
    }
}

impl TryFrom<String> for Oid {
    type Error = InvalidOid;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if Self::is_valid(&text) {
            Ok(Self(text))
        } else {
            Err(InvalidOid)
        }
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl AsRef<str> for Oid {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<Oid> for String {
    fn from(oid: Oid) -> Self {
        oid.into_string()
    }
}

impl std::error::Error for InvalidOid {}

impl fmt::Display for InvalidOid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a Git object ID (40 or 64 hex digits)")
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

    #[test]
    fn object_id_lengths_are_checked_only_by_oid() {
        use std::{fs, path::Path};

        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        let needles = [
            "len() == 40",
            "len() != 40",
            "len(), 40 | 64",
            "(40..=64)",
            "40 | 64)",
        ];
        let mut dirs = vec![src.to_owned()];
        let mut violations = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    dirs.push(path);
                    continue;
                }
                let relative = path.strip_prefix(src).unwrap();
                if path.extension().is_none_or(|ext| ext != "rs")
                    || relative == Path::new("git/oid.rs")
                {
                    continue;
                }
                for (index, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                    if needles.iter().any(|needle| line.contains(needle)) {
                        violations.push(format!("src/{}:{}", relative.display(), index + 1));
                    }
                }
            }
        }
        violations.sort();
        assert!(
            violations.is_empty(),
            "inline object ID length checks:\n{}",
            violations.join("\n")
        );
    }
}
