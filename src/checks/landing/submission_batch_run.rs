use super::{Error, Path, PathBuf, directory, now_ms, update};
use crate::checks::landing::batch::Entry;

#[derive(Default)]
pub(in crate::checks::landing) struct BatchRun {
    submissions: Vec<(PathBuf, Vec<String>)>,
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
            direct: None,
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
        base: &str,
        candidate: &str,
        id: &str,
        record: langspan_core::Command,
    ) -> Result<super::Push, Error> {
        let push = super::Push {
            id: id.into(),
            record,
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
        push: &super::Push,
    ) -> Result<langspan_core::Landing, Error> {
        let at = now_ms();
        for (path, _) in &self.submissions {
            update(path, |r| r.confirmed_push_ms = Some(at))?;
        }
        let landing = push.confirm(state)?;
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
