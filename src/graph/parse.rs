//! Reading and parsing the files of one pass, several at a time. Parsing is
//! much of the work of indexing and touches no shared state; the caller
//! writes what it gave, in order, on its own thread, while the rest is parsed.

use super::write::{innermost, read_exact_version};
use langspan_graph::{Call, FileGraph, Language, MAX_SOURCE_BYTES};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Instant,
};

/// Files parsed and waiting to be written: enough to keep the threads busy,
/// few enough that a pass stops close to its deadline.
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

/// Parse each of `files`, a path with its scanned digest, and hand each to
/// `write` in that order while later ones are still being parsed. Stops at
/// the first one not begun by `deadline`.
pub(super) fn parse_each<E>(
    root: &Path,
    files: &[(&str, &str)],
    deadline: Instant,
    mut write: impl FnMut(usize, Parsed) -> Result<(), E>,
) -> Result<(), E> {
    let one = |at: usize| {
        let (path, digest) = files.get(at)?;
        (Instant::now() < deadline).then(|| parse(root, path, digest))
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let threads = (cores / 2).clamp(1, MAX_THREADS).min(files.len());
    if threads < 2 {
        for at in 0..files.len() {
            let Some(parsed) = one(at) else { break };
            write(at, parsed)?;
        }
        return Ok(());
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let (sender, parsed) = mpsc::sync_channel(AHEAD);
        for _ in 0..threads {
            let (sender, next, one) = (sender.clone(), &next, &one);
            scope.spawn(move || {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    if at >= files.len() || sender.send((at, one(at))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        let mut early = BTreeMap::new();
        for at in 0..files.len() {
            let found = loop {
                if let Some(found) = early.remove(&at) {
                    break found;
                }
                let Ok((done, found)) = parsed.recv() else {
                    return Ok(());
                };
                early.insert(done, found);
            };
            let Some(found) = found else { break };
            write(at, found)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    /// Files are parsed on several threads, the first and largest finishing
    /// late, yet are handed over in the order given; an error from `write`
    /// ends the pass, and one that has run out of time hands over nothing.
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
