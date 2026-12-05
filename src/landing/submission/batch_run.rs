use super::{Error, Path, PathBuf, directory, now_ms, update};
use crate::landing::batch::Entry;

#[derive(Default)]
pub(in crate::landing) struct BatchRun {
    submissions: Vec<(PathBuf, Vec<String>)>,
    commits: Vec<String>,
}

impl BatchRun {
    pub(in crate::landing) fn waiting(
        state: &Path,
        workspace: &str,
        entries: &[Entry],
        replayed: &[(String, String)],
    ) -> Self {
        Self {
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

    pub(in crate::landing) fn held(
        &self,
        state: &Path,
        root: &Path,
        target: &crate::landing::Target,
        base: &str,
    ) -> Result<Option<crate::landing::Landed>, Error> {
        if self.commits.is_empty() {
            return Ok(None);
        }
        crate::landing::line::held_now(
            state,
            root,
            &target.remote,
            &target.onto,
            base,
            &self.commits,
        )
    }

    pub(in crate::landing) fn selected(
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

    pub(in crate::landing) fn gate(&self, check: &str, start: bool) -> Result<(), Error> {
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

    pub(in crate::landing) fn pushing(
        &self,
        base: &str,
        candidate: &str,
        id: &str,
        record: &langspan_core::Command,
    ) -> Result<(), Error> {
        for (path, picked) in &self.submissions {
            update(path, |r| {
                r.base_oid = Some(base.into());
                r.commit_oid = Some(candidate.into());
                r.push = Some(super::PendingPush {
                    id: id.into(),
                    record: record.clone(),
                    picked: picked.clone(),
                });
            })?;
        }
        Ok(())
    }

    pub(in crate::landing) fn confirmed(&self) -> Result<(), Error> {
        let at = now_ms();
        for (path, _) in &self.submissions {
            update(path, |r| r.confirmed_push_ms = Some(at))?;
        }
        Ok(())
    }

    pub(in crate::landing) fn failed_gate(&self, log: &Path) -> Result<(), Error> {
        if !self.submissions.is_empty() {
            let cause = crate::landing::gate_log::failure(log)?;
            for (dir, _) in &self.submissions {
                super::owner::log(dir, &cause)?;
            }
        }
        Ok(())
    }
}
