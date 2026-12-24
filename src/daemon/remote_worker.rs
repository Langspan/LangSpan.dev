//! The host worker, which checks the agent hosts for a LangSpan install, and
//! the remote worker, which receives and publishes over the network with a
//! backoff, both off the state owner's thread.

use super::unix::{Job, ask, ask_in_pass, now_ms};
use crate::text::log_line::log_json;
use langspan_core::{Command, Outcome};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const REMOTE_DEADLINE: Duration = Duration::from_secs(20);
/// Unchanged work is republished this often, so teammates can tell a
/// quiet participant from a disconnected one.
const REMOTE_HEARTBEAT: Duration = Duration::from_secs(120);

/// For tests only, in a debug build: a worker thread panics as it starts
/// when `LANGSPAN_TEST_PANIC_IN_THREAD` names it, so a test can see what a
/// panic in each worker does (issue #360). A release build never reads the
/// variable.
#[cfg(debug_assertions)]
#[allow(clippy::panic, reason = "the test-only switch exists to panic")]
pub(super) fn panic_in_thread_for_test() {
    let thread = std::thread::current();
    if let Some(name) = thread.name()
        && crate::text::test_setting::var("LANGSPAN_TEST_PANIC_IN_THREAD").as_deref() == Ok(name)
    {
        panic!("LANGSPAN_TEST_PANIC_IN_THREAD named thread {name}");
    }
}
#[cfg(not(debug_assertions))]
pub(super) fn panic_in_thread_for_test() {}

#[cfg(unix)]
pub(super) fn start_line_worker(
    sender: mpsc::SyncSender<Job>,
    directory: PathBuf,
) -> std::io::Result<()> {
    const EVERY: Duration = Duration::from_millis(500);
    let mut keeper = crate::checks::landing::Keeper::new(directory);
    let state = move || {
        let read = |command| {
            ask(&sender, "read".into(), command)
                .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
        };
        let needed = ["activity", "session_liveness"];
        Some(crate::ipc::client::status_with(read, &needed).ok()?.0)
    };
    let work = move || {
        panic_in_thread_for_test();
        loop {
            keeper.look();
            keeper.clear(&state);
            crate::process::bounded::wait_for_deadline(Instant::now() + EVERY);
        }
    };
    let thread = std::thread::Builder::new().name("langspan-line".into());
    thread.spawn(work).map(drop)
}

pub(super) fn start_host_worker(
    sender: mpsc::SyncSender<Job>,
    directory: PathBuf,
    generation: u64,
    every: Duration,
) -> std::io::Result<()> {
    let thread = std::thread::Builder::new().name("langspan-hosts".into());
    let work = move || host_worker(sender, directory, generation, every);
    thread.spawn(work).map(drop)
}

/// Check the agent hosts in the daemon's home at start and every
/// `every` after (roadmap A7). Reads directory entries and LangSpan's
/// own entries in host files, never writes them; what it finds reaches
/// the state owner as one request naming the uncovered hosts.
fn host_worker(
    sender: mpsc::SyncSender<Job>,
    directory: PathBuf,
    generation: u64,
    every: Duration,
) {
    panic_in_thread_for_test();
    let home = match crate::install::user_install::detect::UserHome::new(None) {
        Ok(home) => home,
        Err(error) => {
            log_json(
                &serde_json::json!({"level":"warn","event":"host_check_unavailable","detail":error.to_string()}),
            );
            return;
        }
    };
    let mut last_failure: Option<String> = None;
    loop {
        let known = known_hosts(|command| {
            ask(&sender, "read".into(), command)
                .ok_or_else(|| crate::ipc::client::ClientError::Unavailable("no answer".into()))
        });
        let failure = match known {
            None => Some("the state owner did not answer".to_owned()),
            Some((roots, held)) => {
                let reports = crate::install::user_install::detect::report(&home, &directory);
                let observation = crate::install::user_install::detect::observe(
                    &reports, &roots, &directory, &held,
                );
                let answer = match ask(
                    &sender,
                    super::internal_request_id("hosts", generation, now_ms()),
                    Command::ObserveHosts {
                        not_installed: observation.not_installed,
                    },
                ) {
                    Some(Outcome::HostsObserved { .. }) => None,
                    Some(Outcome::Error { code, message }) => Some(format!("{code}: {message}")),
                    _ => Some("the state owner did not answer".to_owned()),
                };
                let mut problems = observation.errors;
                problems.extend(answer);
                (!problems.is_empty()).then(|| problems.join("; "))
            }
        };
        if failure != last_failure {
            if let Some(detail) = &failure {
                log_json(
                    &serde_json::json!({"level":"warn","event":"host_check_failed","detail":detail}),
                );
            }
            last_failure = failure;
        }
        crate::process::bounded::wait_for_deadline(Instant::now() + every);
    }
}

