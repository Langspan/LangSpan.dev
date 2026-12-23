//! Reading and parsing the files of one pass, several at a time. Parsing is
//! much of the work of indexing and touches no shared state; the caller
//! writes what it gave, in order, on its own thread, while the rest is parsed.

use super::write::{innermost, read_exact_version};
use langspan_graph::{Call, FileGraph, Language, MAX_SOURCE_BYTES};
use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::Path,
    sync::{Mutex, PoisonError, mpsc},
    time::Instant,
};

/// Files begun and not yet written, at most: enough to keep the threads busy,
/// few enough to bound memory and to stop a pass close to its deadline.
const AHEAD: usize = 32;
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
    let Some((mut graph, calls)) = langspan_graph::extract_with_calls(language, &bytes) else {
        return Parsed::Never;
    };
    langspan_graph::digest_blocks(&mut graph, &bytes, hex);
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

/// Parse each of `files`, a path with its scanned digest, and `write` each in
/// that order, up to the first one not begun by `deadline`.
pub(super) fn parse_each<E>(
    root: &Path,
    files: &[(&str, &str)],
    deadline: Instant,
    write: impl FnMut(usize, Parsed) -> Result<(), E>,
) -> Result<(), E> {
    let one = |at: usize| {
        let (path, digest) = files.get(at)?;
        (Instant::now() < deadline).then(|| parse(root, path, digest))
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = (cores / 2).clamp(1, MAX_THREADS).min(files.len());
    in_order(files.len(), threads, one, write)
}

fn in_order<T: Send, E>(
    count: usize,
    threads: usize,
    one: impl Fn(usize) -> Option<T> + Sync,
    mut write: impl FnMut(usize, T) -> Result<(), E>,
) -> Result<(), E> {
    if threads < 2 {
        for at in 0..count {
            let Some(parsed) = one(at) else { break };
            write(at, parsed)?;
        }
        return Ok(());
    }
    let (begin, begun) = mpsc::channel();
    let begun = Mutex::new(begun);
    std::thread::scope(|scope| {
        let begin = begin;
        let (sender, done) = mpsc::channel();
        for _ in 0..threads {
            let (sender, begun, one) = (sender.clone(), &begun, &one);
            scope.spawn(move || {
                loop {
                    let next = begun.lock().unwrap_or_else(PoisonError::into_inner).recv();
                    let Ok(at) = next else { break };
                    let found = catch_unwind(AssertUnwindSafe(|| one(at)));
                    let (found, panicked) = match found {
                        Ok(found) => (found, None),
                        Err(panic) => (None, Some(panic)),
                    };
                    let _ = sender.send((at, found));
                    if let Some(panic) = panicked {
                        resume_unwind(panic);
                    }
                }
            });
        }
        for at in 0..count.min(AHEAD) {
            let _ = begin.send(at);
        }
        let mut early = BTreeMap::new();
        for at in 0..count {
            let found = loop {
                if let Some(found) = early.remove(&at) {
                    break found;
                }
                let Ok((done, found)) = done.recv() else {
                    return Ok(());
                };
                early.insert(done, found);
            };
            let Some(found) = found else { break };
            write(at, found)?;
            if at + AHEAD < count {
                let _ = begin.send(at + AHEAD);
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    #[test]
    fn a_slow_file_holds_back_all_but_a_few_after_it() {
        let begun = AtomicUsize::new(0);
        let one = |at: usize| {
            begun.fetch_add(1, Ordering::SeqCst);
            if at == 0 {
                let far = Instant::now() + Duration::from_secs(30);
                while begun.load(Ordering::SeqCst) < AHEAD && Instant::now() < far {
                    std::thread::yield_now();
                }
                std::thread::sleep(Duration::from_millis(100));
                return Some(begun.load(Ordering::SeqCst));
            }
            Some(at)
        };
        let mut seen = Vec::new();
        let ended = in_order(4 * AHEAD, 4, one, |at, given| {
            seen.push((at, given));
            Ok::<_, ()>(())
        });
        assert_eq!(ended, Ok(()));
        let expected = (0..4 * AHEAD).map(|at| (at, if at == 0 { AHEAD } else { at }));
        assert_eq!(seen, expected.collect::<Vec<_>>());
    }

    #[test]
    fn a_panic_on_a_thread_ends_the_pass() {
        let ended = catch_unwind(|| {
            in_order(
                4 * AHEAD,
                4,
                |at| (at != 1).then_some(at).or_else(|| panic!("on purpose")),
                |_, _| Ok::<_, ()>(()),
            )
        });
        assert!(ended.is_err());
    }

    #[test]
    fn files_are_handed_over_in_order_until_an_error_or_the_deadline() {
        let root = std::env::temp_dir().join(format!("ls-parse-each-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let written: Vec<(String, String)> = (0..3 * AHEAD)
            .map(|n| {
                let path = format!("f{n}.rs");
                let copies = if n == 0 { 4000 } else { 1 };
                let text = format!("pub fn f{n}() {{ g({n}); }}\n").repeat(copies);
                fs::write(root.join(&path), &text).unwrap();
                (path, hex(text.as_bytes()))
            })
            .collect();
        let files: Vec<(&str, &str)> = written
            .iter()
            .map(|(path, digest)| (path.as_str(), digest.as_str()))
            .collect();
        let run = |deadline, stop_at: usize| {
            let mut seen = Vec::new();
            let ended = parse_each(&root, &files, deadline, |at, parsed| {
                let Parsed::File(file) = parsed else {
                    return Err(format!("{at} was not parsed"));
                };
                assert_eq!(file.graph.symbols[0].name, format!("f{at}"));
                assert_eq!(file.calls[0].name, "g");
                seen.push(at);
                if at == stop_at {
                    return Err("stop".to_owned());
                }
                Ok(())
            });
            (seen, ended)
        };
        let far = Instant::now() + Duration::from_secs(60);
        assert_eq!(
            run(far, usize::MAX),
            ((0..files.len()).collect::<Vec<_>>(), Ok(()))
        );
        assert_eq!(run(far, 2), (vec![0, 1, 2], Err("stop".to_owned())));
        assert_eq!(run(Instant::now(), usize::MAX), (Vec::new(), Ok(())));
        let _ = fs::remove_dir_all(&root);
    }
}
