//! Off-owner liveness worker: request jobs re-enter via `job.probed` (re-probed if prior changed) and `periodic_pending` caps periodic batches at one in flight.

use super::unix::{self, LIVENESS_COALESCE_MS, now_ms};
use crate::process::ProcessTable;
use crate::store::{Execution, Store};
use langspan_core::{Command, LivenessStatus, Outcome, ProcessIdentity, SessionLiveness, State};
use std::{
    ops::Bound,
    sync::{Arc, mpsc},
};

pub(super) struct Probed {
    session_id: String,
    prior: Option<SessionLiveness>,
    generation: u64,
    prepared: Command,
}

enum Work {
    Periodic(Vec<SessionLiveness>),
    Request {
        job: Box<unix::Job>,
        prior: Option<SessionLiveness>,
        generation: u64,
    },
}

pub(super) struct Worker {
    sender: mpsc::Sender<Work>,
    periodic: mpsc::Receiver<Vec<(SessionLiveness, LivenessStatus)>>,
    periodic_pending: bool,
    confirmed: Confirmed,
}

/// When each session's process was last seen alive, kept in memory only: an
/// unchanged reading is not a durable event, so this is what spares a hook
/// a second probe within `LIVENESS_COALESCE_MS`.
type Confirmed = std::cell::RefCell<std::collections::HashMap<String, (ProcessIdentity, u64)>>;

impl Worker {
    pub(super) fn start(
        owner: mpsc::Sender<unix::Job>,
        table: Arc<dyn ProcessTable>,
    ) -> std::io::Result<Self> {
        let (sender, jobs) = mpsc::channel::<Work>();
        let (periodic_tx, periodic) =
            mpsc::sync_channel::<Vec<(SessionLiveness, LivenessStatus)>>(1);
        std::thread::Builder::new()
            .name("langspan-liveness".into())
            .spawn(move || run_worker(jobs, owner, periodic_tx, &*table))?;
        Ok(Self {
            sender,
            periodic,
            periodic_pending: false,
            confirmed: Confirmed::default(),
        })
    }

    pub(super) fn dispatch(
        &self,
        store: &mut Store,
        mut job: unix::Job,
    ) -> Option<(unix::Job, Option<Command>)> {
        if matches!(job.request.command, Command::Adopt { .. })
            && let Some(done) = job.probed.take()
        {
            // The adopted session's process, probed for this request: its
            // exit is recorded before the adoption is decided (no lag behind
            // the periodic rotation), and the adoption is decided once only.
            if let (Some(prior), Command::ObserveSessionLiveness { status, .. }) =
                (done.prior, done.prepared)
            {
                // The binding may have been observed again meanwhile; the
                // probe still holds for the same process.
                let current = store.state().session_liveness().get(&prior.session_id);
                // An exit seen meanwhile stands: an older running reading
                // never overwrites it.
                if let Some(current) = current
                    .filter(|c| c.process == prior.process && c.status != LivenessStatus::Exited)
                    .cloned()
                {
                    record(store, &self.confirmed, current, status, now_ms());
                }
            }
            return Some((job, None));
        }
        let state = store.state();
        if let Some(done) = job.probed.take() {
            if done.generation == state.generation()
                && state.session_liveness().get(&done.session_id) == done.prior.as_ref()
            {
                if let Command::ObserveSessionLiveness {
                    session_id,
                    process,
                    status: LivenessStatus::Alive,
                } = &done.prepared
                {
                    self.confirmed
                        .borrow_mut()
                        .insert(session_id.clone(), (process.clone(), now_ms()));
                }
                return Some((job, Some(done.prepared)));
            }
            if job.reply.is_closed() {
                return None;
            }
        }
        if job.request.version != crate::protocol::PROTOCOL_VERSION
            || langspan_core::validate_request_id(&job.request.request_id).is_err()
        {
            return Some((job, None));
        }
        let session = match &job.request.command {
            Command::ObserveSessionLiveness {
                session_id,
                process,
                ..
            } => {
                if coalesced_alive(state, &self.confirmed, session_id, process) {
                    let prepared = Command::ObserveSessionLiveness {
                        session_id: session_id.clone(),
                        process: process.clone(),
                        status: LivenessStatus::Alive,
                    };
                    return Some((job, Some(prepared)));
                }
                session_id.clone()
            }
            Command::SessionResume {
                session_id,
                process,
                ..
            } => {
                let differs = state
                    .session_liveness()
                    .get(session_id)
                    .is_some_and(|prior| {
                        prior.generation == state.generation() && prior.process != *process
                    });
                if !differs && coalesced_alive(state, &self.confirmed, session_id, process) {
                    let prepared = Command::ObserveSessionLiveness {
                        session_id: session_id.clone(),
                        process: process.clone(),
                        status: LivenessStatus::Alive,
                    };
                    return Some((job, Some(prepared)));
                }
                session_id.clone()
            }
            Command::Adopt { from, .. } if probes_on_adopt(state, from) => from.clone(),
            _ => return Some((job, None)),
        };
        let prior = state.session_liveness().get(&session).cloned();
        let generation = state.generation();
        let sent = self.sender.send(Work::Request {
            job: Box::new(job),
            prior,
            generation,
        });
        if let Err(mpsc::SendError(Work::Request { job, .. })) = sent {
            refuse(*job, "liveness worker unavailable");
        }
        None
    }