fn known_hosts(
    read: impl FnMut(Command) -> Result<Outcome, crate::ipc::client::ClientError>,
) -> Option<(Vec<PathBuf>, Vec<String>)> {
    let (state, _) = crate::ipc::client::status_with(read, &["workspaces"]).ok()?;
    Some((
        state
            .workspaces()
            .values()
            .map(|workspace| PathBuf::from(&workspace.root))
            .collect(),
        state.uninstalled_hosts().keys().cloned().collect(),
    ))
}

/// Why a remote pass failed. `class` names the network operation for a
/// failure that waiting can help (an unreachable remote, refused
/// authentication, a deadline); it is `None` for one that the remote
/// answered, which never delays the next pass.
enum RemoteFailure {
    Interrupted,
    Failed {
        class: Option<&'static str>,
        detail: String,
    },
    Locked(crate::git::ref_lock::RefLock),
}

impl From<crate::git::ref_lock::FetchError> for RemoteFailure {
    fn from(error: crate::git::ref_lock::FetchError) -> Self {
        match error {
            crate::git::ref_lock::FetchError::Git(error) => network("fetch")(error.to_string()),
            crate::git::ref_lock::FetchError::Locked(lock) => Self::Locked(lock),
        }
    }
}

/// What the remote worker remembers about one publishing workspace.
#[derive(Default)]
struct Linked {
    seen: std::collections::BTreeSet<String>,
    baselines: crate::git::remote::Baselines,
    last_publish: Option<Instant>,
    /// The failure last logged and the wait it caused.
    failure: Option<(String, Duration)>,
    backoff: crate::git::remote::Backoff,
    epoch: u64,
    refused: Refused,
    retire_refused: Refused,
}

/// A push the host refused for good (HTTP 401/403, refusing, denied,
/// protected): `what` is not pushed again until its own backoff, set
/// straight to the longest wait, is due. A different publication is
/// tried at once. Kept apart from the pass's backoff so that receiving
/// teammates' publications goes on meanwhile.
#[derive(Default)]
struct Refused {
    what: String,
    detail: String,
    backoff: crate::git::remote::Backoff,
}

impl Refused {
    fn held(&self, what: &str) -> Option<String> {
        (self.what == what && !self.backoff.due(Instant::now())).then(|| self.detail.clone())
    }
    fn hold(what: &str, class: &'static str, detail: &str) -> Self {
        let mut backoff = crate::git::remote::Backoff::default();
        backoff.refused(class, Instant::now());
        Self {
            what: what.to_owned(),
            detail: detail.to_owned(),
            backoff,
        }
    }
}

fn network(class: &'static str) -> impl FnOnce(String) -> RemoteFailure {
    move |detail| RemoteFailure::Failed {
        class: Some(class),
        detail,
    }
}

impl From<String> for RemoteFailure {
    fn from(detail: String) -> Self {
        Self::Failed {
            class: None,
            detail,
        }
    }
}

