use super::{
    Activity, COMPACTION_EVERY, Execution, IndexJob, IndexWork, Job, LivenessWorker, MAX_HELD,
    PruneJob, PruneResult, Reader, Registration, ScanResult, StateAnchor, Store, Transfer,
    WATCH_EVERY, auto_check_of, boundary_session, forward_transfer, handle, indexed_workspaces,
    interface_message, is_transfer, next_workspace, note_turned_on, notify, observe_elsewhere,
    panic_for_test, rest_after, retired, scan_due, scan_timing_of, stale_pass, stale_report,
    touched_workspace, turning_on,
};
use super::{AskedToStop, Inputs, auto_check, auto_check_message};
use crate::daemon::subscriptions::Hub;
use crate::time::clock::Clock;
use langspan_core::{Command, Outcome};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

pub(super) struct Parts {
    pub(super) store: Store,
    pub(super) database: PathBuf,
    pub(super) graph_path: PathBuf,
    pub(super) directory: PathBuf,
    pub(super) transfer_sender: mpsc::SyncSender<Transfer>,
    pub(super) liveness_worker: LivenessWorker,
    pub(super) workspace_reader: Reader,
    pub(super) check_sender: mpsc::SyncSender<auto_check::Message>,
    pub(super) hub: Hub,
    pub(super) scan_sender: mpsc::SyncSender<crate::daemon::scan_worker::ScanJob>,
    pub(super) scan_results: mpsc::Receiver<ScanResult>,
    pub(super) index_sender: mpsc::SyncSender<IndexWork>,
    pub(super) notice_sender: mpsc::SyncSender<notify::Notice>,
    pub(super) asked_to_stop: AskedToStop,
    pub(super) anchor: StateAnchor,
    pub(super) idle_limit: Option<Duration>,
    pub(super) slots: Arc<Semaphore>,
    pub(super) held: Arc<Semaphore>,
    pub(super) max_clients: usize,
    pub(super) activity: Activity,
    pub(super) check_runs: auto_check::Runs,
    pub(super) write_counts: auto_check::WriteCounts,
    pub(super) retention_days: Option<u32>,
    pub(super) handoff_after: Duration,
    pub(super) link_epochs: crate::daemon::remote_worker::LinkEpochs,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Flow {
    Continue,
    Stop {
        level: &'static str,
        reason: &'static str,
        detail: String,
        code: i32,
    },
}

const INITIAL_PRUNE_BACKOFF: Duration = Duration::from_millis(250);
const MAX_PRUNE_BACKOFF: Duration = Duration::from_secs(30);

/// The longest wait between turns. A scan looks at every file, which in a
/// very large repository takes long enough that a turn every two seconds
/// would keep a good part of a core busy.
const LONGEST_REST: Duration = Duration::from_secs(30);
const STIRS: Duration = Duration::from_secs(120);

/// How often Git is asked about a checkout in which a glance shows nothing new,
/// for what no glance shows, such as a setting. A session's request goes first,
/// and all checkouts share a hundredth of a core for it, so it can take longer.
const ASK_EVERY: Duration = Duration::from_secs(60);

/// Why the last scan was made. Each kind rests for itself.
#[derive(Clone, Copy, PartialEq)]
enum Turn {
    Looking,
    Urgent,
    Asking,
}

pub(super) struct Owner {
    parts: Parts,
    handoffs: notify::Handoffs,
    scan_pending: bool,
    scan_began: Instant,
    turn: Turn,
    graph_reader: Option<crate::graph::Index>,
    scan_every: Duration,
    urgent_after: Duration,
    next_scan: Instant,
    next_asking: Instant,
    /// When an urgent scan may start. All checkouts share one allowance: a
    /// fifth of a core for one busy checkout, half of one for any number.
    next_urgent: Instant,
    /// The files each checkout has that no scan got to yet.
    unread: BTreeMap<String, u64>,
    /// When a scan last found something, or a session last asked for one.
    stirred: Instant,
    unindexed: BTreeMap<String, IndexJob>,
    pub(super) next_liveness: Instant,
    previous_workspace: Option<String>,
    previous_asked: Option<String>,
    previous_session: Option<String>,
    scan_errors: BTreeMap<String, String>,
    last_maintenance_error: Option<String>,
    urgent: VecDeque<String>,
    next_compaction: Instant,
    compaction: crate::daemon::upkeep::Compaction,
    next_watch: Instant,
    refusals: langspan_core::Refusals,
    retired_workspaces: BTreeSet<String>,
    pending_forget: BTreeSet<String>,
    prune_pending: bool,
    prune_in_flight: bool,
    prune_retry_at: Option<Instant>,
    prune_backoff: Duration,
    prune_results_tx: mpsc::SyncSender<PruneResult>,
    prune_results_rx: mpsc::Receiver<PruneResult>,
}

/// While something stirs in one of `checkouts`, each gets a fiftieth of a core
/// and all of them at most a tenth; once nothing does they share a fiftieth.
/// A `most` shortened for a test stays the longest.
fn rest_of_turn(took: Duration, most: Duration, stirs: bool, checkouts: u32) -> Duration {
    if most < Duration::from_secs(2) {
        return rest_after(took, 50, most);
    }
    let (times, least) = if stirs {
        (50 / checkouts.clamp(1, 5), 10)
    } else {
        (50, 50)
    };
    rest_after(took, times, most).max((took * least).min(LONGEST_REST))
}

fn raise(notice_sender: &mpsc::SyncSender<notify::Notice>, notice: notify::Notice) {
    let kind = notice.kind.name();
    if notice_sender.try_send(notice).is_err() {
        crate::text::log_line::log_json(
            &serde_json::json!({"level":"info","event":"notice_dropped","kind":kind,"reason":"queue_full"}),
        );
    }
}

impl Owner {
    pub(super) fn start(parts: Parts, clock: &impl Clock) -> Self {
        let handoffs = notify::Handoffs::default();
        let (scan_every, urgent_after) = scan_timing_of(
            crate::text::test_setting::var("LANGSPAN_TEST_SCAN_EVERY_MS")
                .ok()
                .as_deref(),
        );
        let next_scan = clock.instant();
        let next_liveness = clock.instant();
        let next_compaction = clock.instant();
        let next_watch = clock.instant() + WATCH_EVERY;
        let (prune_results_tx, prune_results_rx) = mpsc::sync_channel(4);
        let mut owner = Self {
            parts,
            handoffs,
            scan_pending: false,
            scan_began: next_scan,
            turn: Turn::Looking,
            graph_reader: None,
            scan_every,
            urgent_after,
            next_scan,
            next_asking: next_scan + ASK_EVERY,
            next_urgent: next_scan,
            unread: BTreeMap::new(),
            stirred: next_scan,
            unindexed: BTreeMap::new(),
            next_liveness,
            previous_workspace: None,
            previous_asked: None,
            previous_session: None,
            scan_errors: BTreeMap::new(),
            last_maintenance_error: None,
            urgent: VecDeque::new(),
            next_compaction,
            compaction: Default::default(),
            next_watch,
            refusals: langspan_core::Refusals::default(),
            retired_workspaces: BTreeSet::new(),
            pending_forget: BTreeSet::new(),
            prune_pending: false,
            prune_in_flight: false,
            prune_retry_at: None,
            prune_backoff: INITIAL_PRUNE_BACKOFF,
            prune_results_tx,
            prune_results_rx,
        };
        for (id, workspace) in owner.parts.store.state().workspaces() {
            if retired(Path::new(&workspace.root)) {
                owner.retired_workspaces.insert(id.as_str().to_owned());
            }
        }
        if !owner.retired_workspaces.is_empty()
            && !indexed_workspaces(owner.parts.store.state()).is_empty()
        {
            owner
                .pending_forget
                .extend(owner.retired_workspaces.iter().cloned());
            owner.prune_pending = true;
        }
        owner
    }