    pub(super) fn poll_periodic(&mut self, state: &State, after: &mut Option<String>) {
        if self.periodic_pending
            || crate::text::test_setting::var("LANGSPAN_TEST_MANUAL_LIVENESS").as_deref() == Ok("1")
        {
            return;
        }
        let observations = select_batch(state, after.as_deref());
        let Some(last) = observations.last().map(|item| item.session_id.clone()) else {
            return;
        };
        if self.sender.send(Work::Periodic(observations)).is_ok() {
            *after = Some(last);
            self.periodic_pending = true;
        }
    }

    pub(super) fn drain_periodic(&mut self, store: &mut Store, now: u64) {
        if let Ok(batch) = self.periodic.try_recv() {
            self.periodic_pending = false;
            record_batch(store, &self.confirmed, batch, now);
        }
    }
}

/// Whether an adoption from `from` is decided only after its bound process
/// is probed: a session neither ended nor seen to exit, with a bound
/// process, as the periodic probe would read it.
fn probes_on_adopt(state: &State, from: &str) -> bool {
    !state
        .activity()
        .get(from)
        .is_some_and(|activity| activity.ended)
        && state
            .session_liveness()
            .get(from)
            .is_some_and(|prior| prior.status != LivenessStatus::Exited)
}

fn coalesced_alive(
    state: &State,
    confirmed: &Confirmed,
    session: &str,
    process: &ProcessIdentity,
) -> bool {
    let seen = confirmed
        .borrow()
        .get(session)
        .filter(|(seen, _)| seen == process)
        .map_or(0, |(_, at)| *at);
    state.session_liveness().get(session).is_some_and(|prior| {
        prior.process == *process
            && prior.generation == state.generation()
            && prior.status == LivenessStatus::Alive
            && now_ms().saturating_sub(prior.observed_at_ms.max(seen)) < LIVENESS_COALESCE_MS
    })
}

fn run_worker(
    jobs: mpsc::Receiver<Work>,
    owner: mpsc::Sender<unix::Job>,
    periodic_tx: mpsc::SyncSender<Vec<(SessionLiveness, LivenessStatus)>>,
    table: &dyn ProcessTable,
) {
    while let Ok(work) = jobs.recv() {
        match work {
            Work::Periodic(observations) => {
                let processes: Vec<_> = observations
                    .iter()
                    .map(|prior| prior.process.clone())
                    .collect();
                let statuses = table.probe_all(&processes);
                let _ = periodic_tx.try_send(observations.into_iter().zip(statuses).collect());
            }
            Work::Request {
                mut job,
                prior,
                generation,
            } => {
                if job.reply.is_closed() {
                    continue;
                }
                let Some((session_id, prepared)) =
                    probe_command(&job.request.command, prior.as_ref(), generation, table)
                else {
                    continue;
                };
                job.probed = Some(Probed {
                    session_id,
                    prior,
                    generation,
                    prepared,
                });
                if let Err(mpsc::SendError(job)) = owner.send(*job) {
                    refuse(job, "the coordinator is stopping");
                }
            }
        }
    }
}

