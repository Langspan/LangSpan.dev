//! The source index's single writer, and the exports and imports the state
//! owner hands it.

use super::Registration;
use super::unix::{Job, ask_as, error, now_ms, relayed, unsupported_version};
use crate::protocol::{self, PROTOCOL_VERSION, Response};
use langspan_core::{Command, ErrorCode, Outcome, State, validate_request_id};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub(super) struct GraphFacts {
    path: std::path::PathBuf,
    reader: std::cell::RefCell<Option<crate::graph::Index>>,
    logged: std::cell::Cell<Option<Instant>>,
}

impl GraphFacts {
    pub(super) fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            reader: std::cell::RefCell::default(),
            logged: std::cell::Cell::default(),
        }
    }

    fn ask(
        &self,
        deadline: Instant,
        question: impl Fn(&crate::graph::Index) -> Result<bool, crate::graph::Failure>,
    ) -> Option<bool> {
        let mut reader = self.reader.borrow_mut();
        let mut detail = String::from("the time for this admission's questions is over");
        for _ in 0..2 {
            if Instant::now() >= deadline {
                break;
            }
            let answer = match reader.take() {
                Some(index) => Ok(index),
                None => crate::graph::Index::open_reader(&self.path),
            }
            .and_then(|index| question(&index).map(|found| (index, found)));
            match answer {
                Ok((index, found)) => {
                    *reader = Some(index);
                    return Some(found);
                }
                Err(error) => detail = error.to_string(),
            }
        }
        if self
            .logged
            .get()
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            self.logged.set(Some(Instant::now()));
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"warn","event":"semantic_question_failed","detail":detail}),
            );
        }
        None
    }
}

impl crate::store::SemanticFacts for GraphFacts {
    fn built(&self, of: &Registration, deadline: Instant) -> Option<bool> {
        self.ask(deadline, |index| index.built_for(of))
    }

    fn public_symbol(
        &self,
        of: &Registration,
        (path, name): (&str, &str),
        base: Option<&str>,
        deadline: Instant,
    ) -> Option<bool> {
        self.ask(deadline, |index| index.public_symbol(of, path, name, base))
    }

    fn direct_use(
        &self,
        of: &Registration,
        (module, name): (&str, &str),
        path: &str,
        deadline: Instant,
    ) -> Option<bool> {
        self.ask(deadline, |index| {
            index.direct_use(of, module, name, path, deadline)
        })
    }
}

pub(super) struct IndexJob {
    /// The registration the scan was of. A root or registration revision
    /// other than the one last indexed starts the index again.
    pub(super) of: Registration,
    /// Its unobserved paths are kept in the index as they were, never
    /// treated as removed.
    pub(super) scan: crate::graph::ScanView,
    /// Every workspace registered when the scan was handed over. The index
    /// forgets the others (`Index::retain`).
    pub(super) live: Vec<String>,
}

pub(super) struct PruneResult {
    pub(super) forget: Vec<String>,
    pub(super) succeeded: bool,
}

pub(super) struct PruneJob {
    pub(super) live: Vec<String>,
    pub(super) forget: Vec<String>,
    pub(super) reply: Option<mpsc::SyncSender<PruneResult>>,
}

pub(super) enum IndexWork {
    Update(IndexJob),
    Prune(PruneJob),
}

const RETAIN_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// An export or import of the source index (roadmap D5), handed by
/// the state owner to the indexer, which writes the index alone and
/// replies itself.
pub(super) struct Transfer {
    of: Registration,
    request_id: String,
    generation: u64,
    command: Command,
    reply: oneshot::Sender<Response>,
}

/// How long a connection waits for an export or import, and how long
/// the indexer may spend on one. An import of the largest file reads up
/// to 256 MiB and every listed source file.
pub(super) const TRANSFER_WAIT: Duration = Duration::from_secs(120);
const TRANSFER_BUDGET: Duration = Duration::from_secs(100);

pub(super) fn is_transfer(command: &Command) -> bool {
    matches!(
        command,
        Command::GraphExport { .. } | Command::GraphImport { .. }
    )
}

