use super::{Pull, call};
use serde::Deserialize;
use serde_json::Value;
use std::{path::Path, time::Instant};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MergeMethods {
    merge_commit_allowed: bool,
    squash_merge_allowed: bool,
}

impl MergeMethods {
    pub(super) fn read(
        gh: &Path,
        repository: &str,
        rules: &[Value],
        deadline: Instant,
    ) -> Result<Self, crate::Error> {
        let settings = [
            "repo",
            "view",
            repository,
            "--json",
            "mergeCommitAllowed,squashMergeAllowed",
        ];
        let mut methods: MergeMethods = serde_json::from_slice(&call(gh, &settings, deadline)?)?;
        for rule in rules {
            match rule.get("type").and_then(Value::as_str) {
                Some("required_linear_history") => methods.merge_commit_allowed = false,
                Some("pull_request") => {
                    if let Some(allowed) = rule
                        .pointer("/parameters/allowed_merge_methods")
                        .and_then(Value::as_array)
                    {
                        methods.merge_commit_allowed &= allowed.iter().any(|name| name == "merge");
                        methods.squash_merge_allowed &= allowed.iter().any(|name| name == "squash");
                    }
                }
                _ => {}
            }
        }
        Ok(methods)
    }

    pub(super) fn uses_squash(self) -> bool {
        !self.merge_commit_allowed && self.squash_merge_allowed
    }
}

impl Pull<'_> {
    pub(super) fn merge(
        &self,
        number: &str,
        head: &str,
        snapshot: bool,
        auto: bool,
    ) -> Result<(), crate::Error> {
        let methods = match self.methods {
            Some(methods) => methods,
            None => super::deadline::step(
                &format!("reading merge methods for {}", self.repository),
                super::deadline::call_limit(),
                |deadline| MergeMethods::read(self.gh, self.repository, &self.rules, deadline),
            )?,
        };
        let mut args = vec![
            "pr",
            "merge",
            number,
            "-R",
            self.repository,
            "--match-head-commit",
            head,
        ];
        let subject = format!("Merge promotion into {}", self.into);
        let body = format!("Promoted head {head}");
        if methods.merge_commit_allowed {
            args.extend(["--merge", "--subject", &subject, "--body", &body]);
        } else if methods.squash_merge_allowed {
            eprintln!(
                "{} disallows merge commits on {}. Requesting a squash merge.",
                self.repository, self.into
            );
            args.push("--squash");
        } else {
            return Err(format!(
                "{} disallows both merge commits and squash merges on {}. Enable one to promote.",
                self.repository, self.into
            )
            .into());
        }
        if snapshot {
            args.push("--delete-branch");
        }
        if auto {
            args.push("--auto");
        }
        if let Some(checkpoint) = self.checkpoint {
            checkpoint.reserve("merge")?;
        }
        let step = if auto {
            format!("enabling auto-merge on {number}")
        } else {
            format!("merging pull request {number}")
        };
        super::deadline::step(&step, super::deadline::call_limit(), |deadline| {
            call(self.gh, &args, deadline)
        })
        .map(drop)
    }
}
