use super::{
    Activity, COMPACTION_EVERY, Execution, IndexJob, IndexWork, Job, LivenessWorker, MAX_HELD,
    PruneJob, PruneResult, Reader, Registration, ScanResult, StateAnchor, Store, Transfer,
    WATCH_EVERY, auto_check_of, boundary_session, forward_report, forward_transfer, handle,
    indexed_workspaces, interface_message, is_report, is_transfer, next_workspace, note_turned_on,
    notify, observe_elsewhere, panic_for_test, rest_after, retired, scan_due, scan_timing_of,
    stale_pass, stale_report, touched_workspace, turning_on,
};
use super::{AskedToStop, Inputs, auto_check, auto_check_message};
use crate::daemon::report_worker::ReportJob;
use crate::daemon::subscriptions::Hub;
use crate::daemon::wake_worker::Wakes;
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
    pub(super) report_sender: mpsc::SyncSender<ReportJob>,
    pub(super) liveness_worker: LivenessWorker,
    pub(super) workspace_reader: Reader,
    pub(super) check_sender: mpsc::SyncSender<auto_check::Message>,
    pub(super) hub: Hub,
    pub(super) scan_sender: mpsc::SyncSender<crate::daemon::scan_worker::ScanJob>,
    pub(super) scan_results: mpsc::Receiver<ScanResult>,
    pub(super) index_sender: mpsc::SyncSender<IndexWork>,
    pub(super) wakes: Wakes,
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

/// Why a scan runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// Every checkout has its turn.
    Turn,
    /// An agent works in it.
    Urgent,
    /// It changed a moment ago, or is not read whole yet.
    Eager,
}

/// A checkout to scan again before its turn. The wait doubles with each scan
/// that finds nothing.
struct Eager {
    due: Instant,
    rest: Duration,
    /// How many files were still unread.
    unread: u64,
    changed: Instant,
}

/// How long after its last change a checkout is still scanned out of turn.
const LIVELY: Duration = Duration::from_secs(120);

/// The longest wait between turns. A scan looks at every file, which in a
/// very large repository takes long enough that a turn every two seconds
/// would keep a good part of a core busy.
const LONGEST_REST: Duration = Duration::from_secs(30);

