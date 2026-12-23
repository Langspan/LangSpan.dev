//! Reading and parsing the files of one pass, several at a time. Parsing is
//! most of the work of indexing and touches no shared state; the caller
//! writes what it gave, in order, on its own thread.

use super::write::{innermost, read_exact_version};
use langspan_graph::{Call, FileGraph, Language, MAX_SOURCE_BYTES};
use std::{
    path::Path,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

/// Files parsed before their rows are written: enough to keep the threads
/// busy, few enough that a pass stops close to its deadline.
pub(super) const CHUNK: usize = 32;
/// At most half of the machine's cores, and never more than this.
const MAX_THREADS: usize = 8;

/// One file's rows, as its exact scanned version gives them.
pub(super) struct ParsedFile {
    pub(super) language: Language,
    pub(super) graph: FileGraph,
    pub(super) calls: Vec<Call>,
    /// The definition each of `calls` is in.
    pub(super) callers: Vec<Option<String>>,
    /// The digest of each symbol's body.
    pub(super) bodies: Vec<String>,
}

pub(super) enum Parsed {
    File(Box<ParsedFile>),
    /// The file is no longer the scanned version, or could not be read.
    Moved,
    TooLarge,
    /// No grammar reads it, now or later.
    Never,
}

fn hex(bytes: &[u8]) -> String {
    crate::ids::sha256::hex(&crate::ids::sha256::digest(bytes))
}

fn parse(root: &Path, path: &str, digest: &str) -> Parsed {
    let Some(language) = Language::for_path(path) else {
        return Parsed::Never;
    };
    let scanned = crate::git::observer::Limits::default().max_file_bytes;
    let Some(bytes) = read_exact_version(root, path, digest, scanned) else {
        return Parsed::Moved;
    };
    if bytes.len() > MAX_SOURCE_BYTES {
        return Parsed::TooLarge;
    }
    let Ok(mut graph) = langspan_graph::extract(language, &bytes) else {
        return Parsed::Never;
    };
    langspan_graph::digest_blocks(&mut graph, &bytes, hex);
    let calls = langspan_graph::calls(language, &bytes).unwrap_or_default();
    let callers = innermost(&graph.symbols, &calls)
        .into_iter()
        .map(|name| name.map(str::to_owned))
        .collect();
    let bodies = graph
        .symbols
        .iter()
        .map(|symbol| hex(bytes.get(symbol.bytes.clone()).unwrap_or_default()))
        .collect();
    Parsed::File(Box::new(ParsedFile {
        language,
        graph,
        calls,
        callers,
        bodies,
    }))
}

/// Parse each of `files`, a path with its scanned digest, in that order.
/// `None` for one not begun by `deadline`.
pub(super) fn parse_all(
    root: &Path,
    files: &[(&str, &str)],
    deadline: Instant,
) -> Vec<Option<Parsed>> {
    let one = |(path, digest): &(&str, &str)| {
        (Instant::now() < deadline).then(|| parse(root, path, digest))
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = (cores / 2).clamp(1, MAX_THREADS).min(files.len());
    if threads < 2 {
        return files.iter().map(one).collect();
    }
    let next = AtomicUsize::new(0);
    let parsed = Mutex::new(files.iter().map(|_| None).collect::<Vec<_>>());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((at, file)) = {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    files.get(at).map(|file| (at, file))
                } {
                    let result = one(file);
                    if let Some(slot) = parsed
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get_mut(at)
                    {
                        *slot = result;
                    }
                }
            });
        }
    });
    parsed.into_inner().unwrap_or_else(PoisonError::into_inner)
}
