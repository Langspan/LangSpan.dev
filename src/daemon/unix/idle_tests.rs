use super::Job;
use super::owner::{Flow, Parts};
use super::prune_tests::Harness;
use crate::time::clock::Clock;
use langspan_core::{Command, LivenessStatus, Outcome, ProcessIdentity};
use std::{sync::atomic::Ordering, time::Duration};

const LIMIT_MS: u64 = 20_000;

struct Idle(Harness);

impl Idle {
    fn new(tag: &str) -> Self {
        let mut one = Harness::new(tag, &[("app", "")]).0;
        let owner = one.owner.as_mut().unwrap();
        owner.parts.idle_limit = Some(Duration::from_millis(LIMIT_MS));
        owner.next_liveness += Duration::from_secs(1 << 30);
        Self(one)
    }

    fn parts(&mut self) -> &mut Parts {
        &mut self.0.owner.as_mut().unwrap().parts
    }

    fn says(&mut self, id: &str, command: Command) -> Outcome {
        let now = self.0.clock.now_ms();
        let store = &mut self.parts().store;
        let said = store.execute(id, &command, &command, now).unwrap();
        assert!(
            !matches!(said.outcome, Outcome::Error { .. }),
            "{:?}",
            said.outcome
        );
        said.outcome
    }

    fn ends_within(&mut self, ms: u64) -> bool {
        for _ in 0..ms / 1000 {
            self.0.clock.advance(1000);
            let owner = self.0.owner.as_mut().unwrap();
            if let Flow::Stop { reason, .. } = owner.step(&self.0.clock, None) {
                assert_eq!(reason, "idle");
                return true;
            }
        }
        false
    }

    fn stays_until(&mut self, freed: impl FnOnce(&mut Self)) {
        assert!(!self.ends_within(2 * LIMIT_MS), "it ended while needed");
        freed(self);
        assert!(!self.ends_within(LIMIT_MS - 5000), "it ended too soon");
        assert!(self.ends_within(10_000), "it never ended");
    }

    fn agent(&mut self, id: &str, status: LivenessStatus) {
        let process = ProcessIdentity {
            pid: 1000,
            start_token: "one".into(),
        };
        let observed = Command::ObserveSessionLiveness {
            session_id: "agent".into(),
            process,
            status,
        };
        self.says(id, observed);
    }

    fn with_agent(tag: &str, status: LivenessStatus) -> Self {
        let mut one = Self::new(tag);
        let registered = Command::SessionRegister {
            session_id: "agent".into(),
            workspace_id: "app".into(),
            parent: None,
            headless: false,
        };
        one.says("register", registered);
        one.agent("first", status);
        one
    }
}

#[tokio::test]
async fn it_stays_while_an_agents_process_lives() {
    let mut one = Idle::with_agent("agent", LivenessStatus::Alive);
    one.stays_until(|one| one.agent("later", LivenessStatus::Exited));
}

#[tokio::test]
async fn it_stays_while_work_waits_to_land() {
    let mut one = Idle::new("landing");
    let is_landing = one.parts().is_landing.clone();
    is_landing.store(true, Ordering::Relaxed);
    one.stays_until(|_| is_landing.store(false, Ordering::Relaxed));
}

#[tokio::test]
async fn it_stays_while_a_client_is_connected() {
    let mut one = Idle::new("client");
    let accepting = std::sync::Arc::new(());
    one.parts().clients = std::sync::Arc::downgrade(&accepting);
    let client = accepting.clone();
    one.stays_until(|_| drop(client));
}

#[tokio::test]
async fn it_stays_while_a_command_holds_a_file() {
    let mut one = Idle::with_agent("hold", LivenessStatus::Exited);
    let admit = Command::Admit {
        session_id: "agent".into(),
        paths: vec!["src/lib.rs".into()],
        ttl_ms: 3 * LIMIT_MS,
    };
    let Outcome::Admitted { lease, .. } = one.says("hold", admit) else {
        panic!("the file was not free");
    };
    let done = Command::Complete {
        session_id: "agent".into(),
        lease_id: lease.lease_id,
    };
    one.stays_until(|one| {
        one.says("done", done);
    });
}

#[tokio::test]
async fn an_edit_whose_caller_left_the_queue_is_not_admitted_but_its_report_is_recorded() {
    let mut one = Idle::with_agent("gone", LivenessStatus::Alive);
    let operation = langspan_core::ToolIdentity {
        operation_id: "op-1".into(),
        source: "claude-code".into(),
        tool: "Edit".into(),
        input_digest: "0".repeat(64),
    };
    let admit = Command::AdmitTool {
        session_id: "agent".into(),
        paths: vec!["src/lib.rs".into()],
        ttl_ms: LIMIT_MS,
        operation,
        base: Vec::new(),
        regions: Vec::new(),
        overwrites: Vec::new(),
        called: Vec::new(),
        whole_file: Vec::new(),
        exclusive_files: false,
        revalidated_from: Vec::new(),
    };
    let ended = Command::SessionEnd {
        session_id: "agent".into(),
    };
    for (id, command) in [("admit", admit), ("end", ended)] {
        let (reply, caller) = tokio::sync::oneshot::channel();
        drop(caller);
        let job = Job::new(crate::protocol::Request::new(id, command), reply);
        let owner = one.0.owner.as_mut().unwrap();
        owner.step(&one.0.clock, Some(job));
    }
    let state = one.parts().store.state();
    assert!(state.leases().is_empty());
    assert!(state.activity()["agent"].ended);
}
