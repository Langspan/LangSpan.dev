use serde::Deserialize;
use std::{collections::BTreeMap, path::Path, time::Instant};

/// Where the repository declares its landing gate.
pub(crate) const CONFIG_PATH: &str = ".langspan/land.json";
/// The largest configuration file read.
pub(crate) const CONFIG_LIMIT: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct File {
    version: u32,
    pub(crate) onto: String,
    remote: Option<String>,
    pub(crate) gate: Vec<String>,
    pub(crate) timeout_s: Option<u64>,
    pub(crate) close_issue: Option<Vec<String>>,
    pub(crate) max_batch: Option<usize>,
    pub(crate) snapshot: Option<bool>,
    pub(crate) commit_override: Option<bool>,
    pub(crate) promote: Option<bool>,
    pub(crate) repair_checks: Option<BTreeMap<String, Vec<String>>>,
    pub(crate) quarantine: Option<String>,
}

impl File {
    pub(crate) fn remote(&self) -> &str {
        self.remote.as_deref().unwrap_or("origin")
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, crate::Error> {
        Self::parse_at(bytes, None)
    }

    /// The file's `bytes`, read from Git at `revision` when one is given.
    pub(crate) fn parse_at(bytes: &[u8], revision: Option<&str>) -> Result<Self, crate::Error> {
        let path = Path::new(CONFIG_PATH);
        let file: Self = serde_json::from_slice(bytes).map_err(|e| {
            let message = format!("{CONFIG_PATH} is not valid: {e}");
            match revision {
                Some(revision) => crate::text::or_newer_at(revision, &e, message),
                None => crate::text::or_newer(path, &e, message),
            }
        })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landing_config_for_a_newer_build_is_refused_naming_the_file() {
        let field = br#"{"version":1,"onto":"main","gate":["true"],"from_the_future":1}"#;
        let error = File::parse_at(field, Some("abc123"))
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.starts_with(".langspan/land.json is not valid: unknown field `from_the_future`")
                && error
                    .ends_with("; if a newer LangSpan wrote it, upgrade, or change it at abc123"),
            "{error}"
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
        let error = File::parse(field).err().unwrap().to_string();
        assert!(
            error.ends_with(
                "; if a newer LangSpan wrote it, upgrade, or move .langspan/land.json aside"
            ),
            "{error}"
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