/// For tests only: `LANGSPAN_TEST_INDEX_FILES_PER_PASS` sets how many
/// files the indexer parses per pass (default `FILES_PER_PASS`), so a
/// test can show what an import loads without a parse. Not a setting:
/// it is undocumented for users.
fn files_per_pass() -> usize {
    crate::text::test_setting::var("LANGSPAN_TEST_INDEX_FILES_PER_PASS")
        .ok()
        .and_then(|text| text.parse::<usize>().ok())
        .map_or(crate::graph::FILES_PER_PASS, |files| {
            files.min(crate::graph::FILES_PER_PASS)
        })
}

/// Check a transfer request and hand it to the indexer; anything that
/// fails is answered here.
pub(super) fn forward_transfer(state: &State, transfers: &mpsc::SyncSender<Transfer>, job: Job) {
    let version = job.request.version;
    let request_id = job.request.request_id;
    let command = job.request.command;
    let refuse = |code: ErrorCode, message: String| {
        error(request_id.clone(), state.generation(), code, message)
    };
    let (Command::GraphExport { workspace_id, path }
    | Command::GraphImport {
        workspace_id, path, ..
    }) = &command
    else {
        return;
    };
    let refused = if !protocol::answers(version) {
        Some(refuse(ErrorCode::UnsupportedVersion, unsupported_version()))
    } else if let Err(e) = validate_request_id(&request_id) {
        Some(relayed(
            request_id.clone(),
            state.generation(),
            e.code,
            e.message,
        ))
    } else if !Path::new(path).is_absolute() || path.len() > 4096 || path.contains('\0') {
        Some(refuse(
            ErrorCode::InvalidPath,
            "the file must be named by an absolute path of at most 4096 bytes".into(),
        ))
    } else {
        None
    };
    if let Some(refused) = refused {
        let _ = job.reply.send(refused);
        return;
    }
    let Some(of) = Registration::of(state, workspace_id) else {
        let _ = job.reply.send(refuse(
            ErrorCode::UnknownWorkspace,
            format!("workspace {workspace_id} is not registered; run `langspan workspace list`"),
        ));
        return;
    };
    let transfer = Transfer {
        of,
        request_id: request_id.clone(),
        generation: state.generation(),
        command,
        reply: job.reply,
    };
    if let Err(error) = transfers.try_send(transfer) {
        let (message, transfer) = match error {
            mpsc::TrySendError::Full(transfer) => (
                "the indexer is handling another export or import; try again when it finishes",
                transfer,
            ),
            mpsc::TrySendError::Disconnected(transfer) => (
                "the index is not available; see the daemon's index_unavailable log line",
                transfer,
            ),
        };
        let _ = transfer
            .reply
            .send(refuse(ErrorCode::IndexUnavailable, message.into()));
    }
}

type Scans = std::collections::HashMap<String, (Registration, crate::graph::ScanView)>;

