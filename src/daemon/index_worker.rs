//! The source index's single writer.

use super::Registration;
use super::unix::{Job, ask_as, now_ms};
use crate::git::observer::Look;
use langspan_core::{Command, InterfaceChange};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub(super) struct IndexJob {
    /// The registration the scan was of. A root or registration revision
    /// other than the one last indexed starts the index again.
    pub(super) of: Registration,
    /// Its unobserved paths are kept in the index as they were, never
    /// treated as removed.
    pub(super) scan: Arc<Look>,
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
    Unlooked(String),
}

const RETAIN_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const PATIENCE: Duration = Duration::from_secs(2);

/// For tests only: `LANGSPAN_TEST_INDEX_FILES_PER_PASS` sets how many
/// files the indexer parses per pass (default all of them). Not a setting:
/// it is undocumented for users.
fn files_per_pass() -> usize {
    crate::text::test_setting::var("LANGSPAN_TEST_INDEX_FILES_PER_PASS")
        .ok()
        .and_then(|text| text.parse::<usize>().ok())
        .unwrap_or(usize::MAX)
}

type Unfinished = VecDeque<(Registration, Arc<Look>)>;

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

fn prune_index(index: &mut crate::graph::Index, prune: &PruneJob) -> bool {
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

fn run_prune(index: &mut crate::graph::Index, next_retain: &mut Instant, prune: PruneJob) {
    let succeeded = prune_index(index, &prune);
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

fn retain_if_due(index: &mut crate::graph::Index, next_retain: &mut Instant, live: &[String]) {
    if Instant::now() < *next_retain {
        return;
    }
    let succeeded = prune_index(
        index,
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
/// deferred: it goes on with the scan in hand.
fn next_work(
    jobs: &mpsc::Receiver<IndexWork>,
    unfinished: &mut Unfinished,
) -> Result<IndexWork, mpsc::RecvTimeoutError> {
    let wait = Duration::from_millis(if unfinished.is_empty() { 50 } else { 0 });
    jobs.recv_timeout(wait).or_else(|error| {
        if error == mpsc::RecvTimeoutError::Disconnected {
            return Err(error);
        }
        let (of, scan) = unfinished.pop_front().ok_or(error)?;
        Ok(IndexWork::Update(IndexJob {
            of,
            scan,
            live: Vec::new(),
        }))
    })
}

fn observe_anchors(sender: &mpsc::Sender<Job>, of: &Registration, generation: u64) {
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
    sender: mpsc::Sender<Job>,
    index: Result<crate::graph::Index, OpenFailure>,
    generation: u64,
) {
    super::host_worker::panic_in_thread_for_test();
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
    let mut unfinished = Unfinished::new();
    loop {
        let work = match next_work(&jobs, &mut unfinished) {
            Ok(work) => work,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let job = match work {
            IndexWork::Prune(prune) => {
                unfinished.clear();
                run_prune(&mut index, &mut next_retain, prune);
                continue;
            }
            IndexWork::Unlooked(id) => {
                unfinished.retain(|(of, _)| of.workspace_id != id);
                if let Err(error) = index.unlook(&id) {
                    unavailable(&mut std::io::stderr().lock(), &error.to_string());
                }
                continue;
            }
            IndexWork::Update(job) => job,
        };
        unfinished.retain(|(of, _)| of.workspace_id != job.of.workspace_id);
        if super::unix::retired(&job.of.root) {
            continue;
        }
        if !job.live.is_empty() {
            retain_if_due(&mut index, &mut next_retain, &job.live);
        }
        let of = &job.of;
        let time = crate::graph::PassTime::Slice(PATIENCE);
        let again;
        match index.follow(&of.workspace_id, &of.root, of.revision, &job.scan, time) {
            Ok(notices) => {
                again = index.unfinished();
                last_failure = None;
                if !notices.is_empty() && !wait_to_report(report_gate) {
                    return;
                }
                let parts = notices.iter().flat_map(|notice| {
                    let parts = event_pages(&notice.changes);
                    parts
                        .enumerate()
                        .map(move |(part, changes)| (notice, part, changes))
                });
                for (notice, part, changes) in parts {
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
                                &part.to_string(),
                                &generation.to_string(),
                            ],
                        ),
                        Command::ObserveInterface {
                            workspace_id: of.workspace_id.clone(),
                            path: notice.path.clone(),
                            changes: changes.to_vec(),
                            unwatched: notice.unwatched,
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
            unfinished.push_back((job.of, job.scan));
        }
    }
}

/// A file's changes in events of a page; the state puts them together again.
fn event_pages(changes: &[InterfaceChange]) -> impl Iterator<Item = &[InterfaceChange]> {
    const FIRST_AND_REST: usize = 8 * 1024;
    let mut bytes = FIRST_AND_REST;
    changes.chunk_by(move |_, next| {
        let size = serde_json::to_vec(next).map_or(0, |json| json.len() + 1);
        bytes += size;
        let fits = crate::store::event_fits_page(bytes);
        if !fits {
            bytes = FIRST_AND_REST + size;
        }
        fits
    })
}

fn unavailable(out: &mut impl std::io::Write, detail: &str) {
    let _ = crate::text::log_line::write_json_line(
        out,
        &serde_json::json!({"level":"error","event":"index_unavailable","detail":detail}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn repeated_deferrals_do_not_overflow_the_worker_deadline() {
        let dir = std::env::temp_dir().join(format!("ls-index-held-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.sqlite3");
        let mut index = crate::graph::Index::open(&path)
            .unwrap()
            .read_through(|db| {
                db.busy_timeout(Duration::ZERO).unwrap();
                db
            });
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM files;")
            .unwrap();
        let scan = Arc::new(Look::default());
        index
            .follow("first", &dir, 0, &scan, Instant::now() + PATIENCE)
            .unwrap();
        assert!(index.deferred());
        let (jobs, received) = mpsc::sync_channel(0);
        let (sender, _asked) = mpsc::channel();
        let worker = std::thread::spawn(move || index_worker(received, sender, Ok(index), 1));
        for _ in 0..70 {
            let of = Registration {
                workspace_id: "held".into(),
                root: dir.clone(),
                revision: 0,
            };
            jobs.send(IndexWork::Update(IndexJob {
                of,
                scan: scan.clone(),
                live: Vec::new(),
            }))
            .unwrap();
        }
        drop(jobs);
        worker.join().unwrap();
        drop(reader);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pass_that_parsed_until_its_time_was_up_still_compares_with_head() {
        const SLICE: Duration = Duration::from_millis(200);
        let dir = std::env::temp_dir().join(format!("ls-index-compares-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut index = crate::graph::Index::open(&dir.join("graph.sqlite3")).unwrap();
        let mut scan = Look::default();
        for n in 0..64 {
            let path = format!("file{n}.rs");
            let one = |item| format!("pub fn item{n}_{item}(a: u8, b: u8) -> u8 {{ a + b }}\n");
            let text: String = (0..3000).map(one).collect();
            fs::write(dir.join(&path), &text).unwrap();
            let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
            let version = crate::git::observer::FileVersion {
                digest: Some(digest),
                kind: crate::git::observer::FileKind::Regular,
                dirty: true,
                conflicted: false,
            };
            scan.files.insert(&path, version.into());
        }
        let began = Instant::now();
        let time = crate::graph::PassTime::Slice(SLICE);
        index.follow("w", &dir, 0, &Arc::new(scan), time).unwrap();
        assert!(began.elapsed() > SLICE, "parsing left time");
        let db = rusqlite::Connection::open(dir.join("graph.sqlite3")).unwrap();
        let count = "SELECT count(*) FROM inflight_files";
        let compared: i64 = db.query_row(count, [], |row| row.get(0)).unwrap();
        assert!(compared > 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn even_the_shortest_worker_pass_begins_a_batch() {
        let dir = std::env::temp_dir().join(format!("ls-index-short-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut index = crate::graph::Index::open(&dir.join("graph.sqlite3")).unwrap();
        let mut scan = Look::default();
        for n in 0..65 {
            let path = format!("file{n}.rs");
            let text = format!("pub fn item{n}() {{}}");
            fs::write(dir.join(&path), &text).unwrap();
            let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
            let version = crate::git::observer::FileVersion {
                digest: Some(digest),
                kind: crate::git::observer::FileKind::Regular,
                dirty: false,
                conflicted: false,
            };
            scan.files.insert(&path, version.into());
        }
        let scan = Arc::new(scan);
        for n in 0..3 {
            index
                .follow(
                    "w",
                    &dir,
                    0,
                    &scan,
                    crate::graph::PassTime::Slice(Duration::ZERO),
                )
                .unwrap();
            assert_eq!(index.symbol("w", "item0", 10).unwrap().len(), 1);
            assert_eq!(index.unfinished(), n < 2);
        }
        assert_eq!(index.symbol("w", "item64", 10).unwrap().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_change_of_a_file_is_in_an_event_that_fits_a_page() {
        let change = |n: usize| -> InterfaceChange {
            serde_json::from_value(serde_json::json!({
                "name": format!("step{n}"), "kind": "function", "change": "removed",
                "before": "\"".repeat(n % 257), "after": null,
            }))
            .unwrap()
        };
        let changes: Vec<_> = (0..1000).map(change).collect();
        let pages: Vec<_> = event_pages(&changes).collect();
        assert_eq!(pages.concat(), changes);
        assert!((2..40).contains(&pages.len()), "{}", pages.len());
        for page in pages {
            let bytes = serde_json::to_vec(page).unwrap().len();
            assert!(crate::store::event_fits_page(bytes + 4096), "{bytes}");
        }
    }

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

    #[test]
    fn a_job_deferred_by_a_reader_is_done_without_another_scan() {
        let dir = std::env::temp_dir().join(format!("ls-index-deferred-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let body = "pub fn live_fn() -> u32 { 1 }\n";
        fs::write(dir.join("lib.rs"), body).unwrap();
        let digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes()));
        let version = crate::git::observer::FileVersion {
            digest: Some(digest),
            kind: crate::git::observer::FileKind::Regular,
            dirty: false,
            conflicted: false,
        };
        let mut scan = Look::default();
        scan.files.insert("lib.rs", version.into());
        let scan = Arc::new(scan);
        let path = dir.join("graph.sqlite3");
        let mut index = crate::graph::Index::open(&path).unwrap();
        let reader = rusqlite::Connection::open(&path).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM files;")
            .unwrap();
        let far = Instant::now() + Duration::from_secs(30);
        index.follow("first", &dir, 0, &scan, far).unwrap();
        assert!(index.deferred(), "the reader holds the log");

        let (jobs, received) = mpsc::sync_channel(0);
        let (sender, asked) = mpsc::channel();
        let worker = std::thread::spawn(move || index_worker(received, sender, Ok(index), 1));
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
    fn prune_index_drops_dead_workspaces() {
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
        for id in ["keep", "gone"] {
            index
                .update(id, &dir, 0, &scan, Instant::now() + Duration::from_secs(30))
                .unwrap();
        }
        prune_index(
            &mut index,
            &PruneJob {
                live: vec!["keep".into()],
                forget: vec!["gone".into()],
                reply: None,
            },
        );
        assert_eq!(index.symbol("keep", "live_fn", 10).unwrap().len(), 1);
        assert!(index.symbol("gone", "live_fn", 10).unwrap().is_empty());

        prune_index(
            &mut index,
            &PruneJob {
                live: Vec::new(),
                forget: vec!["keep".into()],
                reply: None,
            },
        );
        assert!(index.symbol("keep", "live_fn", 10).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