fn apply_received(
    received: crate::git::remote::Received,
    link: &langspan_core::RemoteLink,
    seen: &mut std::collections::BTreeSet<String>,
    generation: &str,
    mut submit: impl FnMut(String, Command) -> Option<Outcome>,
) -> Result<Vec<String>, RemoteFailure> {
    let id = |kind, subject: &str| {
        super::coordinator_wire_id(kind, &[&link.workspace_id, subject, generation])
    };
    let mut submit_in_pass = |request_id, command| match submit(request_id, command) {
        Some(Outcome::Error { code, .. })
            if code == langspan_core::ErrorCode::RemoteNotEnabled.as_str() =>
        {
            Err(RemoteFailure::Interrupted)
        }
        outcome => Ok(outcome),
    };
    let mut rejected = Vec::new();
    for publication in received.publications {
        let request_id = id("remote-observe", &publication.participant);
        if let Some(Outcome::Error { code, message }) = submit_in_pass(
            request_id,
            Command::ObserveRemote {
                workspace_id: link.workspace_id.clone(),
                publication,
            },
        )? {
            rejected.push(format!("{code}: {message}"));
        }
    }
    if received.complete {
        for participant in seen
            .iter()
            .filter(|participant| !received.present.contains(participant))
        {
            submit_in_pass(
                id("remote-forget", participant),
                Command::ForgetRemote {
                    workspace_id: link.workspace_id.clone(),
                    participant: participant.clone(),
                },
            )?;
        }
        *seen = received
            .present
            .into_iter()
            .filter(|participant| participant != &link.participant)
            .collect();
    }
    Ok(rejected)
}

/// One pass for one publishing workspace: receive, then publish if due.
fn remote_pass(
    sender: &mpsc::SyncSender<Job>,
    directory: &Path,
    generation: u64,
    root: &Path,
    link: &langspan_core::RemoteLink,
    linked: &mut Linked,
) -> Result<(), RemoteFailure> {
    let Linked {
        seen,
        baselines,
        last_publish,
        refused,
        retire_refused,
        epoch,
        ..
    } = linked;
    let pass = (link.workspace_id.as_str(), *epoch);
    let generation = generation.to_string();
    let deadline = Instant::now() + REMOTE_DEADLINE;
    baselines
        .follow_remote_url(root, link, deadline)
        .map_err(network("fetch"))?;
    let received = crate::git::remote::fetch_for_pass(root, link, baselines, deadline)?;
    let rejected = apply_received(received, link, seen, &generation, |id, command| {
        ask_in_pass(sender, pass, id, command)
    })?;
    let retire = match retire_refused.held("retire") {
        Some(detail) => Some(detail),
        None => match crate::git::remote::retire_other(root, link, deadline) {
            Ok(()) => {
                *retire_refused = Refused::default();
                None
            }
            Err(refusal) => {
                if refusal.permanent {
                    *retire_refused = Refused::hold("retire", "retire", &refusal.detail);
                }
                Some(refusal.detail)
            }
        },
    };
    let rejections = |rejected: &[String]| match rejected.first() {
        _ if retire.is_some() => Err(retire.clone().unwrap_or_default()),
        None => Ok(()),
        Some(first) => Err(format!(
            "{} publication(s) from teammates were rejected: {first}",
            rejected.len()
        )),
    };
    let Some(Outcome::RemoteOutbox {
        publication,
        signature,
        changed,
    }) = ask(
        sender,
        "read".into(),
        Command::RemoteOutbox {
            workspace_id: link.workspace_id.clone(),
        },
    )
    else {
        return Err(String::from("the daemon did not return this workspace's outbox").into());
    };
    let heartbeat = (!publication.work.is_empty() || !publication.messages.is_empty())
        && last_publish.is_none_or(|at| at.elapsed() >= REMOTE_HEARTBEAT);
    if !changed && !heartbeat {
        return rejections(&rejected).map_err(RemoteFailure::from);
    }
    let refusal_key = format!(
        "{}\n{}\n{signature}",
        link.remote,
        crate::git::remote::peer_ref(link)
    );
    if let Some(detail) = refused.held(&refusal_key) {
        return Err(detail.into());
    }
    let payload = match crate::git::remote::publish(root, directory, link, &publication, deadline) {
        Ok(payload) => payload,
        Err(refusal) if refusal.permanent => {
            *refused = Refused::hold(&refusal_key, "publish", &refusal.detail);
            return Err(refusal.detail.into());
        }
        Err(refusal) => return Err(network("publish")(refusal.detail)),
    };
    *refused = Refused::default();
    let published_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    *last_publish = Some(Instant::now());
    match ask(
        sender,
        super::coordinator_wire_id(
            "remote-published",
            &[
                &link.workspace_id,
                &publication.sequence.to_string(),
                &generation,
            ],
        ),
        Command::RemotePublished {
            workspace_id: link.workspace_id.clone(),
            sequence: publication.sequence,
            signature,
            payload,
            published_at_ms,
            as_branch: Some(link.publish_as_branch),
        },
    ) {
        Some(Outcome::Error { code, message }) => Err(format!("{code}: {message}").into()),
        Some(_) => rejections(&rejected).map_err(RemoteFailure::from),
        None => Err(String::from("publication was pushed but could not be recorded").into()),
    }
}