fn probe_command(
    command: &Command,
    prior: Option<&SessionLiveness>,
    generation: u64,
    table: &dyn ProcessTable,
) -> Option<(String, Command)> {
    match command {
        Command::ObserveSessionLiveness {
            session_id,
            process,
            ..
        } => {
            let status = table.probe(process);
            Some((
                session_id.clone(),
                Command::ObserveSessionLiveness {
                    session_id: session_id.clone(),
                    process: process.clone(),
                    status,
                },
            ))
        }
        Command::SessionResume {
            session_id,
            process,
            ..
        } => {
            let previous = prior.filter(|p| p.generation == generation && p.process != *process);
            let prepared = match previous {
                Some(prev) => {
                    let pair = [prev.process.clone(), process.clone()];
                    let exited = (table.probe_all(&pair).as_slice()
                        == [LivenessStatus::Exited, LivenessStatus::Alive])
                    .then(|| prev.process.clone());
                    Command::SessionResume {
                        session_id: session_id.clone(),
                        process: process.clone(),
                        exited,
                    }
                }
                None => Command::ObserveSessionLiveness {
                    session_id: session_id.clone(),
                    process: process.clone(),
                    status: table.probe(process),
                },
            };
            Some((session_id.clone(), prepared))
        }
        Command::Adopt { from, .. } => {
            let process = prior?.process.clone();
            let status = table.probe(&process);
            Some((
                from.clone(),
                Command::ObserveSessionLiveness {
                    session_id: from.clone(),
                    process,
                    status,
                },
            ))
        }
        _ => None,
    }
}

fn refuse(job: unix::Job, message: &str) {
    let question = unix::is_question(&job.request.command);
    let id = job.request.request_id;
    let _ = job.reply.send(unix::too_busy(id, question, message));
}

fn select_batch(state: &State, after: Option<&str>) -> Vec<SessionLiveness> {
    let mut observations: Vec<_> = if let Some(cursor) = after {
        state
            .session_liveness()
            .range::<str, _>((Bound::Excluded(cursor), Bound::Unbounded))
            .take(64)
            .map(|(_, value)| value.clone())
            .collect()
    } else {
        Vec::new()
    };
    if observations.is_empty() {
        observations = state
            .session_liveness()
            .values()
            .take(64)
            .cloned()
            .collect();
    }
    observations
}

fn record_batch(
    store: &mut Store,
    confirmed: &Confirmed,
    batch: Vec<(SessionLiveness, LivenessStatus)>,
    now: u64,
) {
    for (prior, status) in batch {
        record(store, confirmed, prior, status, now);
    }
}

/// Record one probe of `prior`'s process, unless the binding changed since
/// or the observation adds nothing: an unchanged reading is only noted in
/// `confirmed`, never written as an event.
fn record(
    store: &mut Store,
    confirmed: &Confirmed,
    prior: SessionLiveness,
    status: LivenessStatus,
    now: u64,
) {
    let Some(current) = store.state().session_liveness().get(&prior.session_id) else {
        return;
    };
    if current != &prior {
        return;
    }
    if current.generation == store.state().generation() && current.status == status {
        if status == LivenessStatus::Alive {
            confirmed
                .borrow_mut()
                .insert(prior.session_id, (prior.process, now));
        }
        return;
    }
    let command = Command::ObserveSessionLiveness {
        session_id: prior.session_id,
        process: prior.process,
        status,
    };
    let id = super::internal_request_id("liveness", store.state().generation(), now);
    let failure = match store.execute(&id, &command, &command, now) {
        Ok(Execution {
            outcome: Outcome::Error { code, message },
            ..
        }) => Some(format!("{code}: {message}")),
        Ok(_) => None,
        Err(error) => Some(error.to_string()),
    };
    if let Some(detail) = failure {
        crate::text::log_line::log_json(
            &serde_json::json!({"level":"warn","event":"process_observation_failed","detail":detail}),
        );
    }
}