    pub(super) fn wait(&self) -> Duration {
        self.parts
            .store
            .maintenance_wait(Duration::from_millis(100))
    }

    pub(super) fn step(&mut self, clock: &impl Clock, job: Option<Job>) -> Flow {
        if let Some(job) = job {
            self.serve(clock, job);
        }
        self.take_prune_result(clock);
        let now = clock.now_ms();
        self.maintain(now);
        self.take_scan(now);
        self.index_waiting();
        let parts = &mut self.parts;
        if let Some(days) = parts.retention_days
            && parts
                .store
                .compaction_due(self.next_compaction, clock.instant())
        {
            self.next_compaction = clock.instant() + COMPACTION_EVERY;
            self.compaction.start(&parts.store, &parts.database, days);
        }
        self.compaction.step(&mut parts.store);
        parts.liveness_worker.drain_periodic(&mut parts.store, now);
        if clock.instant() >= self.next_liveness {
            parts
                .liveness_worker
                .poll_periodic(parts.store.state(), &mut self.previous_session);
            for notice in
                self.handoffs
                    .due(parts.store.state(), clock.instant(), parts.handoff_after)
            {
                raise(&parts.notice_sender, notice);
            }
            self.next_liveness = clock.instant() + Duration::from_secs(1);
        }
        if let Some(signal) = parts.asked_to_stop.get() {
            return Flow::Stop {
                level: "info",
                reason: "signal",
                detail: format!("received {signal}"),
                code: 0,
            };
        }
        let mut watch_ticked = false;
        if clock.instant() >= self.next_watch {
            self.next_watch = clock.instant() + WATCH_EVERY;
            watch_ticked = true;
            if let Some((reason, detail)) = parts.anchor.lost() {
                return Flow::Stop {
                    level: "warn",
                    reason,
                    detail,
                    code: 1,
                };
            }
            if let Some(limit) = parts.idle_limit
                && parts.slots.available_permits() == parts.max_clients
                && parts.held.available_permits() == MAX_HELD
                && !parts.check_runs.any()
                && parts.activity.idle_at(clock.instant()) >= limit
            {
                return Flow::Stop {
                    level: "info",
                    reason: "idle",
                    detail: format!("no client for {} ms", limit.as_millis()),
                    code: 0,
                };
            }
        }
        parts.hub.committed();
        let tapped = parts.store.take_tapped();
        for notice in notify::notices_for(parts.store.state(), &tapped) {
            raise(&parts.notice_sender, notice);
        }
        if watch_ticked {
            self.check_retired_workspaces();
        }
        self.start_scan(clock);
        self.flush_prune(clock);
        let parts = &mut self.parts;
        let counts = parts.store.state().writes();
        let mut published = parts.write_counts.lock().unwrap_or_else(|e| e.into_inner());
        if *published != *counts {
            published.clone_from(counts);
        }
        Flow::Continue
    }