/// Remove a disabled workspace's ref. Repeated every pass, across
/// restarts, until the remote confirms it is gone. Where the host refuses
/// the deletion, the ref is replaced once with a final "withdrawn"
/// publication, so teammates stop showing this machine's work, and the
/// owner is told the ref is still there.
fn remote_withdraw(
    sender: &mpsc::SyncSender<Job>,
    directory: &Path,
    generation: u64,
    root: &Path,
    link: &langspan_core::RemoteLink,
    refused: &mut Refused,
) -> Result<(), RemoteFailure> {
    const WHAT: &str = "withdraw";
    if let Some(detail) = refused.held(WHAT) {
        return Err(detail.into());
    }
    let deadline = Instant::now() + REMOTE_DEADLINE;
    crate::git::remote::fetch_for_pass(root, link, &mut Default::default(), deadline)?;
    let crate::git::remote::Withdrawal::Refused {
        remote_ref,
        said,
        mut told,
    } = crate::git::remote::withdraw(root, link, deadline).map_err(network("withdraw"))?
    else {
        ask(
            sender,
            super::coordinator_wire_id(
                "remote-withdrawn",
                &[
                    &link.workspace_id,
                    &link.sequence.to_string(),
                    &generation.to_string(),
                ],
            ),
            Command::RemoteWithdrawn {
                workspace_id: link.workspace_id.clone(),
            },
        );
        *refused = Refused::default();
        return Ok(());
    };
    let mut detail = None;
    if !told {
        let (publication, target) = crate::git::remote::withdrawal(link, &remote_ref);
        match crate::git::remote::publish(root, directory, &target, &publication, deadline) {
            Ok(payload) => {
                told = true;
                let published_at_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
                if let Some(Outcome::Error { code, message }) = ask(
                    sender,
                    super::coordinator_wire_id(
                        "remote-published",
                        &[
                            &link.workspace_id,
                            &publication.sequence.to_string(),
                            &generation.to_string(),
                        ],
                    ),
                    Command::RemotePublished {
                        workspace_id: link.workspace_id.clone(),
                        sequence: publication.sequence,
                        signature: "withdrawn".into(),
                        payload,
                        published_at_ms,
                        as_branch: None,
                    },
                ) {
                    detail = Some(format!(
                        "the final withdrawn publication was pushed but could not be recorded: {code}: {message}"
                    ));
                }
            }
            Err(refusal) => {
                detail = Some(format!(
                    "the final withdrawn publication was refused too: {}",
                    refusal.detail
                ))
            }
        }
    }
    let mut message = crate::git::remote::refused_withdrawal(link, &remote_ref, &said, told);
    if let Some(detail) = detail {
        message.push_str(&format!(" ({detail})"));
    }
    if !crate::git::remote::permanent(&said) {
        return Err(network("withdraw")(message));
    }
    if told {
        *refused = Refused::hold(WHAT, "withdraw", &message);
    }
    Err(message.into())
}

