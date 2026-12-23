use serde::Deserialize;
use std::{collections::BTreeMap, path::Path, time::Instant};

/// Where the repository declares its landing gate.
pub(crate) const CONFIG_PATH: &str = ".langspan/land.json";
/// The largest configuration file read.
pub(crate) const CONFIG_LIMIT: usize = 64 * 1024;

const MAX_IGNORED_NAMED: usize = 8;
const MAX_NAME_BYTES: usize = 64;
const THIS_RELEASE: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
pub(crate) struct File {
    version: u32,
    requires: Option<String>,
    pub(crate) onto: String,
    remote: Option<String>,
    pub(crate) gate: Vec<String>,
    pub(crate) timeout_s: Option<u64>,
    pub(crate) close_issue: Option<Vec<String>>,
    pub(crate) issue_ci: Option<Vec<String>>,
    pub(crate) promote: Option<bool>,
    pub(crate) quarantine: Option<String>,
    /// Paths of the base, besides `.langspan/` and the gate script's own
    /// directory, that the gate reads from its policy checkout (issue #1886).
    pub(crate) policy: Option<Vec<String>>,
    #[serde(flatten)]
    #[cfg_attr(test, serde(skip_serializing))]
    keys_this_build_ignores: BTreeMap<String, serde::de::IgnoredAny>,
}

fn quoted_within_bound(name: &str) -> String {
    let mut cut = String::new();
    for c in name.chars() {
        if cut.len() + c.len_utf8() > MAX_NAME_BYTES {
            break;
        }
        cut.push(c);
    }
    format!("{cut:?}")
}

const KNOWN_KEYS: &[&str] = &[
    "version",
    "requires",
    "onto",
    "remote",
    "gate",
    "timeout_s",
    "close_issue",
    "issue_ci",
    "promote",
    "quarantine",
    "policy",
];

/// Keys only promotion read. A file that still has them loads without a word.
const RETIRED_KEYS: &[&str] = &["max_batch", "snapshot", "commit_override", "repair_checks"];

fn within_one_edit_or_transposition(a: &[char], b: &[char]) -> bool {
    let (longer, shorter) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    match longer.len() - shorter.len() {
        0 => {
            let differing: Vec<(usize, char, char)> = longer
                .iter()
                .zip(shorter)
                .enumerate()
                .filter(|(_, (x, y))| x != y)
                .map(|(at, (x, y))| (at, *x, *y))
                .collect();
            match differing.as_slice() {
                [] | [_] => true,
                [(first, x1, y1), (second, x2, y2)] => *second == first + 1 && x1 == y2 && x2 == y1,
                _ => false,
            }
        }
        1 => {
            let split = longer
                .iter()
                .zip(shorter)
                .position(|(x, y)| x != y)
                .unwrap_or(shorter.len());
            longer.iter().skip(split + 1).eq(shorter.iter().skip(split))
        }
        _ => false,
    }
}

fn known_key_resembling(unknown: &str) -> Option<&'static str> {
    let unknown: Vec<char> = unknown.to_lowercase().chars().collect();
    KNOWN_KEYS.iter().copied().find(|known| {
        let known: Vec<char> = known.chars().collect();
        within_one_edit_or_transposition(&unknown, &known)
    })
}

fn release_numbers(version: &str) -> Option<Vec<u64>> {
    let numbers = version
        .split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        })
        .collect::<Option<Vec<u64>>>()?;
    (numbers.len() == 3).then_some(numbers)
}

fn is_at_least(build: &str, required: &[u64]) -> bool {
    let without_metadata = build.split('+').next().unwrap_or(build);
    let (core, pre_release) = match without_metadata.split_once('-') {
        Some((core, _)) => (core, true),
        None => (without_metadata, false),
    };
    release_numbers(core).is_some_and(|core| {
        core.as_slice() > required || (core.as_slice() == required && !pre_release)
    })
}

impl File {
    pub(crate) fn remote(&self) -> &str {
        self.remote.as_deref().unwrap_or("origin")
    }

