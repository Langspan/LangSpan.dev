//! Read cached issue areas for the work-in-progress hook.

use std::{collections::BTreeMap, path::Path};

use serde::{Deserialize, Serialize};

use crate::fs::local;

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

    #[test]
    fn a_prompt_names_the_first_issue_number_outside_words() {
        for (text, want) in [
            ("Resolve issue #741 in Langspan/LangSpan.dev", Some(741)),
            ("#22 and #34", Some(22)),
            ("(#5)", Some(5)),
            ("Fixes #12.", Some(12)),
            ("a#3 then #4", Some(4)),
            ("&#39; then #8", Some(8)),
            ("#4x then #9", Some(9)),
            ("#1234567890 is too long", None),
            ("# heading and #", None),
            ("no number", None),
        ] {
            assert_eq!(issue_named(text), want, "{text}");
        }
    }

    fn temporary(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ls-areas-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::fs::local::private_directory(&dir).unwrap();
        dir
    }

    #[test]
    fn what_the_dashboard_wrote_is_what_a_hook_reads() {
        let dir = temporary("round");
        for (bytes, per_area, areas) in [
            (
                r#"{"version":1,"per_area":2,"areas":{"7":"area: B","9":"area: C"}}"#,
                Some(2),
                BTreeMap::from([(7, "area: B".to_owned()), (9, "area: C".to_owned())]),
            ),
            (
                r#"{"version":1,"per_area":null,"areas":{}}"#,
                None,
                BTreeMap::new(),
            ),
        ] {
            local::replace_private(&dir, FILE, bytes.as_bytes()).unwrap();
            assert_eq!(
                read(&dir),
                Some(Areas {
                    version: VERSION,
                    per_area,
                    areas
                })
            );
        }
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
