use super::{Error, Instant, Push, integrate, local, lock};
use crate::checks::landing::{Check, GIT_BUDGET, Landed, Target, shell_word};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Receipt {
    inputs: String,
    pending: Option<Pending>,
    #[serde(default)]
    workspace: Option<String>,
    #[serde(default)]
    retire: Option<Retire>,
    #[serde(default)]
    revision: u64,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    base_oid: String,
    push: Push,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Retire {
    WhenLandingAgesOut(String),
    WhenEmptyRecordFills,
}

impl Retire {
    fn from_newest(landings: &[langspan_core::Landing]) -> Self {
        landings
            .first()
            .map_or(Self::WhenEmptyRecordFills, |newest| {
                Self::WhenLandingAgesOut(newest.landing_id.clone())
            })
    }

    fn aged_out(&self, landings: &[langspan_core::Landing]) -> bool {
        match self {
            Self::WhenLandingAgesOut(id) => landings.iter().all(|l| &l.landing_id != id),
            Self::WhenEmptyRecordFills => landings.len() >= langspan_core::MAX_LANDINGS,
        }
    }
}

const LEFT_BY_A_STOPPED_PRUNE: &str = ".retired-";

pub(in crate::checks::landing) struct Direct {
    state: PathBuf,
    dir: PathBuf,
    workspace: String,
    request_id: String,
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
            state: state.to_owned(),
            dir: state.join("land-direct").join(key),
            workspace: target.workspace_id.clone(),
            request_id: request_id.to_owned(),
            inputs: crate::ids::wire_id("land-inputs", &[&arguments]),
        })
    }

    fn read(&self) -> Result<Option<Receipt>, Error> {
        read(&self.dir)
    }

    pub(in crate::checks::landing) fn same_request(&self) -> Result<(), Error> {
        if self
            .read()?
            .is_some_and(|receipt| receipt.inputs != self.inputs)
        {
            return Err(
                "this request ID was already used with other arguments; nothing was fetched or pushed. Retry with the same arguments, or use a new request ID"
                    .into(),
            );
        }
        if let Err(error) = self.remove_settled_receipts_aged_out_of_the_record() {
            crate::text::log_line::log_json(&serde_json::json!({
                "level": "warn",
                "message": format!("removing aged-out direct landing receipts failed: {error}"),
            }));
        }
        Ok(())
    }

    fn remove_settled_receipts_aged_out_of_the_record(&self) -> Result<(), Error> {
        let root = self.state.join("land-direct");
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut settled_before_the_record_was_read = Vec::new();
        for entry in entries {
            let dir = entry?.path();
            let left_by_a_stopped_prune = dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| name.starts_with(LEFT_BY_A_STOPPED_PRUNE));
            if left_by_a_stopped_prune {
                let _ = std::fs::remove_dir_all(&dir);
                continue;
            }
            if dir == self.dir {
                continue;
            }
            if let Ok(Some(receipt)) = read(&dir)
                && receipt.pending.is_none()
                && receipt.workspace.is_some()
            {
                settled_before_the_record_was_read.push((dir, receipt));
            }
        }
        if settled_before_the_record_was_read.is_empty() {
            return Ok(());
        }
        let state = crate::checks::landing::read_state(&self.state)?;
        let mut failed = Ok(());
        for (dir, receipt) in settled_before_the_record_was_read {
            let landings = receipt
                .workspace
                .as_ref()
                .and_then(|workspace| state.landings().get(workspace))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let done = match &receipt.retire {
                Some(retire) if retire.aged_out(landings) => {
                    remove_if_unchanged(&root, &dir, receipt.revision)
                }
                Some(_) => Ok(()),
                None => {
                    set_retire_if_unchanged(&dir, receipt.revision, Retire::from_newest(landings))
                }
            };
            if let Err(error) = done
                && failed.is_ok()
            {
                failed = Err(error);
            }
        }
        failed
    }

    fn lock_the_file_still_at_its_path(&self) -> Result<std::fs::File, Error> {
        let path = self.dir.join("receipt.lock");
        let mut failed = None;
        for _ in 0..2 {
            match local::private_directory(&self.dir).and_then(|()| lock(&self.dir, "receipt.lock"))
            {
                Ok(file) if is_the_file_at(&file, &path) => return Ok(file),
                Ok(_) => failed = None,
                Err(error) => failed = Some(error),
            }
        }
        Err(failed.unwrap_or_else(|| {
            "the direct landing receipt was removed while it was being saved; nothing was pushed. Land again with the same request ID"
                .into()
        }))
    }

    fn write(&self, pending: Option<Pending>, retire: Option<Retire>) -> Result<(), Error> {
        let _lock = self.lock_the_file_still_at_its_path()?;
        let revision = self.read().ok().flatten().map_or(0, |r| r.revision);
        save_with_a_revision_unique_even_after_removal(
            &self.dir,
            Receipt {
                inputs: self.inputs.clone(),
                pending,
                workspace: Some(self.workspace.clone()),
                retire,
                revision,
            },
        )
    }

    pub(super) fn pushing(&self, base: &str, push: &Push) -> Result<(), Error> {
        self.write(
            Some(Pending {
                base_oid: base.into(),
                push: push.clone(),
            }),
            None,
        )
    }

    pub(super) fn rejected(&self) -> Result<(), Error> {
        self.write(None, None)
    }

    pub(super) fn recorded(&self) {
        let retire = Retire::WhenLandingAgesOut(self.request_id.clone());
        if let Err(error) = self.write(None, Some(retire)) {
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

fn read(dir: &Path) -> Result<Option<Receipt>, Error> {
    local::read_private(&dir.join("receipt.json"), 4 * 1024 * 1024)?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(Error::from))
        .transpose()
}

fn save_with_a_revision_unique_even_after_removal(
    dir: &Path,
    mut receipt: Receipt,
) -> Result<(), Error> {
    receipt.revision = crate::store::wall_now_ms().max(receipt.revision.saturating_add(1));
    local::replace_private(dir, "receipt.json", &serde_json::to_vec(&receipt)?)
}

fn lock_unless_removed(dir: &Path) -> Result<Option<std::fs::File>, Error> {
    match lock(dir, "receipt.lock") {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn is_the_file_at(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), std::fs::symlink_metadata(path)) {
        (Ok(locked), Ok(at_path)) => (locked.dev(), locked.ino()) == (at_path.dev(), at_path.ino()),
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_the_file_at(_: &std::fs::File, path: &Path) -> bool {
    path.exists()
}

fn still_settled_at(dir: &Path, revision: u64) -> Result<Option<Receipt>, Error> {
    Ok(read(dir)?.filter(|r| r.revision == revision && r.pending.is_none()))
}

fn set_retire_if_unchanged(dir: &Path, revision: u64, retire: Retire) -> Result<(), Error> {
    let Some(_lock) = lock_unless_removed(dir)? else {
        return Ok(());
    };
    match still_settled_at(dir, revision)? {
        Some(mut receipt) => {
            receipt.retire = Some(retire);
            save_with_a_revision_unique_even_after_removal(dir, receipt)
        }
        None => Ok(()),
    }
}

fn remove_if_unchanged(root: &Path, dir: &Path, revision: u64) -> Result<(), Error> {
    let Some(lock) = lock_unless_removed(dir)? else {
        return Ok(());
    };
    if still_settled_at(dir, revision)?.is_none() {
        return Ok(());
    }
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let moved_aside_so_a_new_save_makes_a_new_directory = root.join(format!(
        "{LEFT_BY_A_STOPPED_PRUNE}{name}-{}",
        std::process::id()
    ));
    std::fs::rename(dir, &moved_aside_so_a_new_save_makes_a_new_directory)?;
    drop(lock);
    Ok(std::fs::remove_dir_all(
        &moved_aside_so_a_new_save_makes_a_new_directory,
    )?)
}
