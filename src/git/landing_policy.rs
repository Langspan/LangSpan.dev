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
        let file: Self = serde_json::from_slice(bytes)
            .map_err(|e| format!("{CONFIG_PATH} is not valid: {e}"))?;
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
        Self::parse(&bytes)
    }
}