#[derive(Clone, Default)]
pub(super) struct LinkEpochs(
    std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, u64>>>,
);

impl LinkEpochs {
    fn all(&self) -> std::collections::BTreeMap<String, u64> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(super) fn of(&self, workspace_id: &str) -> u64 {
        self.all().get(workspace_id).copied().unwrap_or(0)
    }

    pub(super) fn turned_on(&self, workspace_id: &str) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(workspace_id.to_owned())
            .or_default() += 1;
    }
}

fn attempt_due(backoff: &crate::git::remote::Backoff) -> bool {
    #[cfg(debug_assertions)]
    if let Some(file) =
        crate::text::test_setting::var_os("LANGSPAN_TEST_BACK_OFF_ONLY_WHILE_THIS_FILE_EXISTS")
    {
        return !Path::new(&file).exists();
    }
    backoff.due(Instant::now())
}

fn follow_link(entry: &mut Linked, link: &langspan_core::RemoteLink, epoch: u64) {
    if !link.enabled || entry.epoch != epoch {
        entry.baselines = Default::default();
        entry.epoch = epoch;
    }
}

/// Network work never runs on the state owner's thread. A failure here
/// leaves local coordination exactly as it was.
pub(super) fn remote_worker(
    sender: mpsc::SyncSender<Job>,
    directory: PathBuf,
    generation: u64,
    pass: Duration,
    epochs: LinkEpochs,
) {
    panic_in_thread_for_test();
    let mut linked = std::collections::BTreeMap::<String, Linked>::new();
    loop {
        crate::process::bounded::wait_for_deadline(Instant::now() + pass);
        let Some((state, turned_on)) = links_to_pass(&sender, &epochs) else {
            continue;
        };
        linked.retain(|workspace_id, _| state.remote_links().contains_key(workspace_id));
        for (workspace_id, link) in state.remote_links() {
            let Some(workspace) = state.workspaces().get(workspace_id) else {
                continue;
            };
            let root = Path::new(&workspace.root);
            let entry = linked.entry(workspace_id.clone()).or_default();
            follow_link(
                entry,
                link,
                turned_on.get(workspace_id).copied().unwrap_or(0),
            );
            if !attempt_due(&entry.backoff) {
                continue;
            }
            let result = if link.enabled {
                remote_pass(&sender, &directory, generation, root, link, entry)
            } else if link.withdrawn {
                continue;
            } else {
                entry.seen.clear();
                entry.last_publish = None;
                remote_withdraw(
                    &sender,
                    &directory,
                    generation,
                    root,
                    link,
                    &mut entry.refused,
                )
            };
            record_result(entry, workspace_id, result);
        }
    }
}

fn links_to_pass(
    sender: &mpsc::SyncSender<Job>,
    epochs: &LinkEpochs,
) -> Option<(
    langspan_core::State,
    std::collections::BTreeMap<String, u64>,
)> {
    let Some(Outcome::Status { state, .. }) = ask(sender, "read".into(), Command::Status) else {
        return None;
    };
    Some((state, epochs.all()))
}