    fn serve(&mut self, clock: &impl Clock, job: Job) {
        let parts = &mut self.parts;
        panic_for_test(&job.request.request_id);
        if self.graph_reader.is_none() {
            self.graph_reader = crate::graph::Index::open_reader(&parts.graph_path).ok();
        }
        if let Some(refused) = stale_report(parts.store.state(), &job)
            .or_else(|| stale_pass(parts.store.state(), &parts.link_epochs, &job))
        {
            let _ = job.reply.send(refused);
        } else if is_transfer(&job.request.command) {
            forward_transfer(parts.store.state(), &parts.transfer_sender, job);
        } else if let Some((job, probed)) = parts.liveness_worker.dispatch(&mut parts.store, job)
            && let Some((job, inputs)) = parts.workspace_reader.dispatch(&parts.store, job)
        {
            let inputs = match probed {
                Some(prepared) => Inputs::Prepared(Box::new(prepared)),
                None => inputs,
            };
            let store = &mut parts.store;
            let graph_reader = self.graph_reader.as_ref();
            let touched = touched_workspace(store.state(), &job.request.command);
            let check_before = auto_check_of(store.state(), &job.request.command);
            let boundary = boundary_session(&job.request.command);
            let registration = crate::daemon::refusals::registration(&job.request.command);
            let turning_on = turning_on(store.state(), &job.request.command);
            let mut response = handle(store, graph_reader, &parts.directory, job.request, inputs);
            let removed = (!response.replayed)
                .then(|| match &response.outcome {
                    Outcome::WorkspaceRemoval {
                        workspace_id,
                        applied: true,
                        ..
                    } => Some(workspace_id.clone()),
                    _ => None,
                })
                .flatten();
            let activated = (!response.replayed)
                .then(|| match &response.outcome {
                    Outcome::Workspace { workspace }
                    | Outcome::WorkspaceMoved { workspace, .. } => {
                        Some(workspace.workspace_id.clone())
                    }
                    _ => None,
                })
                .flatten();
            note_turned_on(&parts.link_epochs, store.state(), turning_on);
            crate::daemon::refusals::note(
                &mut self.refusals,
                registration,
                store.state(),
                &mut response,
                clock.now_ms(),
            );
            let messages = [
                auto_check_message(
                    store.state(),
                    graph_reader,
                    check_before,
                    boundary,
                    &response,
                ),
                interface_message(store.state(), graph_reader, &response),
            ];
            for message in messages.into_iter().flatten() {
                if let Err(error) = parts.check_sender.try_send(message) {
                    crate::text::log_line::log_json(
                        &serde_json::json!({"level":"warn","event":"auto_check_unavailable","detail":error.to_string()}),
                    );
                }
            }
            if let Some(id) = touched
                && !self.urgent.contains(&id)
                && self.urgent.len() < 64
            {
                self.urgent.push_back(id);
            }
            parts.hub.1.answer(store.state(), response, job.reply);
            if let Some(id) = removed {
                self.note_removed(&id);
            }
            if let Some(id) = activated {
                self.note_workspace_active(&id);
            }
        }
    }

