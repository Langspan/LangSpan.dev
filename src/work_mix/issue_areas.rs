//! The `area:` label of each issue the dashboard last read from GitHub, and
//! the work-mix policy's limit per area (issue #760), kept in the state
//! directory so a hook can tell a session its issue's area is at the limit
//! without calling `gh`, the network or the policy's parser itself. The
//! dashboard is the only writer; a hook only reads. The file holds issue
//! numbers, label names and one number, never titles or bodies. It is
//! GitHub's text: a reader bounds it and treats every name as data.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

use crate::{Error, fs::local};

/// Where a repository declares its work-mix policy.
pub(crate) const POLICY_PATH: &str = ".langspan/work-mix.json";
/// The file's name in the state directory.
const FILE: &str = "issue-areas.json";
/// The most bytes read: 1000 issues of each kind, an area of 80 characters.
const LIMIT: u64 = 512 * 1024;
const VERSION: u64 = 1;

/// The areas of the issues, and the most sessions the policy allows in one
/// area, when it sets a limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Areas {
    version: u64,
    pub(crate) per_area: Option<u64>,
    /// Issue number to its first `area: NAME` label.
    pub(crate) areas: BTreeMap<u64, String>,
}

impl Areas {
    pub(crate) fn new(per_area: Option<u64>, areas: BTreeMap<u64, String>) -> Self {
        Self {
            version: VERSION,
            per_area,
            areas,
        }
    }
}

/// Replace the file with `areas`, owner-only, through a rename so a reader
/// never sees half of it; nothing is written when the file already says so.
pub(crate) fn write(state_dir: &Path, areas: &Areas) -> Result<(), Error> {
    if read(state_dir).as_ref() == Some(areas) {
        return Ok(());
    }
    let bytes =
        serde_json::to_vec(areas).map_err(|error| format!("cannot write {FILE}: {error}"))?;
    local::replace_private(state_dir, FILE, &bytes)
}

/// The areas last written; none when there is no file, or it is too large,
/// not valid or of another version, so a hook says nothing it cannot back.
pub(crate) fn read(state_dir: &Path) -> Option<Areas> {
    let bytes = local::read_private(&state_dir.join(FILE), LIMIT)
        .ok()
        .flatten()?;
    let file: Areas = serde_json::from_slice(&bytes).ok()?;
    (file.version == VERSION).then_some(file)
}

/// The first `#N` in `text`, of 1 to 9 digits and not inside a word, a
/// longer number or a character reference such as `&#39;`.
pub(crate) fn issue_named(text: &str) -> Option<u64> {
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    let bytes = text.as_bytes();
    text.match_indices('#').find_map(|(at, _)| {
        let before = at.checked_sub(1).and_then(|i| bytes.get(i));
        let rest = text.get(at + 1..)?;
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let inside = word(before) || before == Some(&b'&') || word(rest.as_bytes().get(digits));
        (!inside && (1..=9).contains(&digits)).then(|| rest.get(..digits)?.parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ls-areas-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::fs::local::private_directory(&dir).unwrap();
        dir
    }

    #[test]
    fn what_the_dashboard_wrote_is_what_a_hook_reads() {
        let dir = temporary("round");
        let areas = BTreeMap::from([(7, "area: B".to_owned()), (9, "area: C".to_owned())]);
        let first = Areas::new(Some(2), areas);
        write(&dir, &first).unwrap();
        assert_eq!(read(&dir), Some(first));
        let none = Areas::new(None, BTreeMap::new());
        write(&dir, &none).unwrap();
        assert_eq!(read(&dir), Some(none));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_foreign_or_broken_file_reads_as_no_areas() {
        let dir = temporary("bad");
        assert_eq!(read(&dir), None);
        for text in [
            "not json",
            r#"{"version":2,"per_area":1,"areas":{"1":"area: B"}}"#,
        ] {
            std::fs::write(dir.join(FILE), text).unwrap();
            assert_eq!(read(&dir), None, "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
