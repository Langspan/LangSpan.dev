use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::ops::Deref;

use serde::{Deserialize, Serialize};

use crate::{Lease, LeaseStatus};

type Ids = BTreeSet<String>;
type Expiry = (u64, String);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holds {
    by_id: BTreeMap<String, Lease>,
    of_session: BTreeMap<String, Ids>,
    on_path: BTreeMap<String, BTreeMap<String, Ids>>,
    active: BTreeSet<Expiry>,
    over_but_a_late_report_may_ask: BTreeSet<Expiry>,
}

impl Holds {
    pub(crate) fn insert(&mut self, id: String, lease: Lease) {
        self.remove(&id);
        let place = (lease.expires_at_ms, id.clone());
        if lease.status == LeaseStatus::Active {
            let on = self.on_path.entry(lease.workspace_id.clone()).or_default();
            for path in &lease.paths {
                on.entry(path.clone()).or_default().insert(id.clone());
            }
            let of = self.of_session.entry(lease.session_id.clone());
            of.or_default().insert(id.clone());
            self.active.insert(place);
        } else {
            self.over_but_a_late_report_may_ask.insert(place);
        }
        self.by_id.insert(id, lease);
    }

    fn remove(&mut self, id: &str) -> Option<Lease> {
        fn drop_from(index: &mut BTreeMap<String, Ids>, key: &str, id: &str) {
            if let Some(ids) = index.get_mut(key) {
                ids.remove(id);
                if ids.is_empty() {
                    index.remove(key);
                }
            }
        }
        let lease = self.by_id.remove(id)?;
        let place = (lease.expires_at_ms, id.to_owned());
        self.over_but_a_late_report_may_ask.remove(&place);
        if self.active.remove(&place) {
            drop_from(&mut self.of_session, &lease.session_id, id);
            if let Some(on) = self.on_path.get_mut(&lease.workspace_id) {
                (lease.paths.iter()).for_each(|path| drop_from(on, path, id));
                if on.is_empty() {
                    self.on_path.remove(&lease.workspace_id);
                }
            }
        }
        Some(lease)
    }

    pub(crate) fn set_status(&mut self, id: &str, status: LeaseStatus) {
        if let Some(mut lease) = self.remove(id) {
            lease.status = status;
            self.insert(id.to_owned(), lease);
        }
    }

    pub(crate) fn invalidate(&mut self, session: Option<&str>) {
        let ids: Vec<String> = match session {
            Some(session) => (self.of_session.get(session).into_iter().flatten())
                .cloned()
                .collect(),
            None => self.active.iter().map(|(_, id)| id.clone()).collect(),
        };
        for id in ids {
            self.set_status(&id, LeaseStatus::Invalidated);
        }
    }

    pub(crate) fn forget_over(&mut self, until_ms: u64) {
        while let Some((at, id)) = self.over_but_a_late_report_may_ask.first()
            && *at <= until_ms
        {
            let id = id.clone();
            self.remove(&id);
        }
    }

    pub(crate) fn forget_workspace(&mut self, workspace_id: &str) {
        let mut held = mem::take(self).by_id;
        held.retain(|_, lease| lease.workspace_id != workspace_id);
        *self = held.into();
    }

    pub(crate) fn pop_last(&mut self) -> Option<Lease> {
        let id = self.by_id.last_key_value()?.0.clone();
        self.remove(&id)
    }

    fn all<'a>(&'a self, ids: Option<&'a Ids>) -> impl Iterator<Item = &'a Lease> {
        (ids.into_iter().flatten()).filter_map(|id| self.by_id.get(id))
    }

    pub(crate) fn of_session(&self, id: &str) -> impl Iterator<Item = &Lease> {
        self.all(self.of_session.get(id))
    }

    pub(crate) fn on_path(&self, workspace_id: &str, path: &str) -> impl Iterator<Item = &Lease> {
        self.all((self.on_path.get(workspace_id)).and_then(|on| on.get(path)))
    }

    pub(crate) fn expired(&self, now_ms: u64) -> Ids {
        let until = self.active.iter().take_while(|(at, _)| *at <= now_ms);
        until.map(|(_, id)| id.clone()).collect()
    }

    pub fn not_over_and_not_from_before_a_reboot(
        &self,
        clock_ms: u64,
    ) -> impl Iterator<Item = &str> {
        let ends = clock_ms + 1..=clock_ms + crate::admission::MAX_TTL_MS;
        let active = self.active.iter().filter(move |(at, _)| ends.contains(at));
        active.map(|(_, id)| id.as_str())
    }

    pub fn any_live(&self, now_ms: u64) -> bool {
        self.active.last().is_some_and(|(at, _)| *at > now_ms)
    }
}

impl Deref for Holds {
    type Target = BTreeMap<String, Lease>;
    fn deref(&self) -> &Self::Target {
        &self.by_id
    }
}

impl From<BTreeMap<String, Lease>> for Holds {
    fn from(leases: BTreeMap<String, Lease>) -> Self {
        let mut holds = Self::default();
        (leases.into_iter()).for_each(|(id, lease)| holds.insert(id, lease));
        holds
    }
}

impl Serialize for Holds {
    fn serialize<S: serde::Serializer>(&self, writer: S) -> Result<S::Ok, S::Error> {
        self.by_id.serialize(writer)
    }
}

