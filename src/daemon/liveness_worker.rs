use super::unix::{self, LIVENESS_COALESCE_MS, now_ms};
use crate::store::{Execution, Store};
use langspan_core::{
    Command, ErrorCode, LivenessStatus, Outcome, ProcessIdentity, SessionLiveness, State,
};
use std::{ops::Bound, sync::mpsc};

/// Prepared liveness command returned from the background probe worker.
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

/// Runs process liveness probes off the state owner thread.
pub(super) struct Worker {
    sender: mpsc::SyncSender<Work>,
    periodic: mpsc::Receiver<Vec<(SessionLiveness, LivenessStatus)>>,
    periodic_pending: bool,
}

impl Worker {
    /// Starts the dedicated liveness probe thread.
    pub(super) fn start(owner: mpsc::SyncSender<unix::Job>) -> std::io::Result<Self> {
        let (sender, jobs) = mpsc::sync_channel::<Work>(16);
        let (periodic_tx, periodic) =
            mpsc::sync_channel::<Vec<(SessionLiveness, LivenessStatus)>>(1);
        std::thread::Builder::new()
            .name("langspan-liveness".into())
            .spawn(move || run_worker(jobs, owner, periodic_tx))?;
        Ok(Self {
            sender,
            periodic,
            periodic_pending: false,
        })
    }

    /// Dispatches a liveness or resume request that requires a process probe.
    pub(super) fn dispatch(
        &self,
        store: &Store,
        mut job: unix::Job,
    ) -> Option<(unix::Job, Option<Command>)> {
        let state = store.state();
        if let Some(done) = job.probed.take() {
            if done.generation == state.generation()
                && state.session_liveness().get(&done.session_id) == done.prior.as_ref()
            {
                return Some((job, Some(done.prepared)));
            }
            if job.reply.is_closed() {
                return None;
            }
        }
        if !crate::protocol::answers(job.request.version)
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
                if coalesced_alive(state, session_id, process) {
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
                if !differs && coalesced_alive(state, session_id, process) {
                    let prepared = Command::ObserveSessionLiveness {
                        session_id: session_id.clone(),
                        process: process.clone(),
                        status: LivenessStatus::Alive,
                    };
                    return Some((job, Some(prepared)));
                }
                session_id.clone()
            }
            _ => return Some((job, None)),
        };
        let prior = state.session_liveness().get(&session).cloned();
        let generation = state.generation();
        match self.sender.try_send(Work::Request {
            job: Box::new(job),
            prior,
            generation,
        }) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(Work::Request { job, .. })) => {
                refuse(*job, "liveness worker busy");
            }
            Err(mpsc::TrySendError::Disconnected(Work::Request { job, .. })) => {
                refuse(*job, "liveness worker unavailable");
            }
            Err(mpsc::TrySendError::Full(Work::Periodic(_)))
            | Err(mpsc::TrySendError::Disconnected(Work::Periodic(_))) => {}
        }
        None
    }

    /// Starts one periodic liveness batch when none is already in flight.
    pub(super) fn poll_periodic(&mut self, state: &State, after: &mut Option<String>) {
        if self.periodic_pending {
            return;
        }
        let observations = select_batch(state, after);
        if observations.is_empty() {
            return;
        }
        if self.sender.try_send(Work::Periodic(observations)).is_ok() {
            self.periodic_pending = true;
        }
    }

    /// Records the latest completed periodic batch, if one has arrived.
    pub(super) fn drain_periodic(&mut self, store: &mut Store, now: u64) {
        if let Ok(batch) = self.periodic.try_recv() {
            self.periodic_pending = false;
            record_batch(store, batch, now);
        }
    }
}

fn coalesced_alive(state: &State, session: &str, process: &ProcessIdentity) -> bool {
    state.session_liveness().get(session).is_some_and(|prior| {
        prior.process == *process
            && prior.generation == state.generation()
            && prior.status == LivenessStatus::Alive
            && now_ms().saturating_sub(prior.observed_at_ms) < LIVENESS_COALESCE_MS
    })
}

fn run_worker(
    jobs: mpsc::Receiver<Work>,
    owner: mpsc::SyncSender<unix::Job>,
    periodic_tx: mpsc::SyncSender<Vec<(SessionLiveness, LivenessStatus)>>,
) {
    while let Ok(work) = jobs.recv() {
        match work {
            Work::Periodic(observations) => {
                let processes: Vec<_> = observations
                    .iter()
                    .map(|prior| prior.process.clone())
                    .collect();
                let statuses = crate::process::probe_all(&processes);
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
                    probe_command(&job.request.command, prior.as_ref(), generation)
                else {
                    continue;
                };
                job.probed = Some(Probed {
                    session_id,
                    prior,
                    generation,
                    prepared,
                });
                if let Err(mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job)) =
                    owner.try_send(*job)
                {
                    refuse(job, "state owner request queue unavailable");
                }
            }
        }
    }
}

fn probe_command(
    command: &Command,
    prior: Option<&SessionLiveness>,
    generation: u64,
) -> Option<(String, Command)> {
    match command {
        Command::ObserveSessionLiveness {
            session_id,
            process,
            ..
        } => {
            let status = crate::process::probe(process);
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
                    let exited = (crate::process::probe_all(&pair).as_slice()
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
                    status: crate::process::probe(process),
                },
            };
            Some((session_id.clone(), prepared))
        }
        _ => None,
    }
}

fn refuse(job: unix::Job, message: &str) {
    let _ = job.reply.send(unix::error(
        job.request.request_id,
        0,
        ErrorCode::CoordinationUnavailable,
        format!("{message}; retry the identical request ID"),
    ));
}

/// Selects the next page of up to 64 tracked session processes to probe.
pub(super) fn select_batch(state: &State, after: &mut Option<String>) -> Vec<SessionLiveness> {
    let mut observations: Vec<_> = if let Some(cursor) = after.as_ref() {
        state
            .session_liveness()
            .range((Bound::Excluded(cursor.clone()), Bound::Unbounded))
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
    if let Some(last) = observations.last() {
        *after = Some(last.session_id.clone());
    }
    observations
}

/// Records probed session liveness statuses that still match current bindings.
pub(super) fn record_batch(
    store: &mut Store,
    batch: Vec<(SessionLiveness, LivenessStatus)>,
    now: u64,
) {
    for (prior, status) in batch {
        let Some(current) = store.state().session_liveness().get(&prior.session_id) else {
            continue;
        };
        if current.process != prior.process || current.generation != prior.generation {
            continue;
        }
        let same = current.generation == store.state().generation() && current.status == status;
        if same
            && (status == LivenessStatus::Exited
                || now.saturating_sub(current.observed_at_ms) < LIVENESS_COALESCE_MS)
        {
            continue;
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
            eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"process_observation_failed","detail":detail})
            );
        }
    }
}
