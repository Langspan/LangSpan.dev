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

#[cfg(test)]
mod tests {
    use super::Held;

    fn on_main_that_failed(times: u32) -> Held {
        let mut held = Held::default();
        held.looks_at("main");
        (0..times).for_each(|_| held.fails("main"));
        held
    }

    #[test]
    fn a_new_main_forgets_what_failed_on_the_one_before() {
        let mut held = on_main_that_failed(2);
        held.fails("tip");
        held.fails("tip");
        held.looks_at("main");
        assert!(held.rests_at("tip").is_some());
        held.looks_at("repaired");
        held.fails("repaired");
        held.fails("repaired");
        assert!(!held.is_known_to_fail("tip") && held.rests_at("tip").is_none());
    }

    #[test]
    fn a_main_that_passes_forgets_what_failed_on_it() {
        let mut held = on_main_that_failed(1);
        held.fails("piece");
        held.fails("piece");
        held.main_passes();
        held.fails("piece");
        assert!(!held.is_known_to_fail("piece"));
    }

    #[test]
    fn a_piece_that_may_be_the_repair_is_checked_as_often_as_main_and_no_more() {
        let mut held = on_main_that_failed(1);
        assert!(held.failed_less_often_than_main("piece"));
        held.fails("piece");
        assert!(!held.failed_less_often_than_main("piece"));
        held.fails("main");
        assert!(held.failed_less_often_than_main("piece"));
        held.fails("piece");
        assert!(!held.failed_less_often_than_main("piece"));
    }
}