impl<'de> Deserialize<'de> for Holds {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        BTreeMap::deserialize(reader).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use crate::holds::{Holds, Ids};
    use crate::state::passed;
    use crate::{Command, Lease, LeaseStatus, Outcome, State, apply, decide};
    use std::collections::BTreeMap;

    fn run(state: &mut State, id: &str, command: serde_json::Value, now_ms: u64) -> usize {
        let command: Command = serde_json::from_value(command).unwrap();
        passed::take();
        let decision = decide(state, &command, id, now_ms);
        let done = &decision.outcome;
        assert!(!matches!(done, Outcome::Error { .. }), "{id}: {done:?}");
        for event in &decision.events {
            apply(state, event).unwrap();
        }
        passed::take()
    }

    fn walked(idle_sessions: usize, ended_holds: usize) -> BTreeMap<&'static str, usize> {
        let mut state = State::default();
        let work =
            serde_json::json!({"op": "workspace_register", "workspace_id": "w", "root": "/w"});
        run(&mut state, "w", work, 0);
        let read = |id: &str, path: &str| {
            serde_json::json!({"op": "observe_source", "session_id": id, "origin": "read",
                "files": [{"path": path, "state": {"type": "missing"}}]})
        };
        let names: Vec<String> = (0..idle_sessions).map(|n| format!("s{n}")).collect();
        for id in names.iter().map(String::as_str).chain(["me"]) {
            let session = serde_json::json!({"op": "session_register", "session_id": id, "workspace_id": "w"});
            run(&mut state, id, session, 0);
            run(&mut state, &format!("{id}-r"), read(id, "r.rs"), 0);
        }
        let now = 60 * 60 * 1_000;
        let admit = serde_json::json!({"op": "admit", "session_id": "me", "paths": ["a.rs"], "ttl_ms": 30_000});
        run(&mut state, "first", admit.clone(), now);
        let complete =
            |id: &str| serde_json::json!({"op": "complete", "session_id": "me", "lease_id": id});
        run(&mut state, "first-end", complete("first"), now);
        let lease = state.leases["first"].clone();
        for n in 0..ended_holds {
            let lease_id = format!("e{n}");
            let lease = Lease {
                lease_id: lease_id.clone(),
                ..lease.clone()
            };
            state.leases.insert(lease_id, lease);
        }
        let brief =
            serde_json::json!({"op": "brief", "session_id": "me", "max_peers": 4, "deliver": true});
        BTreeMap::from([
            ("admit", run(&mut state, "again", admit, now + 1)),
            ("expiry", {
                let due = serde_json::json!({"op": "admit", "session_id": "me", "paths": ["b.rs"], "ttl_ms": 1});
                run(&mut state, "due", due, now + 1);
                passed::take();
                let due = crate::lease_expiries(&state, now + 2);
                assert!(matches!(&due[..], [crate::Event::LeaseExpired { .. }]));
                crate::apply(&mut state, &due[0]).unwrap();
                passed::take()
            }),
            ("read", run(&mut state, "read", read("me", "a.rs"), now + 2)),
            (
                "complete",
                run(&mut state, "end", complete("again"), now + 3),
            ),
            ("brief", run(&mut state, "brief", brief, now + 4)),
        ])
    }

    #[test]
    fn a_request_walks_past_no_more_with_many_sessions_and_holds() {
        let mut few = walked(100, 100);
        assert_eq!(walked(100, 72_000), few, "holds that ended");
        let mut many = walked(10_000, 100);
        let briefed = [&mut few, &mut many].map(|walked| walked.remove("brief").unwrap());
        assert_eq!(many, few, "sessions of an hour ago");
        let more = briefed[1] - briefed[0];
        assert!(
            more <= 3 * 9_900,
            "a briefing looks at a session {more} / 9,900 times"
        );
    }

    #[test]
    fn each_way_to_a_hold_forgets_it_when_it_ends() {
        let lease = |id: &str, at: u64| Lease {
            lease_id: id.into(),
            session_id: "s".into(),
            workspace_id: "w".into(),
            paths: vec!["a.rs".into(), "b.rs".into()],
            generation: 1,
            expires_at_ms: at,
            status: LeaseStatus::Active,
            exclusive_files: false,
            operation: None,
            base_unknown: Vec::new(),
            regions: Vec::new(),
        };
        let mut holds = Holds::default();
        holds.insert("x".into(), lease("x", 5));
        holds.insert("y".into(), lease("y", 9));
        assert_eq!(holds.expired(5), Ids::from(["x".to_owned()]));
        holds.set_status("x", LeaseStatus::Expired);
        let ids = |found: &mut dyn Iterator<Item = &Lease>| -> Vec<String> {
            found.map(|lease| lease.lease_id.clone()).collect()
        };
        assert_eq!(ids(&mut holds.on_path("w", "b.rs")), ["y"]);
        assert_eq!(ids(&mut holds.of_session("s")), ["y"]);
        assert!(holds.expired(8).is_empty() && holds.any_live(8));
        assert_eq!(holds["x"].status, LeaseStatus::Expired);
        holds.forget_over(5);
        assert_eq!(holds.len(), 1);
        holds.set_status("y", LeaseStatus::Completed);
        holds.forget_over(9);
        assert_eq!(holds, Holds::default());
    }
}