pub(super) struct Owner {
    parts: Parts,
    handoffs: notify::Handoffs,
    scan_pending: bool,
    /// When the last scan began, and why.
    scan_began: Instant,
    lane: Lane,
    graph_reader: Option<crate::graph::Index>,
    scan_every: Duration,
    urgent_after: Duration,
    next_scan: Instant,
    /// When an urgent scan may start. All checkouts share one allowance: a
    /// fifth of a core for one busy checkout, half of one for any number.
    next_urgent: Instant,
    /// The checkouts that changed when last scanned, or are not read whole.
    eager: BTreeMap<String, Eager>,
    /// When the next of them may be scanned. They share a fifth of a core.
    next_eager: Instant,
    /// What a scan of each checkout takes when nothing changed and the machine
    /// is not busy, which makes one take many times longer.
    usual: BTreeMap<String, Duration>,
    /// The scans the indexer had no room for, the last of each checkout.
    unindexed: BTreeMap<String, IndexJob>,
    pub(super) next_liveness: Instant,
    previous_workspace: Option<String>,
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

/// How long to rest after a turn that found nothing: two hundred times what it
/// took once that is longer than the usual wait, `most`, so that looking at a
/// large idle repository takes about half a percent of one core. A `most`
/// shortened for a test stays the longest.
fn rest_unchanged(took: Duration, most: Duration) -> Duration {
    if took * 200 <= most || most < Duration::from_secs(2) {
        rest_after(took, 50, most)
    } else {
        (took * 200).min(LONGEST_REST)
    }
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
    pub(super) fn start(mut parts: Parts, clock: &impl Clock) -> Self {
        let handoffs = notify::Handoffs::default();
        crate::daemon::wake_worker::record_interrupted(&mut parts.store);
        let (scan_every, urgent_after) =
            scan_timing_of(std::env::var("LANGSPAN_TEST_SCAN_EVERY_MS").ok().as_deref());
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
            lane: Lane::Turn,
            graph_reader: None,
            scan_every,
            urgent_after,
            next_scan,
            next_urgent: next_scan,
            eager: BTreeMap::new(),
            next_eager: next_scan,
            usual: BTreeMap::new(),
            unindexed: BTreeMap::new(),
            next_liveness,
            previous_workspace: None,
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
            parts.wakes.tick(parts.store.state());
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
        } else if is_report(&job.request.command) {
            forward_report(&parts.store, &parts.report_sender, job);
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

    /// Decide when a checkout is scanned again out of turn: soon after a scan
    /// that found something, and at once while a first one gets further. One
    /// that changes all the time is scanned no more often than others.
    /// `found` is whether the scan found nothing, and what it left unread.
    fn pace(&mut self, workspace_id: &str, took: Duration, found: Option<(bool, u64)>) {
        let last = self.eager.remove(workspace_id);
        let began = self.scan_began;
        let left = last.as_ref().map_or(0, |last| last.unread);
        let (nothing, unread) = found.unwrap_or((true, left));
        let goes_on = found.is_some() && unread > 0 && (left == 0 || unread < left);
        let times = if goes_on { 2 } else { 5 };
        self.next_eager = began + took * times;
        let longest = (took * 10).max(self.scan_every / 2);
        let restless = |last: &Eager| began.duration_since(last.changed) < self.scan_every * 2;
        let (rest, changed) = match last {
            _ if goes_on => (took * times, began),
            Some(last) if !nothing && restless(&last) => (self.scan_every, began),
            _ if !nothing => (took * times, began),
            Some(last) => ((last.rest * 2).min(longest), last.changed),
            None => return,
        };
        if began.duration_since(changed) < LIVELY {
            let rest = rest.max(self.scan_every / 40);
            let eager = Eager {
                due: began + rest,
                rest,
                unread,
                changed,
            };
            self.eager.insert(workspace_id.to_owned(), eager);
        }
    }

    /// How long to rest after a turn.
    fn rest(&mut self, workspace_id: &str, took: Duration, nothing: bool) -> Duration {
        if !nothing {
            return rest_after(took, 50, self.scan_every);
        }
        let usual = self.usual.entry(workspace_id.to_owned()).or_insert(took);
        *usual = took.min(*usual * 2);
        rest_unchanged(*usual, self.scan_every)
    }

    /// Hand the indexer what it had no room for.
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
        let found = snapshot.as_ref().ok().map(|scanned| {
            let unread = scanned.snapshot.coverage.omitted;
            (scanned.checked.found_nothing(), unread)
        });
        let began = self.scan_began;
        match self.lane {
            Lane::Urgent => {
                let others_wait = self.urgent.iter().any(|id| *id != workspace_id);
                let times = if others_wait { 2 } else { 5 };
                self.next_urgent = began + rest_after(took, times, self.urgent_after);
            }
            Lane::Eager => {}
            Lane::Turn => {
                let nothing = found.is_some_and(|(nothing, _)| nothing);
                self.next_scan = began + self.rest(&workspace_id, took, nothing);
            }
        }
        self.pace(&workspace_id, took, found);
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
        let turn_due = now >= self.next_scan;
        let urgent_due = now >= self.next_urgent && !self.urgent.is_empty();
        let eager_due = now >= self.next_eager && self.eager.values().any(|one| one.due <= now);
        let out_of_turn = urgent_due || eager_due;
        if !scan_due(now, self.next_scan, self.scan_pending, out_of_turn) {
            return;
        }
        let turn_waits = self.lane != Lane::Turn && turn_due;
        self.check_retired_workspaces();
        let state = self.parts.store.state();
        let live = |id: &str| Registration::of(state, id).filter(|of| of.root.is_dir());
        let (urgent, eager) = (&mut self.urgent, &mut self.eager);
        let mut chosen = (urgent_due && !turn_waits)
            .then(|| std::iter::from_fn(|| urgent.pop_front()).find_map(|id| live(&id)))
            .flatten()
            .map(|of| (Lane::Urgent, of));
        if chosen.is_none() && eager_due && !turn_waits {
            chosen = std::iter::from_fn(|| {
                let due = eager.iter().filter(|(_, one)| one.due <= now);
                let (id, _) = due.min_by_key(|(_, one)| one.due)?;
                let id = id.clone();
                eager.get_mut(&id)?.due = now + LONGEST_REST;
                Some(id)
            })
            .find_map(|id| live(&id))
            .map(|of| (Lane::Eager, of));
        }
        if chosen.is_none() && !turn_due {
            return;
        }
        let (lane, workspace) = match chosen {
            Some((lane, of)) => (lane, Some(of)),
            None => {
                let mut cursor = self.previous_workspace.clone();
                let next = state.workspaces().iter().find_map(|_| {
                    let (id, _) = next_workspace(state, cursor.as_deref())?;
                    cursor = Some(id.clone());
                    let rests = self.eager.get(&id).is_some_and(|one| one.due > now);
                    (!rests).then(|| Registration::of(state, &id)).flatten()
                });
                self.previous_workspace = cursor;
                (Lane::Turn, next)
            }
        };
        self.lane = lane;
        if let Some(of) = workspace {
            self.urgent.retain(|id| *id != of.workspace_id);
            let previous = self.parts.store.previous_scan(&of.workspace_id);
            match self.parts.scan_sender.try_send((of, previous)) {
                Ok(()) => {
                    self.scan_pending = true;
                }
                Err(error) => crate::text::log_line::log_json(
                    &serde_json::json!({"level":"error","event":"git_worker_unavailable","detail":error.to_string()}),
                ),
            }
        }
        self.scan_began = clock.instant();
        match self.lane {
            Lane::Turn => self.next_scan = self.scan_began + self.scan_every,
            Lane::Urgent => self.next_urgent = self.scan_began + self.urgent_after,
            Lane::Eager => {}
        }
    }

    fn drop_workspace_tracking(&mut self, workspace_id: &str) {
        self.urgent.retain(|id| id != workspace_id);
        self.eager.remove(workspace_id);
        self.usual.remove(workspace_id);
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