    fn maintain(&mut self, now: u64) {
        match self.parts.store.maintain(now) {
            Ok(()) => {
                self.last_maintenance_error = None;
            }
            Err(error) => {
                let message = error.to_string();
                if self.last_maintenance_error.as_ref() != Some(&message) {
                    crate::text::log_line::log_json(
                        &serde_json::json!({"level":"error","event":"maintenance_failed","detail":message}),
                    );
                    self.last_maintenance_error = Some(message);
                }
            }
        }
    }

    /// Whether a first scan got further and has more to read.
    fn goes_on(&mut self, workspace_id: &str, unread: u64) -> bool {
        let before = self.unread.insert(workspace_id.to_owned(), unread);
        unread > 0 && before.is_none_or(|before| before == 0 || unread < before)
    }

    fn index_waiting(&mut self) {
        while let Some((id, job)) = self.unindexed.pop_first() {
            let sent = self.parts.index_sender.try_send(IndexWork::Update(job));
            if let Err(mpsc::TrySendError::Full(IndexWork::Update(job))) = sent {
                self.unindexed.insert(id, job);
                return;
            }
        }
    }

    fn take_scan(&mut self, now: u64) {
        let Ok(ScanResult { of, snapshot, took }) = self.parts.scan_results.try_recv() else {
            return;
        };
        self.scan_pending = false;
        let workspace_id = of.workspace_id.clone();
        let found = snapshot.as_ref().ok();
        let goes_on =
            found.is_some_and(|found| self.goes_on(&workspace_id, found.snapshot.coverage.omitted));
        let nothing = found.is_none_or(|found| found.checked.found_nothing());
        if self.turn == Turn::Urgent || !nothing {
            self.stirred = self.scan_began;
        }
        let checkouts = self.parts.store.state().workspaces().len().max(1) as u32;
        match self.turn {
            Turn::Urgent => {
                let others_wait = self.urgent.iter().any(|id| *id != workspace_id);
                let times = if others_wait || goes_on { 2 } else { 5 };
                self.next_urgent = self.scan_began + rest_after(took, times, self.urgent_after);
            }
            Turn::Looking => {
                let stirs = self.scan_began.duration_since(self.stirred) < STIRS;
                let rest = rest_of_turn(took, self.scan_every, stirs, checkouts);
                self.next_scan = self.scan_began + rest;
            }
            Turn::Asking => {
                self.next_asking = self.scan_began + (ASK_EVERY / checkouts).max(took * 100);
            }
        }
        if goes_on && !self.urgent.contains(&workspace_id) {
            self.urgent.push_back(workspace_id.clone());
        }
        let parts = &mut self.parts;
        let store = &mut parts.store;
        let retired_scan = self.retired_workspaces.contains(&workspace_id) || retired(&of.root);
        let recorded = if of.is_current(store.state()) && !retired_scan {
            snapshot
                .and_then(|scanned| {
                    let snapshot = &scanned.snapshot;
                    store.record_verified_scan(&workspace_id, snapshot, scanned.checked, now)?;
                    let job = IndexJob {
                        of,
                        scan: scanned.view,
                        live: indexed_workspaces(store.state()),
                    };
                    self.unindexed.insert(workspace_id.clone(), job);
                    Ok(crate::store::bound_scan_coverage(
                        &workspace_id,
                        snapshot.coverage.clone(),
                    ))
                })
                .map_err(|e| e.to_string())
        } else if of.is_current(store.state()) {
            Err("workspace root was removed before the observation could be recorded".into())
        } else {
            Err("workspace changed before the observation could be recorded".into())
        };
        if store.state().workspaces().contains_key(&workspace_id) {
            let command = Command::ObserveScan {
                workspace_id: workspace_id.clone(),
                failure: recorded.as_ref().err().cloned(),
                coverage: recorded.as_ref().ok().cloned(),
            };
            let id =
                crate::daemon::internal_request_id("scan-outcome", store.state().generation(), now);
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
                    &serde_json::json!({"level":"warn","event":"scan_outcome_not_recorded","workspace_id":workspace_id,"detail":detail}),
                );
            }
            observe_elsewhere(store, self.graph_reader.as_ref(), &workspace_id, now);
        }
        let scan_failed = recorded.is_err();
        match recorded {
            Ok(_) => {
                if self.scan_errors.remove(&workspace_id).is_some() {
                    crate::text::log_line::log_json(
                        &serde_json::json!({"level":"info","event":"git_observation_recovered","workspace_id":workspace_id}),
                    );
                }
            }
            Err(detail) => {
                if self.scan_errors.get(&workspace_id) != Some(&detail) {
                    crate::text::log_line::log_json(
                        &serde_json::json!({"level":"warn","event":"git_observation_incomplete","workspace_id":workspace_id,"detail":detail}),
                    );
                    self.scan_errors.insert(workspace_id, detail);
                }
            }
        }
        if scan_failed {
            self.check_retired_workspaces();
        }
    }

    fn start_scan(&mut self, clock: &impl Clock) {
        let now = clock.instant();
        let urgent_due = now >= self.next_urgent && !self.urgent.is_empty();
        let asks = self.urgent.is_empty() && now >= self.next_asking;
        if !scan_due(now, self.next_scan, self.scan_pending, urgent_due || asks) {
            return;
        }
        let turn_waits = self.turn == Turn::Urgent && now >= self.next_scan;
        self.check_retired_workspaces();
        let state = self.parts.store.state();
        let urgent = (urgent_due && !turn_waits)
            .then(|| {
                std::iter::from_fn(|| self.urgent.pop_front())
                    .find_map(|id| Registration::of(state, &id).filter(|of| of.root.is_dir()))
            })
            .flatten();
        let (turn, cursor) = match (&urgent, asks) {
            (Some(_), _) => (Turn::Urgent, &mut self.previous_workspace),
            (None, true) => (Turn::Asking, &mut self.previous_asked),
            (None, false) => (Turn::Looking, &mut self.previous_workspace),
        };
        self.turn = turn;
        let workspace = urgent.or_else(|| {
            let (id, _) = next_workspace(state, cursor.as_deref())?;
            let next = Registration::of(state, &id)?;
            *cursor = Some(next.workspace_id.clone());
            Some(next)
        });
        if let Some(of) = workspace {
            self.urgent.retain(|id| *id != of.workspace_id);
            let previous = self.parts.store.previous_scan(&of.workspace_id);
            match self.parts.scan_sender.try_send((of, (previous, asks))) {
                Ok(()) => {
                    self.scan_pending = true;
                }
                Err(error) => crate::text::log_line::log_json(
                    &serde_json::json!({"level":"error","event":"git_worker_unavailable","detail":error.to_string()}),
                ),
            }
        }
        self.scan_began = clock.instant();
        match self.turn {
            Turn::Urgent => self.next_urgent = self.scan_began + self.urgent_after,
            Turn::Looking => self.next_scan = self.scan_began + self.scan_every,
            Turn::Asking => self.next_asking = self.scan_began + ASK_EVERY,
        }
    }

    fn drop_workspace_tracking(&mut self, workspace_id: &str) {
        self.urgent.retain(|id| id != workspace_id);
        self.unread.remove(workspace_id);
        self.unindexed.remove(workspace_id);
        self.scan_errors.remove(workspace_id);
    }

    fn note_removed(&mut self, workspace_id: &str) {
        self.drop_workspace_tracking(workspace_id);
        self.retired_workspaces.remove(workspace_id);
        self.pending_forget.insert(workspace_id.to_owned());
        self.prune_pending = true;
        self.prune_retry_at = None;
    }

    fn note_workspace_active(&mut self, workspace_id: &str) {
        self.pending_forget.remove(workspace_id);
        self.retired_workspaces.remove(workspace_id);
        if self.pending_forget.is_empty() {
            self.prune_pending = false;
            self.prune_retry_at = None;
            self.prune_backoff = INITIAL_PRUNE_BACKOFF;
        }
    }

    fn check_retired_workspaces(&mut self) {
        let workspaces = self.parts.store.state().workspaces();
        self.retired_workspaces
            .retain(|id| workspaces.contains_key(id.as_str()));
        let mut newly_retired = Vec::new();
        for (id, workspace) in workspaces {
            let key = id.as_str();
            if retired(Path::new(&workspace.root)) {
                if self.retired_workspaces.insert(key.to_owned()) {
                    newly_retired.push(key.to_owned());
                }
            } else {
                self.retired_workspaces.remove(key);
            }
        }
        for id in newly_retired {
            self.drop_workspace_tracking(&id);
            self.pending_forget.insert(id);
            self.prune_pending = true;
            self.prune_retry_at = None;
        }
    }

    fn take_prune_result(&mut self, clock: &impl Clock) {
        while let Ok(result) = self.prune_results_rx.try_recv() {
            self.prune_in_flight = false;
            if result.succeeded {
                self.prune_backoff = INITIAL_PRUNE_BACKOFF;
                if !self.prune_pending {
                    self.prune_retry_at = None;
                }
                continue;
            }
            let live = indexed_workspaces(self.parts.store.state());
            for id in result.forget {
                if !live.iter().any(|kept| kept == &id) {
                    self.pending_forget.insert(id);
                }
            }
            if !self.pending_forget.is_empty() {
                self.prune_pending = true;
                self.prune_retry_at = Some(clock.instant() + self.prune_backoff);
                self.prune_backoff = (self.prune_backoff * 2).min(MAX_PRUNE_BACKOFF);
            } else {
                self.prune_backoff = INITIAL_PRUNE_BACKOFF;
                self.prune_retry_at = None;
            }
        }
    }

    fn flush_prune(&mut self, clock: &impl Clock) {
        if !self.prune_pending || self.prune_in_flight {
            return;
        }
        if let Some(retry_at) = self.prune_retry_at
            && clock.instant() < retry_at
        {
            return;
        }
        let live = indexed_workspaces(self.parts.store.state());
        self.pending_forget
            .retain(|id| !live.iter().any(|kept| kept == id));
        if self.pending_forget.is_empty() {
            self.prune_pending = false;
            self.prune_retry_at = None;
            self.prune_backoff = INITIAL_PRUNE_BACKOFF;
            return;
        }
        let job = PruneJob {
            live,
            forget: self.pending_forget.iter().cloned().collect(),
            reply: Some(self.prune_results_tx.clone()),
        };
        match self.parts.index_sender.try_send(IndexWork::Prune(job)) {
            Ok(()) => {
                self.prune_in_flight = true;
                self.prune_pending = false;
                self.prune_retry_at = None;
                self.pending_forget.clear();
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.prune_in_flight = false;
                self.prune_pending = false;
                self.prune_retry_at = None;
                self.pending_forget.clear();
            }
            Err(mpsc::TrySendError::Full(_)) => {}
        }
    }
}