/// Run one transfer on the indexer thread and build its reply.
fn transfer(
    index: &mut crate::graph::Index,
    scans: &Scans,
    transfer: &Transfer,
) -> Result<Outcome, (ErrorCode, String)> {
    let deadline = Instant::now() + TRANSFER_BUDGET;
    let of = &transfer.of;
    match &transfer.command {
        Command::GraphExport { path, .. } => {
            let path = Path::new(path);
            let file = crate::fs::local::new_private_file(path).map_err(|error| {
                let hint = if error.kind() == io::ErrorKind::AlreadyExists {
                    "; an export never replaces a file: remove it or choose another path"
                } else {
                    ""
                };
                (
                    ErrorCode::IndexExportFailed,
                    format!("cannot create {}: {error}{hint}", path.display()),
                )
            })?;
            let mut out = io::BufWriter::new(file);
            let written = index
                .export(of, &mut out, now_ms(), deadline)
                .and_then(|exported| {
                    use std::io::Write;
                    out.flush()?;
                    out.get_ref().sync_all()?;
                    Ok(exported)
                });
            match written {
                Ok(exported) => Ok(Outcome::GraphExported {
                    workspace_id: of.workspace_id.clone(),
                    files: exported.files,
                    partial_files: exported.partial_files,
                    bytes: exported.bytes,
                }),
                Err(error) => {
                    drop(out);
                    let _ = fs::remove_file(path);
                    Err((ErrorCode::IndexExportFailed, error.to_string()))
                }
            }
        }
        Command::GraphImport { path, apply, .. } => {
            let refused = |message: String| (ErrorCode::IndexImportRefused, message);
            let Some((_, scan)) = scans
                .get(&of.workspace_id)
                .filter(|(scanned, _)| scanned == of)
            else {
                return Err(refused(format!(
                    "workspace {} has no complete scan yet; try again in a few seconds",
                    of.workspace_id
                )));
            };
            // Opened without waiting, so a FIFO with no writer (or a symlink
            // to one) cannot hold the indexer before the type check.
            let file = crate::fs::local::open_no_wait(Path::new(path))
                .map_err(|error| refused(format!("cannot open {path}: {error}")))?;
            let metadata = file
                .metadata()
                .map_err(|error| refused(format!("cannot read {path}: {error}")))?;
            if !metadata.is_file() {
                return Err(refused(format!("{path} is not a regular file")));
            }
            let max = crate::graph::index_file::MAX_FILE_BYTES;
            if metadata.len() > max {
                return Err(refused(format!(
                    "{path} is {} bytes; an import reads at most {} MiB",
                    metadata.len(),
                    max / (1024 * 1024)
                )));
            }
            let mut input = io::BufReader::new(file.take(max));
            let imported = index
                .import(of, scan, &mut input, *apply, now_ms(), deadline)
                .map_err(|error| refused(error.to_string()))?;
            Ok(Outcome::GraphImported {
                workspace_id: of.workspace_id.clone(),
                applied: *apply,
                loaded: imported.loaded,
                different: imported.different,
                kept: imported.kept,
                over_limits: imported.over_limits,
                malformed: imported.malformed,
            })
        }
        _ => Err((ErrorCode::Internal, "not an index transfer".into())),
    }
}

/// A fixture can hold reports after a pass and release them by removing
/// the gate file. Stop the worker if the fixture never releases it.
fn wait_to_report(gate: Option<&Path>) -> bool {
    let Some(gate) = gate else {
        return true;
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while gate.exists() {
        if Instant::now() >= deadline {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"error","event":"index_report_gate_timed_out"}),
            );
            return false;
        }
        crate::process::bounded::wait_for_deadline(Instant::now() + Duration::from_millis(20));
    }
    true
}

pub(super) struct IndexSchemaReady(());

/// The indexer's index, opened with its schema complete. The daemon calls
/// this before its owner thread answers a request, so no request's reader
/// finds the file without its tables or locked while they are created.
pub(super) fn open_index(
    path: &Path,
) -> (Result<crate::graph::Index, OpenFailure>, IndexSchemaReady) {
    #[cfg(unix)]
    if let Some(gate) =
        crate::store::fixture_gate::configured(path, "LANGSPAN_TEST_INDEX_OPEN_GATE", "index-open")
        && let Err(error) = crate::store::fixture_gate::wait(&gate, Duration::from_secs(10))
    {
        return (Err(error.into()), IndexSchemaReady(()));
    }
    (crate::graph::Index::open(path), IndexSchemaReady(()))
}

/// Why the index could not be opened, as the index reports it.
pub(super) type OpenFailure = Box<dyn std::error::Error + Send + Sync>;

fn prune_index(index: &mut crate::graph::Index, scans: &mut Scans, prune: &PruneJob) -> bool {
    if !prune.live.is_empty() {
        scans.retain(|id, _| prune.live.iter().any(|kept| kept == id));
    } else {
        for id in &prune.forget {
            scans.remove(id);
        }
    }
    let result = if !prune.live.is_empty() {
        index.retain(&prune.live)
    } else if !prune.forget.is_empty() {
        index.forget(&prune.forget)
    } else {
        Ok(0)
    };
    match result {
        Ok(_) => true,
        Err(error) => {
            crate::text::log_line::log_json(
                &serde_json::json!({"level":"warn","event":"index_compaction_failed","detail":error.to_string()}),
            );
            false
        }
    }
}

