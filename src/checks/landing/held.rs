use super::line::Place;
use crate::{Error, ownership::own_folder::HELD};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAY_BE_THE_MACHINES_FAULT_ONCE: u32 = 2;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Held {
    main: String,
    failed: BTreeMap<String, u32>,
    pub(super) why: String,
    pub(super) told: BTreeSet<String>,
}

impl Held {
    pub(super) fn looks_at(&mut self, main: &str) {
        if self.main != main {
            *self = Self {
                main: main.into(),
                ..Self::default()
            };
        }
    }

    fn times(&self, commit: &str) -> u32 {
        self.failed.get(commit).copied().unwrap_or_default()
    }

    pub(super) fn fails(&mut self, commit: &str) {
        *self.failed.entry(commit.into()).or_default() += 1;
    }

    pub(super) fn is_known_to_fail(&self, commit: &str) -> bool {
        self.times(commit) >= MAY_BE_THE_MACHINES_FAULT_ONCE
    }

    pub(super) fn main_passes(&mut self) {
        self.failed.clear();
    }

    pub(super) fn failed_less_often_than_main(&self, commit: &str) -> bool {
        !self.is_known_to_fail(commit) && self.times(commit) < self.times(&self.main)
    }

    pub(super) fn rests_at(&self, tip: &str) -> Option<&str> {
        let rests = self.is_known_to_fail(&self.main) && self.is_known_to_fail(tip);
        rests.then_some(&self.why)
    }
}

impl Place {
    pub(super) fn held(&self) -> Held {
        let held = std::fs::read(self.own.join(HELD)).ok();
        held.and_then(|held| serde_json::from_slice(&held).ok())
            .unwrap_or_default()
    }

    pub(super) fn keeps(&self, held: &Held) -> Result<(), Error> {
        let file = self.own.join(HELD);
        if held.times(&held.main) > 0 {
            std::fs::write(file, serde_json::to_vec(held)?)?;
        } else if file.exists() {
            std::fs::remove_file(file)?;
        }
        Ok(())
    }
}
