use super::{Error, Path, PathBuf, Recovery, directory, now_ms, update};
use crate::checks::landing::batch::Entry;

pub(super) fn promotion(
    root: &Path,
    base: &str,
    id: &str,
    record: &langspan_core::Command,
    at: u64,
) -> Result<Option<Recovery>, Error> {
    let deadline = std::time::Instant::now() + crate::checks::landing::GIT_BUDGET;
    let langspan_core::Command::RecordLanding {
        commit_oid,
        tree_oid,
        workspace_id,
        onto,
        ..
    } = record
    else {
        return Err("invalid submission push record".into());
    };
    super::gate::read(root, base, deadline)?
        .promote
        .then(|| {
            let key = crate::ids::wire_id("push", &[workspace_id, onto, id, commit_oid]);
            Recovery::for_push(root, key, commit_oid, tree_oid, at)
        })
        .transpose()
}

#[derive(Default)]
pub(in crate::checks::landing) struct BatchRun {
    pub(in crate::checks::landing) promotion: std::cell::Cell<Option<super::gate::AfterLand>>,
    submissions: Vec<(PathBuf, Vec<String>)>,
    commits: Vec<String>,
    direct: Option<super::Direct>,
}

impl BatchRun {
    pub(in crate::checks::landing) fn direct(receipt: super::Direct) -> Self {
        Self {
            direct: Some(receipt),
            ..Self::default()
        }
    }

    pub(in crate::checks::landing) fn waiting(
        state: &Path,
        workspace: &str,
        entries: &[Entry],
        replayed: &[(String, String)],
    ) -> Self {
        Self {
            promotion: Default::default(),
            direct: None,
            commits: entries
                .iter()
                .flat_map(|e| e.commits.iter().cloned())
                .collect(),
            submissions: entries
                .iter()
                .filter(|e| e.submitted)
                .map(|e| {
                    let picked = replayed
                        .iter()
                        .filter(|(original, _)| e.commits.contains(original))
                        .map(|(_, picked)| picked.clone())
                        .collect();
                    (directory(state, workspace, &e.key), picked)
                })
                .collect(),
        }
    }

    pub(in crate::checks::landing) fn held(
        &self,
        state: &Path,
        root: &Path,
        target: &crate::checks::landing::Target,
        base: &str,
    ) -> Result<Option<crate::checks::landing::Landed>, Error> {
        if self.commits.is_empty() {
            return Ok(None);
        }
        crate::checks::landing::line::held_now(
            state,
            root,
            &target.remote,
            &target.onto,
            base,
            &self.commits,
        )
    }

    pub(in crate::checks::landing) fn selected(
        state: &Path,
        workspace: &str,
        entries: &[Entry],
    ) -> Result<(), Error> {
        let at = now_ms();
        for e in entries.iter().filter(|e| e.submitted) {
            update(&directory(state, workspace, &e.key), |r| {
                r.selected_ms.get_or_insert(at);
            })?;
        }
        Ok(())
    }

    pub(in crate::checks::landing) fn gate(&self, check: &str, start: bool) -> Result<(), Error> {
        let at = now_ms();
        for (path, _) in &self.submissions {
            update(path, |r| {
                if start {
                    r.gates.push(super::GateRun {
                        check_id: check.into(),
                        start_ms: at,
                        end_ms: None,
                    });
                    r.gate_start_ms = Some(at);
                    r.gate_end_ms = None;
                } else {
                    if let Some(gate) = r.gates.iter_mut().rev().find(|g| g.check_id == check) {
                        gate.end_ms = Some(at);
                    }
                    r.gate_end_ms = Some(at);
                }
            })?;
        }
        Ok(())
    }

    pub(in crate::checks::landing) fn pushing(
        &self,
        root: &Path,
        base: &str,
        candidate: &str,
        id: &str,
        record: langspan_core::Command,
    ) -> Result<super::Push, Error> {
        let promotion = if self.commits.is_empty() {
            None
        } else {
            promotion(root, base, id, &record, now_ms())?
        };
        let push = super::Push {
            id: id.into(),
            record,
            promotion,
        };
        for (path, picked) in &self.submissions {
            update(path, |r| {
                r.base_oid = Some(base.into());
                r.commit_oid = Some(candidate.into());
                r.push = Some(super::PendingPush {
                    push: push.clone(),
                    picked: picked.clone(),
                });
            })?;
        }
        if let Some(direct) = &self.direct {
            direct.pushing(base, &push)?;
        }
        Ok(push)
    }

    pub(in crate::checks::landing) fn rejected(&self) -> Result<(), Error> {
        self.direct.as_ref().map_or(Ok(()), super::Direct::rejected)
    }

    pub(in crate::checks::landing) fn refused(&self, error: &str) -> Result<(), Error> {
        self.rejected()?;
        for (path, _) in &self.submissions {
            update(path, |r| r.push = None)?;
            super::owner::log(
                path,
                &format!(
                    "The remote refused the write as stale, so nothing was written; the next try lands again. {error}"
                ),
            )?;
        }
        Ok(())
    }

    pub(in crate::checks::landing) fn confirmed(
        &self,
        state: &Path,
        root: &Path,
        push: &super::Push,
    ) -> Result<langspan_core::Landing, Error> {
        let at = now_ms();
        for (path, _) in &self.submissions {
            update(path, |r| r.confirmed_push_ms = Some(at))?;
        }
        let (landing, promotion) = push.confirm(state, root)?;
        self.promotion.set(promotion);
        if let Some(direct) = &self.direct {
            direct.recorded();
        }
        Ok(landing)
    }

    pub(in crate::checks::landing) fn failed_gate(&self, log: &Path) -> Result<(), Error> {
        if !self.submissions.is_empty() {
            let cause = crate::checks::landing::gate_log::failure(log)?;
            for (dir, _) in &self.submissions {
                super::owner::log(dir, &cause)?;
            }
        }
        Ok(())
    }
}