fn run_prune(
    index: &mut crate::graph::Index,
    scans: &mut Scans,
    next_retain: &mut Instant,
    prune: PruneJob,
) {
    let succeeded = prune_index(index, scans, &prune);
    if succeeded && !prune.live.is_empty() {
        *next_retain = Instant::now() + RETAIN_EVERY;
    }
    if let Some(reply) = prune.reply {
        let _ = reply.try_send(PruneResult {
            forget: prune.forget,
            succeeded,
        });
    }
}

fn retain_if_due(
    index: &mut crate::graph::Index,
    scans: &mut Scans,
    next_retain: &mut Instant,
    live: &[String],
) {
    if Instant::now() < *next_retain {
        return;
    }
    let succeeded = prune_index(
        index,
        scans,
        &PruneJob {
            live: live.to_vec(),
            forget: Vec::new(),
            reply: None,
        },
    );
    *next_retain = Instant::now()
        + if succeeded {
            RETAIN_EVERY
        } else {
            Duration::from_secs(60)
        };
}

/// The next job sent, or, when none waits, one a pass left unfinished or
/// deferred: it goes on with the scan in hand, moved out of `scans`.
fn next_work(
    jobs: &mpsc::Receiver<IndexWork>,
    unfinished: &mut std::collections::VecDeque<String>,
    scans: &mut Scans,
) -> Result<IndexWork, mpsc::RecvTimeoutError> {
    let wait = Duration::from_millis(if unfinished.is_empty() { 50 } else { 0 });
    jobs.recv_timeout(wait).or_else(|error| {
        if error == mpsc::RecvTimeoutError::Disconnected {
            return Err(error);
        }
        let (of, scan) = unfinished
            .pop_front()
            .and_then(|id| scans.remove(&id))
            .ok_or(error)?;
        Ok(IndexWork::Update(IndexJob {
            of,
            scan,
            live: Vec::new(),
        }))
    })
}

fn observe_anchors(sender: &mpsc::SyncSender<Job>, of: &Registration, generation: u64) {
    ask_as(
        sender,
        Some(of.clone()),
        super::coordinator_wire_id(
            "anchors",
            &[
                &of.workspace_id,
                &of.revision.to_string(),
                &generation.to_string(),
                &now_ms().to_string(),
            ],
        ),
        Command::ObserveNoteAnchors {
            workspace_id: of.workspace_id.clone(),
        },
    );
}