#[cfg(test)]
mod sim_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Request;
    use tokio::sync::oneshot;

    struct TempStore {
        directory: std::path::PathBuf,
        store: Store,
    }

    impl TempStore {
        fn new(tag: &str) -> Self {
            let directory = std::env::temp_dir().join(format!(
                "langspan-liveness-worker-{tag}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir(&directory).unwrap();
            let store = Store::open(&directory.join("store.sqlite")).unwrap();
            Self { directory, store }
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn process(pid: u32, token: &str) -> ProcessIdentity {
        ProcessIdentity {
            pid,
            start_token: token.into(),
        }
    }

    fn seed_session(store: &mut Store, session_id: &str, proc_id: &ProcessIdentity, at_ms: u64) {
        let setup = [
            (
                format!("ws-{session_id}"),
                Command::WorkspaceRegister {
                    workspace_id: "work".into(),
                    root: "/work".into(),
                },
            ),
            (
                format!("sess-{session_id}"),
                Command::SessionRegister {
                    session_id: session_id.into(),
                    workspace_id: "work".into(),
                    parent: None,
                    headless: false,
                },
            ),
            (
                format!("live-{session_id}"),
                Command::ObserveSessionLiveness {
                    session_id: session_id.into(),
                    process: proc_id.clone(),
                    status: LivenessStatus::Alive,
                },
            ),
        ];
        for (id, command) in setup {
            let _ = store.execute(&id, &command, &command, at_ms).unwrap();
        }
    }

    /// A probe that finds the process still alive writes nothing, however
    /// long since the last event, and still spares a hook its own probe.
    #[test]
    fn an_unchanged_alive_probe_writes_nothing_and_coalesces_in_memory() {
        let mut fixture = TempStore::new("unchanged-alive");
        let proc_id = process(4243, "tok-4243");
        seed_session(&mut fixture.store, "session", &proc_id, 1);
        let prior = fixture.store.state().session_liveness()["session"].clone();
        let (sender, _work_rx) = mpsc::channel();
        let (periodic_tx, periodic) = mpsc::sync_channel(1);
        let mut worker = Worker {
            sender,
            periodic,
            periodic_pending: true,
            confirmed: Confirmed::default(),
        };
        assert!(!coalesced_alive(
            fixture.store.state(),
            &worker.confirmed,
            "session",
            &proc_id
        ));
        periodic_tx
            .try_send(vec![(prior.clone(), LivenessStatus::Alive)])
            .unwrap();
        worker.drain_periodic(&mut fixture.store, now_ms());
        assert_eq!(fixture.store.state().session_liveness()["session"], prior);
        assert!(coalesced_alive(
            fixture.store.state(),
            &worker.confirmed,
            "session",
            &proc_id
        ));
    }

    #[test]
    fn stale_periodic_result_does_not_overwrite_newer_evidence() {
        let mut fixture = TempStore::new("stale-periodic");
        let proc_id = process(4242, "tok-4242");
        seed_session(&mut fixture.store, "session", &proc_id, 1);

        let selected = select_batch(fixture.store.state(), None);
        assert_eq!(selected.len(), 1);
        let prior = selected[0].clone();

        let exited = Command::ObserveSessionLiveness {
            session_id: "session".into(),
            process: proc_id,
            status: LivenessStatus::Exited,
        };
        let execution = fixture
            .store
            .execute("hook-exit", &exited, &exited, 2)
            .unwrap();
        assert!(!matches!(execution.outcome, Outcome::Error { .. }));
        assert_eq!(
            fixture.store.state().session_liveness()["session"].status,
            LivenessStatus::Exited
        );

        let (sender, _work_rx) = mpsc::channel();
        let (periodic_tx, periodic) = mpsc::sync_channel(1);
        let mut worker = Worker {
            sender,
            periodic,
            periodic_pending: true,
            confirmed: Confirmed::default(),
        };
        periodic_tx
            .try_send(vec![(prior, LivenessStatus::Alive)])
            .unwrap();
        worker.drain_periodic(&mut fixture.store, 3);

        let current = &fixture.store.state().session_liveness()["session"];
        assert_eq!(current.status, LivenessStatus::Exited);
        assert_eq!(current.observed_at_ms, 2);
    }

    #[test]
    fn stale_request_result_is_revalidated_not_applied() {
        let mut fixture = TempStore::new("stale-request");
        let proc_id = process(5151, "tok-5151");
        seed_session(&mut fixture.store, "session", &proc_id, 1);

        let prior = fixture
            .store
            .state()
            .session_liveness()
            .get("session")
            .cloned();
        let generation = fixture.store.state().generation();

        let exited = Command::ObserveSessionLiveness {
            session_id: "session".into(),
            process: proc_id.clone(),
            status: LivenessStatus::Exited,
        };
        let execution = fixture
            .store
            .execute("hook-exit", &exited, &exited, 2)
            .unwrap();
        assert!(!matches!(execution.outcome, Outcome::Error { .. }));
        let updated_prior = fixture
            .store
            .state()
            .session_liveness()
            .get("session")
            .cloned();

        let (sender, work_rx) = mpsc::channel();
        let (_periodic_tx, periodic) = mpsc::sync_channel(1);
        let worker = Worker {
            sender,
            periodic,
            periodic_pending: false,
            confirmed: Confirmed::default(),
        };

        let (tx_open, mut rx_open) = oneshot::channel();
        let mut open_job = unix::Job::new(
            Request::new(
                "req-open",
                Command::ObserveSessionLiveness {
                    session_id: "session".into(),
                    process: proc_id.clone(),
                    status: LivenessStatus::Unknown,
                },
            ),
            tx_open,
        );
        let alive = || Probed {
            session_id: "session".into(),
            prior: prior.clone(),
            generation,
            prepared: Command::ObserveSessionLiveness {
                session_id: "session".into(),
                process: proc_id.clone(),
                status: LivenessStatus::Alive,
            },
        };
        open_job.probed = Some(alive());
        let (tx, _rx) = oneshot::channel();
        let mut adoption = unix::Job::new(
            Request::new(
                "adopt",
                Command::Adopt {
                    session_id: "new".into(),
                    from: "session".into(),
                    same_task: false,
                },
            ),
            tx,
        );
        adoption.probed = Some(alive());
        assert!(matches!(
            worker.dispatch(&mut fixture.store, adoption),
            Some((_, None))
        ));
        assert_eq!(
            fixture.store.state().session_liveness().get("session"),
            updated_prior.as_ref()
        );
        assert!(worker.dispatch(&mut fixture.store, open_job).is_none());
        assert!(matches!(
            rx_open.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        match work_rx.try_recv() {
            Ok(Work::Request {
                prior: queued_prior,
                generation: queued_gen,
                ..
            }) => {
                assert_eq!(queued_prior, updated_prior);
                assert_eq!(queued_gen, generation);
            }
            Ok(Work::Periodic(_)) => panic!("expected re-queued request work, got periodic"),
            Err(error) => panic!("expected stale open request to be re-probed: {error}"),
        }

        let (tx_closed, rx_closed) = oneshot::channel();
        drop(rx_closed);
        let mut closed_job = unix::Job::new(
            Request::new(
                "req-closed",
                Command::ObserveSessionLiveness {
                    session_id: "session".into(),
                    process: proc_id.clone(),
                    status: LivenessStatus::Unknown,
                },
            ),
            tx_closed,
        );
        closed_job.probed = Some(Probed {
            session_id: "session".into(),
            prior: prior.clone(),
            generation,
            prepared: Command::ObserveSessionLiveness {
                session_id: "session".into(),
                process: proc_id.clone(),
                status: LivenessStatus::Alive,
            },
        });
        assert!(worker.dispatch(&mut fixture.store, closed_job).is_none());
        assert!(matches!(work_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));

        let next_proc = process(5152, "tok-5152");
        let (tx_resume, mut rx_resume) = oneshot::channel();
        let mut resume_job = unix::Job::new(
            Request::new(
                "req-resume",
                Command::SessionResume {
                    session_id: "session".into(),
                    process: next_proc.clone(),
                    exited: None,
                },
            ),
            tx_resume,
        );
        resume_job.probed = Some(Probed {
            session_id: "session".into(),
            prior,
            generation,
            prepared: Command::SessionResume {
                session_id: "session".into(),
                process: next_proc,
                exited: Some(proc_id),
            },
        });
        assert!(worker.dispatch(&mut fixture.store, resume_job).is_none());
        assert!(matches!(
            rx_resume.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        match work_rx.try_recv() {
            Ok(Work::Request {
                prior: queued_prior,
                generation: queued_gen,
                ..
            }) => {
                assert_eq!(queued_prior, updated_prior);
                assert_eq!(queued_gen, generation);
            }
            Ok(Work::Periodic(_)) => panic!("expected re-queued resume work, got periodic"),
            Err(error) => panic!("expected stale resume request to be re-probed: {error}"),
        }
    }

    #[test]
    fn poll_periodic_keeps_cursor_when_nobody_probes() {
        let mut fixture = TempStore::new("no-prober");
        seed_session(&mut fixture.store, "s1", &process(6001, "tok-6001"), 1);
        seed_session(&mut fixture.store, "s2", &process(6002, "tok-6002"), 1);

        let (sender, _) = mpsc::channel();
        let (_periodic_tx, periodic) = mpsc::sync_channel(1);
        let mut worker = Worker {
            sender,
            periodic,
            periodic_pending: false,
            confirmed: Confirmed::default(),
        };

        let mut after = None;
        worker.poll_periodic(fixture.store.state(), &mut after);
        assert!(
            after.is_none(),
            "cursor advanced past what was not probed: {after:?}"
        );
        assert!(!worker.periodic_pending);
    }

    #[test]
    fn prepare_rejects_unprobed_liveness_commands() {
        let fixture = TempStore::new("prepare-reject");
        let proc_id = process(7001, "tok-7001");
        let observe = Command::ObserveSessionLiveness {
            session_id: "session".into(),
            process: proc_id.clone(),
            status: LivenessStatus::Unknown,
        };
        let resume = Command::SessionResume {
            session_id: "session".into(),
            process: proc_id,
            exited: None,
        };
        assert!(
            super::super::prepare::prepare(fixture.store.state(), &observe, &Default::default())
                .is_err()
        );
        assert!(
            super::super::prepare::prepare(fixture.store.state(), &resume, &Default::default())
                .is_err()
        );
    }
}