fn record_result(entry: &mut Linked, workspace_id: &str, result: Result<(), RemoteFailure>) {
    let failure = match result {
        Err(RemoteFailure::Interrupted) => return,
        Ok(()) => {
            entry.backoff.succeeded();
            None
        }
        Err(RemoteFailure::Locked(lock)) => {
            entry.backoff.succeeded();
            let detail = lock.detail();
            let failure = Some((detail.clone(), Duration::ZERO));
            if entry.failure != failure {
                log_json(
                    &serde_json::json!({"level":"warn","event":"remote_ref_locked","workspace_id":workspace_id,"detail":detail,"lock_path":lock.path,"age_seconds":lock.age.as_secs(),"retry_in_ms":0}),
                );
            }
            entry.failure = failure;
            return;
        }
        Err(RemoteFailure::Failed { class, detail }) => {
            let wait = match class {
                Some(class) => entry.backoff.failed(class, Instant::now()),
                None => {
                    entry.backoff.succeeded();
                    Duration::ZERO
                }
            };
            Some((detail, wait))
        }
    };
    match (&failure, &entry.failure) {
        (None, Some(_)) => {
            log_json(
                &serde_json::json!({"level":"info","event":"remote_recovered","workspace_id":workspace_id}),
            );
        }
        (Some((detail, wait)), previous) if previous.as_ref() != failure.as_ref() => {
            log_json(
                &serde_json::json!({"level":"warn","event":"remote_unavailable","workspace_id":workspace_id,"detail":detail,"retry_in_ms":wait.as_millis() as u64}),
            );
        }
        _ => {}
    }
    entry.failure = failure;
}

#[cfg(test)]
mod tests {
    use crate::text::log_line::write_json_line;
    use langspan_core::RemoteLink;

    struct WriteRecorder(Vec<Vec<u8>>);

    impl std::io::Write for WriteRecorder {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.push(buf.to_vec());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_host_check_sees_workspaces_the_status_view_left_out() {
        use langspan_core::{Command, Outcome, State, StatusRecord, StatusSummary, Workspace};
        let workspace = Workspace {
            workspace_id: "docs-freeze".into(),
            root: "/w/docs-freeze".into(),
            verified_overlaps: Vec::new(),
        };
        let (roots, _) = super::known_hosts(|command| {
            Ok(match command {
                Command::Status => Outcome::Status {
                    state: State::default(),
                    summary: Some(StatusSummary {
                        omitted: vec!["workspaces".into()],
                        ..Default::default()
                    }),
                },
                _ => Outcome::StatusRecords {
                    records: vec![StatusRecord::Workspace {
                        key: "docs-freeze".into(),
                        workspace: workspace.clone(),
                    }],
                    next: None,
                },
            })
        })
        .unwrap();
        assert_eq!(roots, vec![std::path::PathBuf::from("/w/docs-freeze")]);
    }

    fn enabled_link() -> RemoteLink {
        RemoteLink {
            workspace_id: "app".into(),
            remote: "origin".into(),
            participant: "4cd15d75f6dde20779806d27d9775866".into(),
            name: "Bob".into(),
            share_task: false,
            sequence: 3,
            signature: "sig".into(),
            enabled: true,
            withdrawn: false,
            publish_as_branch: false,
            share_messages: false,
        }
    }

    #[test]
    fn a_refused_forget_stops_before_retirement_and_publication() {
        let mut seen = std::collections::BTreeSet::from([String::from("alice")]);
        let received = crate::git::remote::Received {
            publications: Vec::new(),
            present: Vec::new(),
            complete: true,
        };
        let mut forgets = 0;
        let result = super::apply_received(
            received,
            &enabled_link(),
            &mut seen,
            "1",
            |_, command| {
                assert!(
                    matches!(command, langspan_core::Command::ForgetRemote { workspace_id, participant } if workspace_id == "app" && participant == "alice")
                );
                forgets += 1;
                Some(langspan_core::Outcome::Error {
                    code: "remote_not_enabled".into(),
                    message: "link changed".into(),
                })
            },
        );
        assert_eq!(forgets, 1);
        assert!(
            matches!(result, Err(super::RemoteFailure::Interrupted)),
            "continued past the receive step"
        );
        assert_eq!(
            seen,
            std::collections::BTreeSet::from([String::from("alice")])
        );
    }