/// The index's single writer. It only ever reads working trees and its
/// own file; what it learns reaches coordination state as a request to
/// the state owner, like any other client's.
pub(super) fn index_worker(
    jobs: mpsc::Receiver<IndexWork>,
    transfers: mpsc::Receiver<Transfer>,
    sender: mpsc::SyncSender<Job>,
    index: Result<crate::graph::Index, OpenFailure>,
    generation: u64,
) {
    super::remote_worker::panic_in_thread_for_test();
    let mut index = match index {
        Ok(index) => index,
        Err(error) => {
            unavailable(&mut std::io::stderr().lock(), &error.to_string());
            return;
        }
    };
    index.set_files_per_pass(files_per_pass());
    let report_gate = crate::text::test_setting::var_os("LANGSPAN_TEST_INDEX_REPORT_GATE");
    let report_gate = report_gate.as_deref().map(Path::new);
    let mut last_failure: Option<String> = None;
    let mut next_retain = Instant::now();
    let mut unfinished = std::collections::VecDeque::<String>::new();
    let mut scans = Scans::new();
    loop {
        while let Ok(request) = transfers.try_recv() {
            let outcome =
                transfer(&mut index, &scans, &request).unwrap_or_else(|(code, message)| {
                    Outcome::Error {
                        code: code.into(),
                        message,
                    }
                });
            let _ = request.reply.send(Response {
                version: PROTOCOL_VERSION,
                request_id: request.request_id,
                replayed: false,
                generation: request.generation,
                lease_valid: None,
                outcome,
            });
        }
        let work = match next_work(&jobs, &mut unfinished, &mut scans) {
            Ok(work) => work,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let job = match work {
            IndexWork::Prune(prune) => {
                unfinished.clear();
                run_prune(&mut index, &mut scans, &mut next_retain, prune);
                continue;
            }
            IndexWork::Update(job) => job,
        };
        unfinished.retain(|left| *left != job.of.workspace_id);
        if super::unix::retired(&job.of.root) {
            scans
                .entry(job.of.workspace_id.clone())
                .or_insert((job.of, job.scan));
            continue;
        }
        if !job.live.is_empty() {
            retain_if_due(&mut index, &mut scans, &mut next_retain, &job.live);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let of = &job.of;
        let again;
        match index.update(
            &of.workspace_id,
            &of.root,
            of.revision,
            &job.scan,
            now_ms(),
            deadline,
        ) {
            Ok(notices) => {
                again = index.unfinished();
                last_failure = None;
                if !notices.is_empty() && !wait_to_report(report_gate) {
                    return;
                }
                for notice in notices {
                    ask_as(
                        &sender,
                        Some(of.clone()),
                        super::coordinator_wire_id(
                            "interface",
                            &[
                                &of.workspace_id,
                                &of.root.to_string_lossy(),
                                &of.revision.to_string(),
                                &notice.path,
                                &notice.before_digest,
                                &notice.digest,
                                &notice.pass.to_string(),
                                &generation.to_string(),
                            ],
                        ),
                        Command::ObserveInterface {
                            workspace_id: of.workspace_id.clone(),
                            path: notice.path,
                            changes: notice.changes,
                            dependents: notice.dependents,
                        },
                    );
                }
                observe_anchors(&sender, of, generation);
            }
            Err(error) => {
                again = index.deferred();
                let detail = error.to_string();
                if last_failure.as_ref() != Some(&detail) {
                    crate::text::log_line::log_json(
                        &serde_json::json!({"level":"warn","event":"index_update_failed","workspace_id":of.workspace_id,"detail":detail}),
                    );
                    last_failure = Some(detail);
                }
            }
        }
        if again {
            unfinished.push_back(job.of.workspace_id.clone());
        }
        scans.insert(job.of.workspace_id.clone(), (job.of, job.scan));
    }
}

fn unavailable(out: &mut impl std::io::Write, detail: &str) {
    let _ = crate::text::log_line::write_json_line(
        out,
        &serde_json::json!({"level":"error","event":"index_unavailable","detail":detail}),
    );
}

/// `forward_transfer`'s refusals, in process: a channel stands for the
/// indexer, so no daemon, socket or index file is involved.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_unavailable_record_reaches_stderr_in_one_write() {
        let mut out = crate::text::log_line::recorder::WriteRecorder::default();
        let detail =
            "the source index at /state/index.sqlite could not be opened: locked; ".repeat(4);
        unavailable(&mut out, &detail);
        assert_eq!(
            out.single_line(),
            serde_json::json!({"level":"error","event":"index_unavailable","detail":detail})
        );
    }

    fn registered() -> State {
        let mut state = State::default();
        let register = Command::WorkspaceRegister {
            workspace_id: "work".into(),
            root: "/work".into(),
        };
        let decision = langspan_core::decide(&state, &register, "register", 1);
        for event in &decision.events {
            langspan_core::apply(&mut state, event).unwrap();
        }
        state
    }

    fn export(workspace_id: &str, path: &str) -> Command {
        Command::GraphExport {
            workspace_id: workspace_id.into(),
            path: path.into(),
        }
    }

    /// `/NAME`, on Windows with the current drive: a path without one is
    /// not absolute there.
    fn absolute(name: &str) -> String {
        std::path::absolute(format!("/{name}"))
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    /// The reply `forward_transfer` gives a job carrying `command` at
    /// `version`, or None when it handed the job on without one.
    fn answer(
        transfers: &mpsc::SyncSender<Transfer>,
        command: Command,
        version: u16,
    ) -> Option<Outcome> {
        let (jobs, received) = mpsc::sync_channel(1);
        let asker = std::thread::spawn(move || ask_as(&jobs, None, "transfer-1".into(), command));
        let mut job = received.recv().unwrap();
        job.request.version = version;
        forward_transfer(&registered(), transfers, job);
        asker.join().unwrap()
    }

    fn refusal(outcome: Option<Outcome>) -> (String, String) {
        match outcome {
            Some(Outcome::Error { code, message }) => (code, message),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_busy_indexer_refuses_the_transfer() {
        let (transfers, _indexer) = mpsc::sync_channel(0);
        let (code, message) = refusal(answer(
            &transfers,
            export("work", &absolute("out.idx")),
            PROTOCOL_VERSION,
        ));
        assert_eq!(code, "index_unavailable");
        assert!(message.contains("handling another export"), "{message}");
    }

    #[test]
    fn a_stopped_indexer_refuses_the_transfer() {
        let (transfers, indexer) = mpsc::sync_channel(1);
        drop(indexer);
        let (code, message) = refusal(answer(
            &transfers,
            export("work", &absolute("out.idx")),
            PROTOCOL_VERSION,
        ));
        assert_eq!(code, "index_unavailable");
        assert!(message.contains("index is not available"), "{message}");
    }

    #[test]
    fn a_checked_transfer_reaches_the_indexer_unanswered() {
        let (transfers, indexer) = mpsc::sync_channel(1);
        let import = Command::GraphImport {
            workspace_id: "work".into(),
            path: absolute("in.idx"),
            apply: false,
        };
        let asked = std::thread::spawn(move || answer(&transfers, import, PROTOCOL_VERSION));
        let transfer = indexer.recv().unwrap();
        assert_eq!(transfer.of.workspace_id, "work");
        assert_eq!(transfer.request_id, "transfer-1");
        assert!(is_transfer(&transfer.command));
        drop(transfer);
        assert_eq!(asked.join().unwrap(), None);
    }

    #[test]
    fn an_unchecked_transfer_is_refused_with_its_reason() {
        let out = absolute("out.idx");
        let long = absolute("") + &"a".repeat(4096);
        let cases = [
            (export("work", &out), 0, "unsupported_version"),
            (export("work", "out.idx"), PROTOCOL_VERSION, "invalid_path"),
            (export("work", &long), PROTOCOL_VERSION, "invalid_path"),
            (
                export("work", &format!("{out}\0")),
                PROTOCOL_VERSION,
                "invalid_path",
            ),
            (export("other", &out), PROTOCOL_VERSION, "unknown_workspace"),
        ];
        for (command, version, expected) in cases {
            let (transfers, _indexer) = mpsc::sync_channel(1);
            let (code, message) = refusal(answer(&transfers, command, version));
            assert_eq!(code, expected, "{message}");
        }
    }

    #[test]
    fn a_failing_question_is_asked_again_and_then_has_no_answer() {
        use crate::store::SemanticFacts;
        let dir = std::env::temp_dir().join(format!("ls-index-question-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let body = "pub struct Clock;\n";
        fs::write(dir.join("lib.rs"), body).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let scan = crate::graph::ScanView {
            files: std::collections::BTreeMap::from([("lib.rs".to_owned(), digest)]),
            ..crate::graph::ScanView::default()
        };
        let path = dir.join("graph.sqlite3");
        let far = Instant::now() + Duration::from_secs(30);
        let mut index = crate::graph::Index::open(&path).unwrap();
        index.update("w", &dir, 0, &scan, 1, far).unwrap();
        let of = Registration {
            workspace_id: "w".into(),
            root: dir.clone(),
            revision: 0,
        };
        let facts = GraphFacts::new(path.clone());
        let ask = |deadline| facts.public_symbol(&of, ("lib.rs", "Clock"), None, deadline);
        assert_eq!(ask(Instant::now()), None);
        let empty = dir.join("empty.sqlite3");
        rusqlite::Connection::open(&empty)
            .unwrap()
            .execute_batch("CREATE TABLE other (id INTEGER)")
            .unwrap();
        *facts.reader.borrow_mut() = Some(crate::graph::Index::open_reader(&empty).unwrap());
        assert_eq!(ask(far), Some(true));
        let other = rusqlite::Connection::open(&path).unwrap();
        other
            .execute_batch("ALTER TABLE symbols RENAME TO hidden")
            .unwrap();
        assert_eq!(ask(far), None);
        other
            .execute_batch("ALTER TABLE hidden RENAME TO symbols")
            .unwrap();
        assert_eq!(ask(far), Some(true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_job_deferred_by_a_reader_is_done_without_another_scan() {
        let dir = std::env::temp_dir().join(format!("ls-index-deferred-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let body = "pub fn live_fn() -> u32 { 1 }\n";
        fs::write(dir.join("lib.rs"), body).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let scan = crate::graph::ScanView {
            files: std::collections::BTreeMap::from([("lib.rs".to_owned(), digest)]),
            ..crate::graph::ScanView::default()
        };
        let path = dir.join("graph.sqlite3");
        let mut index = crate::graph::Index::open(&path).unwrap();
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM files;")
            .unwrap();
        let far = Instant::now() + Duration::from_secs(30);
        index.update("first", &dir, 0, &scan, 1, far).unwrap();
        assert!(index.deferred(), "the reader holds the log");

        let (jobs, received) = mpsc::sync_channel(0);
        let (_transfers, transfers) = mpsc::sync_channel(1);
        let (sender, asked) = mpsc::sync_channel(64);
        let worker =
            std::thread::spawn(move || index_worker(received, transfers, sender, Ok(index), 1));
        for id in ["second", "third"] {
            let of = Registration {
                workspace_id: id.into(),
                root: dir.clone(),
                revision: 0,
            };
            let scan = scan.clone();
            jobs.send(IndexWork::Update(IndexJob {
                of,
                scan,
                live: Vec::new(),
            }))
            .unwrap();
        }
        reader.execute_batch("COMMIT").unwrap();
        loop {
            let done = asked
                .recv_timeout(Duration::from_secs(30))
                .expect("the deferred job was dropped");
            if matches!(&done.request.command,
                Command::ObserveNoteAnchors { workspace_id } if workspace_id == "second")
            {
                break;
            }
        }
        drop((jobs, asked));
        worker.join().unwrap();
        let index = crate::graph::Index::open_reader(&path).unwrap();
        assert_eq!(index.symbol("second", "live_fn", 10).unwrap().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_index_drops_dead_workspaces_from_sqlite_and_in_memory_scans() {
        let dir = std::env::temp_dir().join(format!("ls-index-prune-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let body = "pub fn live_fn() -> u32 { 1 }\n";
        fs::write(dir.join("src/lib.rs"), body).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let scan = crate::graph::ScanView {
            files: std::collections::BTreeMap::from([("src/lib.rs".to_owned(), digest)]),
            ..crate::graph::ScanView::default()
        };
        let path = dir.join("graph.sqlite3");
        let mut index = crate::graph::Index::open(&path).unwrap();
        let mut scans = std::collections::HashMap::new();
        for id in ["keep", "gone"] {
            let reg = Registration {
                workspace_id: id.into(),
                root: dir.clone(),
                revision: 0,
            };
            index
                .update(
                    id,
                    &dir,
                    0,
                    &scan,
                    1,
                    Instant::now() + Duration::from_secs(30),
                )
                .unwrap();
            scans.insert(id.to_owned(), (reg, scan.clone()));
        }
        prune_index(
            &mut index,
            &mut scans,
            &PruneJob {
                live: vec!["keep".into()],
                forget: vec!["gone".into()],
                reply: None,
            },
        );
        assert!(scans.contains_key("keep"));
        assert!(!scans.contains_key("gone"));
        assert_eq!(index.symbol("keep", "live_fn", 10).unwrap().len(), 1);
        assert!(index.symbol("gone", "live_fn", 10).unwrap().is_empty());

        prune_index(
            &mut index,
            &mut scans,
            &PruneJob {
                live: Vec::new(),
                forget: vec!["keep".into()],
                reply: None,
            },
        );
        assert!(scans.is_empty());
        assert!(index.symbol("keep", "live_fn", 10).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