    pub(crate) fn ignored(&self) -> Vec<String> {
        self.keys_this_build_ignores
            .keys()
            .take(MAX_IGNORED_NAMED)
            .map(|key| quoted_within_bound(key))
            .collect()
    }

    pub(crate) fn ignored_warning(&self) -> Option<String> {
        let keys = self.ignored();
        let unnamed = self.keys_this_build_ignores.len() - keys.len();
        (!keys.is_empty()).then(|| {
            let more = if unnamed > 0 {
                format!(" and {unnamed} more")
            } else {
                String::new()
            };
            format!(
                "{CONFIG_PATH} has keys this LangSpan ({THIS_RELEASE}) does not read: {}{more}; they are ignored. Upgrade LangSpan to use them",
                keys.join(", ")
            )
        })
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, crate::Error> {
        Self::parse_at(bytes, None)
    }

    /// The file's `bytes`, read from Git at `revision` when one is given.
    pub(crate) fn parse_at(bytes: &[u8], revision: Option<&str>) -> Result<Self, crate::Error> {
        let path = Path::new(CONFIG_PATH);
        let mut file: Self = serde_json::from_slice(bytes).map_err(|e| {
            let message = format!("{CONFIG_PATH} is not valid: {e}");
            match revision {
                Some(revision) => crate::text::or_newer_at(revision, &e, message),
                None => crate::text::or_newer(path, &e, message),
            }
        })?;
        file.keys_this_build_ignores
            .retain(|key, _| !RETIRED_KEYS.contains(&key.as_str()));
        if file.version > 1 {
            let unknown = format!("version {}", file.version);
            return Err(match revision {
                Some(revision) => crate::text::written_by_newer_at(path, revision, &unknown),
                None => crate::text::written_by_newer(path, &unknown),
            }
            .into());
        }
        if file.version != 1 {
            return Err(format!(
                "{CONFIG_PATH} has version {}; this LangSpan reads version 1",
                file.version
            )
            .into());
        }
        if let Some((typo, meant)) = file
            .keys_this_build_ignores
            .keys()
            .find_map(|key| known_key_resembling(key).map(|meant| (key, meant)))
        {
            let (at, fix) = match revision {
                Some(revision) => (format!(" at {revision}"), format!("at {revision}")),
                None => (String::new(), format!("in {CONFIG_PATH}")),
            };
            return Err(format!(
                "{CONFIG_PATH}{at} has key {}; did you mean `{meant}`? Fix the key {fix}, or upgrade LangSpan if a later release reads it",
                quoted_within_bound(typo)
            )
            .into());
        }
        if let Some(required) = &file.requires {
            refuse_unless_this_build_meets(required, THIS_RELEASE, revision)?;
        }
        Ok(file)
    }

    pub(crate) fn read(
        root: &Path,
        revision: &str,
        deadline: Instant,
    ) -> Result<Self, crate::Error> {
        let spec = format!("{revision}:{CONFIG_PATH}");
        let (status, bytes) = crate::git::run_with_env(
            root,
            &["cat-file", "blob", &spec],
            &[],
            deadline,
            CONFIG_LIMIT,
        )?;
        if !status.success() {
            return Err(format!(
                "{revision} has no {CONFIG_PATH}, which names the integration branch and its gate (ADR 0054); nothing was landed"
            )
            .into());
        }
        Self::parse_at(&bytes, Some(revision))
    }
}

fn refuse_unless_this_build_meets(
    required: &str,
    build: &str,
    revision: Option<&str>,
) -> Result<(), crate::Error> {
    let Some(numbers) = release_numbers(required) else {
        return Err(format!(
            "{CONFIG_PATH} has requires {}; give a LangSpan release as MAJOR.MINOR.PATCH, such as \"{build}\"",
            quoted_within_bound(required)
        )
        .into());
    };
    if is_at_least(build, &numbers) {
        return Ok(());
    }
    let (at, instead) = match revision {
        Some(revision) => (
            format!(" at {revision}"),
            format!("change it at {revision}"),
        ),
        None => (String::new(), format!("move {CONFIG_PATH} aside")),
    };
    Err(format!(
        "{CONFIG_PATH}{at} requires LangSpan {required} or later, and this is {build}; install LangSpan {required} or later, or {instead}"
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_admits_this_release_and_earlier_and_refuses_a_later_or_malformed_one() {
        assert!(refuse_unless_this_build_meets("0.56.0", "0.56.0", None).is_ok());
        assert!(refuse_unless_this_build_meets("0.9.9", "0.56.0", None).is_ok());
        assert!(refuse_unless_this_build_meets("0.56.0", "0.56.0+build.7", None).is_ok());
        assert_eq!(
            refuse_unless_this_build_meets("0.57.0", "0.56.0", Some("abc123"))
                .unwrap_err()
                .to_string(),
            ".langspan/land.json at abc123 requires LangSpan 0.57.0 or later, and this is 0.56.0; install LangSpan 0.57.0 or later, or change it at abc123"
        );
        assert!(
            refuse_unless_this_build_meets("0.57.0", "0.57.0-rc.1", Some("HEAD"))
                .unwrap_err()
                .to_string()
                .contains("install LangSpan 0.57.0 or later, or change it at HEAD"),
            "a pre-release is earlier than its release"
        );
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.3-rc.1",
            "1..3",
            "+1.2.3",
        ] {
            assert!(
                refuse_unless_this_build_meets(bad, "0.56.0", None)
                    .unwrap_err()
                    .to_string()
                    .contains("give a LangSpan release as MAJOR.MINOR.PATCH"),
                "{bad}"
            );
        }
    }

    #[test]
    fn known_keys_names_every_file_field_and_no_two_are_one_edit_apart() {
        let every_key: serde_json::Map<String, serde_json::Value> = KNOWN_KEYS
            .iter()
            .map(|key| {
                let value = match *key {
                    "version" => serde_json::json!(1),
                    "requires" => serde_json::json!("0.0.1"),
                    "onto" | "remote" | "quarantine" => serde_json::json!("main"),
                    "gate" | "close_issue" | "issue_ci" | "policy" => serde_json::json!(["true"]),
                    "timeout_s" => serde_json::json!(1),
                    "promote" => serde_json::json!(true),
                    other => panic!("give {other} a value here"),
                };
                ((*key).to_owned(), value)
            })
            .collect();
        let file = File::parse(&serde_json::to_vec(&every_key).unwrap()).unwrap();
        assert!(file.ignored().is_empty(), "{:?}", file.ignored());
        let fields: std::collections::BTreeSet<String> = serde_json::to_value(&file)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let known: std::collections::BTreeSet<String> =
            KNOWN_KEYS.iter().map(|key| (*key).to_owned()).collect();
        assert_eq!(fields, known);
        assert_eq!(KNOWN_KEYS.len(), known.len(), "no key listed twice");
        for (at, a) in KNOWN_KEYS.iter().enumerate() {
            for b in KNOWN_KEYS.iter().skip(at + 1) {
                let (a_chars, b_chars): (Vec<char>, Vec<char>) =
                    (a.chars().collect(), b.chars().collect());
                assert!(
                    !within_one_edit_or_transposition(&a_chars, &b_chars),
                    "{a} and {b} are one edit apart"
                );
            }
        }
    }

    #[test]
    fn a_key_one_edit_or_a_case_away_from_a_known_key_is_refused_naming_it() {
        let with =
            |key: &str| format!(r#"{{"version":1,"onto":"main","gate":["true"],"{key}":"x"}}"#);
        for (typo, meant) in [
            ("requries", "requires"),
            ("Requires", "requires"),
            ("require", "requires"),
            ("remot", "remote"),
            ("gate_", "gate"),
            ("Timeout_S", "timeout_s"),
            ("qaurantine", "quarantine"),
        ] {
            let error = File::parse_at(with(typo).as_bytes(), Some("abc123"))
                .err()
                .unwrap_or_else(|| panic!("{typo} was not refused"))
                .to_string();
            assert_eq!(
                error,
                format!(
                    ".langspan/land.json at abc123 has key \"{typo}\"; did you mean `{meant}`? Fix the key at abc123, or upgrade LangSpan if a later release reads it"
                )
            );
        }
        let error = File::parse(with("remot").as_bytes())
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("Fix the key in .langspan/land.json, or upgrade"),
            "{error}"
        );
        for unknown in ["protected", "_comment", "from_the_future", "gate_policy"] {
            assert!(
                File::parse(with(unknown).as_bytes()).is_ok(),
                "{unknown} is ignored"
            );
        }
        File::parse(include_bytes!("../../.langspan/land.json")).unwrap();
    }

    #[test]
    fn keys_only_promotion_read_load_without_a_warning() {
        let file = File::parse(
            br#"{"version":1,"onto":"main","gate":["true"],"promote":false,"snapshot":true,"commit_override":true,"max_batch":0,"repair_checks":{"":[]},"zz":1}"#,
        )
        .unwrap();
        assert_eq!(file.promote, Some(false));
        assert_eq!(file.ignored(), [r#""zz""#]);
    }

    #[test]
    fn a_key_this_build_does_not_know_is_named_in_a_bounded_warning() {
        let file = File::parse(
            br#"{"version":1,"onto":"main","gate":["true"],"from_the_future":{"a":[1]},"zz":null}"#,
        )
        .unwrap();
        assert_eq!(file.ignored(), [r#""from_the_future""#, r#""zz""#]);
        let warning = file.ignored_warning().unwrap();
        assert!(
            warning.starts_with(".langspan/land.json has keys this LangSpan (")
                && warning.ends_with(
                    r#") does not read: "from_the_future", "zz"; they are ignored. Upgrade LangSpan to use them"#
                ),
            "{warning}"
        );
        let many: String = (0..20).map(|n| format!(r#","k{n}\n":1"#)).collect();
        let long = format!("a{}", "é".repeat(100));
        let file = File::parse(
            format!(r#"{{"version":1,"onto":"main","gate":["true"],"{long}":1{many}}}"#).as_bytes(),
        )
        .unwrap();
        let warning = file.ignored_warning().unwrap();
        assert!(warning.contains("and 13 more"), "{warning}");
        assert!(!warning.contains('\n'), "{warning}");
        let cut = format!("\"a{}\"", "é".repeat(31));
        assert!(warning.contains(&cut), "cut on a character: {warning}");
        let known = File::parse(br#"{"version":1,"onto":"main","gate":["true"]}"#).unwrap();
        assert_eq!(known.ignored_warning(), None);
    }

    #[test]
    fn a_landing_config_for_a_newer_build_is_refused_naming_the_file() {
        let field = br#"{"version":1,"onto":"main","gate":["true"],"from_the_future":1}"#;
        let read = File::parse_at(field, Some("abc123")).unwrap();
        assert_eq!(read.ignored(), [r#""from_the_future""#]);
        assert_eq!(
            File::parse(field).unwrap().ignored(),
            [r#""from_the_future""#]
        );
        assert_eq!(
            File::parse_at(
                br#"{"version":2,"onto":"main","gate":["true"]}"#,
                Some("abc123")
            )
            .err()
            .unwrap()
            .to_string(),
            ".langspan/land.json at abc123 was written by a newer LangSpan (`version 2` is unknown to this build); upgrade, or change it at abc123"
        );
        assert_eq!(
            File::parse(br#"{"version":2,"onto":"main","gate":["true"]}"#)
                .err()
                .unwrap()
                .to_string(),
            ".langspan/land.json was written by a newer LangSpan (`version 2` is unknown to this build); upgrade, or move .langspan/land.json aside"
        );
    }
}
