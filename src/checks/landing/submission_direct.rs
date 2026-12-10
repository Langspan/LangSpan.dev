use super::{Error, Instant, Push, integrate, local, lock};
use crate::checks::landing::{Check, GIT_BUDGET, Landed, Target, shell_word};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Receipt {
    inputs: String,
    pending: Option<Pending>,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    base_oid: String,
    push: Push,
}

pub(in crate::checks::landing) struct Direct {
    dir: PathBuf,
    inputs: String,
}

impl Direct {
    pub(in crate::checks::landing) fn new(
        state: &Path,
        request_id: &str,
        target: &Target,
        check: Option<&Check>,
    ) -> Result<Self, Error> {
        let key = crate::ids::wire_id("land", &[&target.workspace_id, request_id]);
        let arguments = serde_json::to_string(&(
            &target.workspace_id,
            &target.remote,
            &target.onto,
            &target.name,
            &target.branches,
            (target.shape.rebase, target.shape.adapt_renames),
            check.map(|c| (&c.argv, c.timeout_s)),
        ))?;
        Ok(Self {
            dir: state.join("land-direct").join(key),
            inputs: crate::ids::wire_id("land-inputs", &[&arguments]),
        })
    }

    fn read(&self) -> Result<Option<Receipt>, Error> {
        local::read_private(&self.dir.join("receipt.json"), 4 * 1024 * 1024)?
            .map(|bytes| serde_json::from_slice(&bytes).map_err(Error::from))
            .transpose()
    }

    pub(in crate::checks::landing) fn same_request(&self) -> Result<(), Error> {
        match self.read()? {
            Some(receipt) if receipt.inputs != self.inputs => Err(
                "this request ID was already used with other arguments; nothing was fetched or pushed. Retry with the same arguments, or use a new request ID"
                    .into(),
            ),
            _ => Ok(()),
        }
    }

    fn write(&self, pending: Option<Pending>) -> Result<(), Error> {
        local::private_directory(&self.dir)?;
        let _lock = lock(&self.dir, "receipt.lock")?;
        let receipt = Receipt {
            inputs: self.inputs.clone(),
            pending,
        };
        local::replace_private(&self.dir, "receipt.json", &serde_json::to_vec(&receipt)?)
    }

    pub(super) fn pushing(&self, base: &str, push: &Push) -> Result<(), Error> {
        self.write(Some(Pending {
            base_oid: base.into(),
            push: push.clone(),
        }))
    }

    pub(super) fn rejected(&self) -> Result<(), Error> {
        self.write(None)
    }

    pub(super) fn recorded(&self) {
        if let Err(error) = self.write(None) {
            crate::text::log_line::log_json(&serde_json::json!({
                "level": "warn",
                "message": format!("the landing is recorded; clearing its receipt failed: {error}"),
            }));
        }
    }

    pub(in crate::checks::landing) fn recover(
        &self,
        state: &Path,
        root: &Path,
        target: &Target,
    ) -> Result<Option<Landed>, Error> {
        let Some(Receipt {
            pending: Some(pending),
            ..
        }) = self.read()?
        else {
            return Ok(None);
        };
        let langspan_core::Command::RecordLanding {
            commit_oid,
            tree_oid,
            inputs,
            ..
        } = &pending.push.record
        else {
            return Err("invalid direct landing push record".into());
        };
        let deadline = Instant::now() + GIT_BUDGET;
        let tip = integrate::remote_tip(root, &target.remote, &target.onto, deadline)?;
        if integrate::is_ancestor(root, commit_oid, &tip, deadline)? {
            let (landing, _) = pending.push.confirm(state, root)?;
            self.recorded();
            return Ok(Some(Landed::Landed {
                landing,
                attempts: Vec::new(),
                renames: Vec::new(),
                notes: Default::default(),
                waited_ms: 0,
                replayed: true,
                unfinished_push: None,
            }));
        }
        if tip == pending.base_oid {
            return Ok(None);
        }
        Ok(Some(Landed::PushUnknown {
            remote: target.remote.clone(),
            onto: target.onto.clone(),
            error: format!(
                "an earlier run of this request was stopped while pushing {commit_oid}; the remote has moved from {} and does not hold it. Check the remote branch, then land again with a new request ID",
                pending.base_oid
            ),
            target_oid: pending.base_oid,
            combined: integrate::Merged {
                commit: commit_oid.clone(),
                tree: tree_oid.clone(),
                inputs: inputs.clone(),
                renames: Vec::new(),
                notes: Default::default(),
            },
            remote_oid: Some(tip),
            verify: format!(
                "git -C {} ls-remote {} refs/heads/{}",
                shell_word(&root.to_string_lossy()),
                target.remote,
                target.onto
            ),
            attempts: Vec::new(),
        }))
    }
}