    #[test]
    fn an_interrupted_pass_preserves_the_previous_failure_and_backoff_silently() {
        let mut entry = super::Linked::default();
        let now = super::Instant::now();
        let wait = entry.backoff.failed("publish", now);
        let previous = Some(("previous publish failed".into(), wait));
        entry.failure = previous.clone();
        super::record_result(&mut entry, "app", Err(super::RemoteFailure::Interrupted));
        let logged = crate::text::log_line::logged();
        assert!(logged.is_empty(), "{logged:?}");
        assert_eq!(entry.failure, previous);
        assert!(entry.backoff.failed("publish", now) > super::Duration::ZERO);
    }

    #[test]
    fn a_disable_and_enable_between_two_passes_still_starts_a_fresh_baseline() {
        let link = enabled_link();
        let epochs = super::LinkEpochs::default();
        epochs.turned_on("app");
        let mut entry = super::Linked::default();
        super::follow_link(&mut entry, &link, epochs.of("app"));
        entry.baselines = crate::git::remote::Baselines::read_for_test("alice", 2);
        super::follow_link(&mut entry, &link, epochs.of("app"));
        assert!(
            !entry.baselines.is_empty(),
            "an unchanged link keeps what it read"
        );
        epochs.turned_on("app");
        super::follow_link(&mut entry, &link, epochs.of("app"));
        assert!(
            entry.baselines.is_empty(),
            "the link was turned off and on again between two passes, so Alice's old sequence must not count as a baseline"
        );
    }

    #[test]
    fn a_link_turned_on_while_the_pass_reads_status_is_passed_under_its_new_epoch() {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<super::Job>(1);
        let epochs = super::LinkEpochs::default();
        let owner_epochs = epochs.clone();
        let owner = std::thread::spawn(move || {
            let job = receiver.recv().unwrap();
            owner_epochs.turned_on("app");
            let _ = job.reply.send(langspan_core::Response {
                version: langspan_core::PROTOCOL_VERSION,
                request_id: job.request.request_id.clone(),
                replayed: false,
                generation: 1,
                lease_valid: None,
                outcome: langspan_core::Outcome::Status {
                    state: langspan_core::State::default(),
                    summary: None,
                },
            });
        });
        let (_, turned_on) = super::links_to_pass(&sender, &epochs).unwrap();
        owner.join().unwrap();
        assert_eq!(
            turned_on.get("app"),
            Some(&1),
            "the status shows the enable, so its pass must run under that enable's epoch; under the older one the next pass drops the baselines this pass reads"
        );
    }

    #[test]
    fn write_json_line_emits_a_refused_withdrawal_in_one_write() {
        let participant = "4cd15d75f6dde20779806d27d9775866";
        let remote_ref = format!("refs/heads/langspan/peers/{participant}");
        let link = RemoteLink {
            workspace_id: "app".into(),
            remote: "origin".into(),
            participant: participant.into(),
            name: "Alice".into(),
            share_task: false,
            sequence: 2,
            signature: "sig".into(),
            enabled: false,
            withdrawn: false,
            publish_as_branch: true,
            share_messages: false,
        };
        let detail = crate::git::remote::refused_withdrawal(
            &link,
            &remote_ref,
            &format!("remote: error: refusing to delete {remote_ref}"),
            true,
        );
        let entry = serde_json::json!({
            "level": "warn",
            "event": "remote_unavailable",
            "workspace_id": "app",
            "detail": detail,
            "retry_in_ms": 0,
        });
        let mut recorder = WriteRecorder(Vec::new());
        write_json_line(&mut recorder, &entry).unwrap();
        assert_eq!(recorder.0.len(), 1);
        assert!(recorder.0[0].ends_with(b"\n"));
        let parsed: serde_json::Value = serde_json::from_slice(&recorder.0[0]).unwrap();
        let parsed_detail = parsed["detail"].as_str().unwrap();
        assert!(parsed_detail.contains(&format!("refused to delete {remote_ref}")));
        assert!(parsed_detail.contains("still on the remote"));
        assert!(parsed_detail.contains(&format!("git push origin --delete {remote_ref}")));
    }
}
