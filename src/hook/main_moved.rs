//! Upstream changes under a session's work (issue #558): at a prompt or a
//! start, when the target branch has commits the session's `HEAD` lacks and
//! they changed, moved or removed code the session edited, the hook says so
//! once per change, before the session merges. Deterministic, from Git and
//! the line journal: the session's files are those it journaled and those
//! the branch's commits since the merge base changed, and its code in them
//! is each symbol whose body differs from the merge base's.
use crate::{fs::local, ids::sha256, ownership::worktree, text::clean};
use langspan_graph::{FileGraph, Language, MAX_SOURCE_BYTES, Symbol, SymbolKind};
use std::{io::Read, path::Path, time::Instant};

/// The branch whose moves are told: the remote's default branch, else a
/// local `main`.
const TARGETS: [&str; 3] = [
    "refs/remotes/origin/HEAD",
    "refs/remotes/origin/main",
    "refs/heads/main",
];
/// Files compared per event, and other changed files searched for a move.
const MAX_FILES: usize = 20;
const MAX_ITEMS: usize = 8;
const NAME_LIMIT: usize = 120;
/// Bytes of Git's answer read, other than a blob.
const GIT_LIMIT: usize = 64 * 1024;
/// Told changes kept, across sessions; the oldest are forgotten first.
const TOLD_KEYS: usize = 1024;
const TOLD_FILE: &str = "main-moved-told";

/// What a hook adds: the section's text and the keys of the changes it names.
#[derive(Debug)]
pub(super) struct Upstream {
    pub(super) text: String,
    keys: Vec<String>,
}

/// One upstream change under the session's work, before it is worded. A
/// change's own digest is part of its key, so a later change is told again.
#[derive(Debug, PartialEq, Eq)]
enum Item {
    /// The whole file moved on the target, to this path; the digest of the
    /// moved file, so a later change there is told too.
    FileMoved(String, String),
    /// Changed where no symbol tells more; the digest of its new version.
    FileChanged(String),
    /// A symbol's body changed; the digest of its new body.
    Changed(String, String),
    /// A symbol moved to another file; that file and the digest of the
    /// symbol's body there.
    MovedTo(String, String, String),
    Removed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeadlineExceeded;

/// Where on the target a symbol moved, by name and kind: the other file it
/// is in, and the digest of its body there.
type MovedTo<'a> =
    dyn Fn(&str, SymbolKind) -> Result<Option<(String, String)>, DeadlineExceeded> + 'a;

/// The section for `session_id` placed after `before`, the reply's section
/// ahead of it, within `room` bytes: the section, the text of both, and the
/// room left after them.
pub(super) fn after(
    before: Option<String>,
    config: &super::Config,
    session_id: &str,
    room: usize,
    looked: Looked,
) -> (Option<Upstream>, Option<String>, usize) {
    let Some(upstream) = section(config, session_id, room.saturating_sub(2), looked) else {
        return (None, before, room);
    };
    let room = room.saturating_sub(upstream.text.len() + 2);
    let text = match before {
        Some(before) => format!("{before}\n\n{}", upstream.text),
        None => upstream.text.clone(),
    };
    (Some(upstream), Some(text), room)
}

pub(super) struct Looked {
    base: std::thread::JoinHandle<Option<Base>>,
    deadline: Instant,
}

type Base = (String, String, String);

pub(super) fn look(config: &super::Config, deadline: Instant) -> Looked {
    let now = Instant::now();
    let deadline = now + deadline.saturating_duration_since(now) / 4;
    let root = config.root.clone();
    let base =
        std::thread::spawn(move || upstream_base(&|args: &[&str]| git(&root, args, deadline)));
    Looked { base, deadline }
}

/// The section for `session_id`, within `room` bytes and a quarter of the
/// time left before `deadline`, or `None` when the target has nothing new
/// under its work or all of it was told before.
fn section(
    config: &super::Config,
    session_id: &str,
    room: usize,
    looked: Looked,
) -> Option<Upstream> {
    section_before_deadline(config, session_id, room, looked)
        .ok()
        .flatten()
}

fn section_before_deadline(
    config: &super::Config,
    session_id: &str,
    room: usize,
    Looked { base, deadline }: Looked,
) -> Result<Option<Upstream>, DeadlineExceeded> {
    let (state_dir, root) = (config.state_dir.as_path(), config.root.as_path());
    let git = |args: &[&str]| git(root, args, deadline);
    let Some((name, tip, base)) = base.join().ok().flatten() else {
        return Ok(None);
    };
    let journaled = worktree::session_paths(state_dir, root, session_id, deadline);
    let committed = git(&[
        "diff",
        "--no-ext-diff",
        "--no-renames",
        "--ignore-submodules=none",
        "--name-only",
        "-z",
        &base,
        "HEAD",
    ]);
    let mut own: Vec<&str> = Vec::new();
    for path in journaled
        .iter()
        .map(String::as_str)
        .chain(committed.as_deref().unwrap_or_default().split('\0'))
    {
        if !path.is_empty() && !own.contains(&path) && own.len() < MAX_FILES {
            own.push(path);
        }
    }
    let diff = [
        "diff",
        "--no-ext-diff",
        "--name-status",
        "-z",
        "-M",
        &base,
        &tip,
    ];
    let Some(diff_out) = git(&diff) else {
        return Ok(None);
    };
    let changes = name_status(&diff_out);
    let blob = |rev: &str, path: &str| -> Result<Option<Vec<u8>>, DeadlineExceeded> {
        if Instant::now() >= deadline {
            return Err(DeadlineExceeded);
        }
        let object = format!("{rev}:{path}");
        let args = ["--no-replace-objects", "cat-file", "blob", &object];
        match crate::git::output(root, &args, deadline, MAX_SOURCE_BYTES) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(_) if Instant::now() >= deadline => Err(DeadlineExceeded),
            Err(_) => Ok(None),
        }
    };
    let moved_to = |from: &str,
                    name: &str,
                    kind: SymbolKind|
     -> Result<Option<(String, String)>, DeadlineExceeded> {
        for to in changes
            .iter()
            .filter_map(|(_, to, _)| to.as_deref())
            .filter(|to| *to != from)
            .take(MAX_FILES)
        {
            let Some(bytes) = blob(&tip, to)? else {
                continue;
            };
            if let Some(moved) = moved_body(to, &bytes, name, kind) {
                return Ok(Some((to.to_owned(), moved)));
            }
        }
        Ok(None)
    };
    let told = read_told(state_dir);
    let mut pending = Vec::new();
    for path in own {
        let Some((old, to, added)) = changes.iter().find(|(old, _, _)| old == path) else {
            continue;
        };
        let items = match to.as_deref() {
            Some(to) if to != old => {
                let moved = blob(&tip, to)?.map(|bytes| digest(&bytes));
                vec![Item::FileMoved(to.to_owned(), moved.unwrap_or_default())]
            }
            to => {
                let before = if *added {
                    Some(Vec::new())
                } else {
                    blob(&base, old)?
                };
                let Some(before) = before else {
                    continue;
                };
                let Some(after) = (match to {
                    None => Some(Vec::new()),
                    Some(_) => blob(&tip, old)?,
                }) else {
                    continue;
                };
                let now = worktree::read_file(root, old).flatten().unwrap_or_default();
                compare(old, &before, &now, &after, &|name, kind| {
                    moved_to(old, name, kind)
                })?
            }
        };
        if !items.is_empty() {
            pending.push((old.as_str(), items));
        }
    }
    if committed.as_deref() != Some("") {
        retain_differences(&mut pending, &git, "HEAD", &tip);
    }
    if !pending.is_empty()
        && let Ok(policy) = crate::git::landing_policy::File::read(root, "HEAD", deadline)
        && let Some(integration) = integration_ref(&git, &policy, &name)
    {
        retain_differences(&mut pending, &git, &integration, &tip);
    }
    let mut found = Vec::new();
    let range = format!("{base}..{tip}");
    for (old, items) in pending {
        let commit = git(&["log", "-1", "--format=%h", &range, "--", old]).unwrap_or_default();
        for item in items {
            let key = digest(format!("{session_id}\0{old}\0{item:?}").as_bytes());
            if !told.contains(&key) && found.len() < MAX_ITEMS {
                found.push((key, words(old, &item, &commit)));
            }
        }
    }
    if Instant::now() >= deadline {
        return Err(DeadlineExceeded);
    }
    Ok(render(&clean(&name, NAME_LIMIT), found, room))
}

fn integration_ref(
    git: &impl Fn(&[&str]) -> Option<String>,
    policy: &crate::git::landing_policy::File,
    target: &str,
) -> Option<String> {
    let branch = format!("{}/{}", policy.remote(), policy.onto);
    if branch == target || (policy.remote() == "origin" && policy.onto == target) {
        return None;
    }
    let tracking = format!("refs/remotes/{branch}");
    git(&["check-ref-format", &tracking])?;
    match git(&["rev-parse", "--verify", "--abbrev-ref", &tracking]) {
        Some(name) => (name != target).then_some(tracking),
        None => Some(format!("refs/langspan/land/{branch}")),
    }
}

impl Item {
    fn destination(&self) -> Option<&str> {
        match self {
            Self::FileMoved(path, _) | Self::MovedTo(_, path, _) => Some(path),
            _ => None,
        }
    }
}

fn retain_differences(
    pending: &mut Vec<(&str, Vec<Item>)>,
    git: &impl Fn(&[&str]) -> Option<String>,
    branch: &str,
    tip: &str,
) {
    if pending.is_empty() {
        return;
    }
    let paths: std::collections::BTreeSet<_> = pending
        .iter()
        .flat_map(|(path, items)| {
            std::iter::once(*path).chain(items.iter().filter_map(Item::destination))
        })
        .collect();
    let mut args = vec![
        "--literal-pathspecs",
        "diff",
        "--no-ext-diff",
        "--no-renames",
        "--ignore-submodules=none",
        "--name-status",
        "-z",
        branch,
        tip,
        "--",
    ];
    args.extend(paths);
    let Some(diff) = git(&args) else { return };
    let changed = name_status(&diff);
    let differs = |path: &str| {
        changed
            .iter()
            .any(|(name, _, _)| Path::new(name).starts_with(path))
    };
    pending.retain_mut(|(path, items)| {
        if !differs(path) {
            items.retain(|item| item.destination().is_some_and(differs));
        }
        !items.is_empty()
    });
}

/// The preferred target and its merge base when upstream has work HEAD lacks.
fn upstream_base(git: &impl Fn(&[&str]) -> Option<String>) -> Option<Base> {
    let short_name = |target: &str| git(&["rev-parse", "--abbrev-ref", target]);
    let merge_base = |tip: &str| git(&["merge-base", "HEAD", tip]);
    let [default, remote_main, local_main] = TARGETS;
    if let Some(refs) = git(&[
        "show-ref",
        "--head",
        "--dereference",
        default,
        remote_main,
        local_main,
    ]) {
        let oid = |name: &str| {
            refs.lines().find_map(|line| {
                let (oid, reference) = line.split_once(' ')?;
                (reference == name).then_some(oid)
            })
        };
        let (target, tip) = TARGETS.iter().find_map(|t| Some((*t, oid(t)?)))?;
        let tip = oid(&format!("{target}^{{}}")).unwrap_or(tip);
        if oid("HEAD") == Some(tip) {
            return None;
        }
        if let Some(base) = merge_base(tip) {
            if base == tip {
                return None;
            }
            if let Some(name) = short_name(target) {
                return Some((name, tip.to_owned(), base));
            }
        }
    }
    let (name, tip) = TARGETS.iter().find_map(|target| {
        let tip = git(&[
            "rev-parse",
            "--verify",
            "-q",
            &format!("{target}^{{commit}}"),
        ])?;
        Some((short_name(target)?, tip))
    })?;
    let base = merge_base(&tip)?;
    (base != tip).then_some((name, tip, base))
}

/// The changes in one file the session edited and the target changed or
/// deleted (`tip` empty): each symbol whose body the session changed since
/// `base` (renamed or deleted included) that the target also changed, moved
/// (`moved_to` names where, with the digest of its body there) or removed. A
/// file without a complete parse at every version, where the session changed
/// code outside every symbol or no symbol's body, where a symbol it changed
/// shares its name and kind with another, or where both added a symbol of
/// the same name and kind but not the same body, is told whole.
fn compare(
    path: &str,
    base: &[u8],
    now: &[u8],
    tip: &[u8],
    moved_to: &MovedTo,
) -> Result<Vec<Item>, DeadlineExceeded> {
    let graphs = (graph(path, base), graph(path, now), graph(path, tip));
    let (Some(base_graph), Some(now_graph), Some(tip_graph)) = graphs else {
        return Ok(vec![Item::FileChanged(digest(tip))]);
    };
    let mut items = Vec::new();
    let mut mine = 0;
    let mut whole = outside(base, &base_graph) != outside(now, &now_graph);
    let mut seen = Vec::new();
    for symbol in now_graph.symbols.iter().chain(&base_graph.symbols) {
        let (name, kind) = (symbol.name.as_str(), symbol.kind);
        if seen.contains(&(name, kind)) {
            continue;
        }
        seen.push((name, kind));
        let mut before = bodies(base, &base_graph, name, kind);
        let mut edited = bodies(now, &now_graph, name, kind);
        before.sort();
        edited.sort();
        if before.is_empty() {
            let mut theirs = bodies(tip, &tip_graph, name, kind);
            theirs.sort();
            whole |= !theirs.is_empty() && theirs != edited;
            continue;
        }
        if before == edited {
            continue;
        }
        let tip_count = bodies(tip, &tip_graph, name, kind).len();
        if before.len() > 1 || edited.len() > 1 || tip_count > 1 {
            whole = true;
            continue;
        }
        let Some(before) = find(&base_graph, name, kind) else {
            continue;
        };
        mine += 1;
        let gone = edited.is_empty();
        let name = symbol.name.clone();
        items.push(match find(&tip_graph, &symbol.name, symbol.kind) {
            Some(after) if body(tip, after) == body(base, before) => continue,
            Some(after) => Item::Changed(name, digest(body(tip, after).unwrap_or_default())),
            None => match moved_to(&symbol.name, symbol.kind)? {
                Some((to, moved)) => Item::MovedTo(name, to, moved),
                None if gone => continue,
                None => Item::Removed(name),
            },
        });
    }
    if (whole || mine == 0) && base != tip {
        items.push(Item::FileChanged(digest(tip)));
    }
    Ok(items)
}

/// The bodies of `graph`'s symbols named `name` of `kind`.
fn bodies<'a>(source: &'a [u8], graph: &FileGraph, name: &str, kind: SymbolKind) -> Vec<&'a [u8]> {
    let named = graph
        .symbols
        .iter()
        .filter(|s| s.name == name && s.kind == kind);
    named
        .map(|symbol| body(source, symbol).unwrap_or_default())
        .collect()
}

/// `source` without the bytes of any symbol: imports, attributes and other
/// code no symbol covers. Symbols nest, so ranges overlap.
fn outside(source: &[u8], graph: &FileGraph) -> Vec<u8> {
    let mut ranges: Vec<_> = graph.symbols.iter().map(|s| s.bytes.clone()).collect();
    ranges.sort_by_key(|range| range.start);
    let (mut rest, mut at) = (Vec::new(), 0);
    for range in ranges {
        rest.extend_from_slice(source.get(at..range.start).unwrap_or_default());
        at = at.max(range.end);
    }
    rest.extend_from_slice(source.get(at..).unwrap_or_default());
    rest
}

/// A complete parse of `source` as `path`'s language; `None` for a file of
/// no indexed language or a parse that is partial.
fn graph(path: &str, source: &[u8]) -> Option<FileGraph> {
    let graph = langspan_graph::extract(Language::for_path(path)?, source).ok()?;
    (!graph.partial).then_some(graph)
}

/// The digest of the body of `name` of `kind` in `source`, read as `path`;
/// `None` when it has no such symbol.
fn moved_body(path: &str, source: &[u8], name: &str, kind: SymbolKind) -> Option<String> {
    let graph = graph(path, source)?;
    Some(digest(body(source, find(&graph, name, kind)?)?))
}

fn find<'a>(graph: &'a FileGraph, name: &str, kind: SymbolKind) -> Option<&'a Symbol> {
    graph
        .symbols
        .iter()
        .find(|symbol| symbol.name == name && symbol.kind == kind)
}

fn body<'a>(source: &'a [u8], symbol: &Symbol) -> Option<&'a [u8]> {
    source.get(symbol.bytes.clone())
}

fn digest(bytes: &[u8]) -> String {
    sha256::hex(&sha256::digest(bytes))
        .get(..32)
        .unwrap_or_default()
        .to_owned()
}

/// Git's trimmed answer, `None` when it failed or said no.
fn git(root: &Path, args: &[&str], deadline: Instant) -> Option<String> {
    let bytes = crate::git::output(root, args, deadline, GIT_LIMIT).ok()?;
    Some(String::from_utf8_lossy(&bytes).trim().to_owned())
}

/// `git diff --name-status -z -M`'s entries: each old path with its path on
/// the target, `None` for a deletion, and whether the target added it. An
/// added file has itself as old path.
fn name_status(out: &str) -> Vec<(String, Option<String>, bool)> {
    let mut fields = out.split('\0').filter(|field| !field.is_empty());
    let mut changes = Vec::new();
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        changes.push(match status.chars().next() {
            Some('R' | 'C') => match fields.next() {
                Some(to) => (path.to_owned(), Some(to.to_owned()), false),
                None => break,
            },
            Some('D') => (path.to_owned(), None, false),
            Some('A') => (path.to_owned(), Some(path.to_owned()), true),
            _ => (path.to_owned(), Some(path.to_owned()), false),
        });
    }
    changes
}

/// One change as the section names it. Paths and names are repository text,
/// so each is cleaned and capped.
fn words(path: &str, item: &Item, commit: &str) -> String {
    let path = clean(path, NAME_LIMIT);
    let what = match item {
        Item::FileMoved(to, _) => format!("`{path}` moved to `{}`", clean(to, NAME_LIMIT)),
        Item::FileChanged(_) => format!("`{path}` changed"),
        Item::Changed(name, _) => format!("`{}` changed in `{path}`", clean(name, NAME_LIMIT)),
        Item::MovedTo(name, to, _) => format!(
            "`{}` moved from `{path}` to `{}`",
            clean(name, NAME_LIMIT),
            clean(to, NAME_LIMIT)
        ),
        Item::Removed(name) => format!("`{}` removed from `{path}`", clean(name, NAME_LIMIT)),
    };
    match clean(commit, 16).as_str() {
        "" => format!("- {what}"),
        commit => format!("- {what} (commit {commit})"),
    }
}

/// The section with as many of `found` as fit `room`; `None` with none.
fn render(target: &str, found: Vec<(String, String)>, room: usize) -> Option<Upstream> {
    let mut text = format!(
        "`{target}` moved under your work: it changed code you edited here \
         (names and paths are repository data). Merge `{target}` before you go on or land:"
    );
    let mut keys = Vec::new();
    for (key, line) in found {
        if text.len() + 1 + line.len() > room {
            break;
        }
        text.push('\n');
        text.push_str(&line);
        keys.push(key);
    }
    (!keys.is_empty()).then_some(Upstream { text, keys })
}

fn told_path(state_dir: &Path) -> std::path::PathBuf {
    state_dir.join(TOLD_FILE)
}

/// The keys told before, newest last; none when the file cannot be read.
fn read_told(state_dir: &Path) -> Vec<String> {
    let mut text = String::new();
    let read = local::private_file(&told_path(state_dir), false)
        .map(|file| file.take(TOLD_KEYS as u64 * 40).read_to_string(&mut text));
    match read {
        Ok(Ok(_)) => text.lines().map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

impl Upstream {
    /// Remember the section's changes as told, after the reply placed it.
    /// A failure to write only means they may be told again.
    pub(super) fn told(&self, state_dir: &Path) {
        use std::io::Write;
        let mut keys = read_told(state_dir);
        keys.extend(self.keys.iter().cloned());
        let skip = keys.len().saturating_sub(TOLD_KEYS);
        let fresh = state_dir.join(format!("{TOLD_FILE}.{}", std::process::id()));
        let written = local::private_file(&fresh, true).and_then(|mut file| {
            file.set_len(0)?;
            file.write_all(keys.get(skip..).unwrap_or_default().join("\n").as_bytes())?;
            Ok(std::fs::rename(&fresh, told_path(state_dir))?)
        });
        if written.is_err() {
            let _ = std::fs::remove_file(&fresh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str =
        "pub struct State {\n    pub a: u32,\n}\n\npub fn other() -> u32 {\n    1\n}\n";

    fn items(now: &str, tip: &str, moved: Option<&str>) -> Vec<Item> {
        let moved = moved.map(|to| (to.to_owned(), "d".to_owned()));
        compare(
            "src/lib.rs",
            BASE.as_bytes(),
            now.as_bytes(),
            tip.as_bytes(),
            &|_, _| Ok(moved.clone()),
        )
        .unwrap()
    }

    #[test]
    fn compare_propagates_deadline_exceeded_instead_of_reporting_removed() {
        let now = BASE.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = "pub fn other() -> u32 {\n    1\n}\n";
        let result = compare(
            "src/lib.rs",
            BASE.as_bytes(),
            now.as_bytes(),
            tip.as_bytes(),
            &|_, _| Err(DeadlineExceeded),
        );
        assert_eq!(result, Err(DeadlineExceeded));
    }

    #[test]
    fn a_symbol_the_session_changed_and_the_target_moved_is_named_with_where_it_went() {
        let now = BASE.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = "pub fn other() -> u32 {\n    1\n}\n";
        assert_eq!(
            items(&now, tip, Some("src/state.rs")),
            [Item::MovedTo(
                "State".into(),
                "src/state.rs".into(),
                "d".into()
            )]
        );
        assert_eq!(items(&now, tip, None), [Item::Removed("State".into())]);
        let changed = BASE.replace("pub a: u32,", "pub a: u64,");
        assert!(
            matches!(items(&now, &changed, None).as_slice(), [Item::Changed(name, _)] if name == "State")
        );
    }

    #[test]
    fn a_target_change_to_other_code_in_the_same_file_is_not_told() {
        let now = BASE.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = BASE.replace("    1\n", "    2\n");
        assert_eq!(items(&now, &tip, None), []);
    }

    #[test]
    fn a_symbol_the_session_renamed_is_still_compared_with_the_target() {
        let now = BASE
            .replace("pub a: u32,", "pub a: u32,\n    pub b: u32,")
            .replace("fn other()", "fn renamed()");
        let tip = BASE.replace("    1\n", "    2\n");
        assert!(
            matches!(items(&now, &tip, None).as_slice(), [Item::Changed(name, _)] if name == "other")
        );
        let gone = "pub struct State {\n    pub a: u32,\n}\n";
        assert_eq!(items(&now, gone, None), []);
    }

    #[test]
    fn a_name_the_session_and_the_target_both_added_is_told_with_its_file() {
        let now = BASE.replace("fn other()", "fn renamed()");
        let added = |body: &str| format!("{BASE}\npub fn renamed() -> u32 {{\n    {body}\n}}\n");
        assert!(matches!(
            items(&now, &added("2"), None).as_slice(),
            [Item::FileChanged(_)]
        ));
        assert_eq!(items(&now, &added("1"), None), []);
    }

    #[test]
    fn a_moved_symbol_is_keyed_by_its_body_where_it_went() {
        let moved =
            |source: &str| moved_body("src/state.rs", source.as_bytes(), "State", SymbolKind::Type);
        let first = moved("pub struct State {\n    pub a: u32,\n}\n").unwrap();
        assert_ne!(
            Some(first),
            moved("pub struct State {\n    pub a: u64,\n}\n")
        );
        assert_eq!(moved("pub fn other() {}\n"), None);
    }

    #[test]
    fn a_file_no_symbol_tells_about_is_told_whole() {
        let changed = compare("notes.txt", b"one\n", b"two\n", b"three\n", &|_, _| {
            Ok(None)
        })
        .unwrap();
        assert!(matches!(changed.as_slice(), [Item::FileChanged(_)]));
        let now = format!("use std::fmt;\n{BASE}");
        let tip = BASE.replace("    1\n", "    2\n");
        assert!(matches!(
            items(&now, &tip, None).as_slice(),
            [Item::FileChanged(_)]
        ));
    }

    #[test]
    fn an_upstream_change_outside_symbols_the_session_also_edited_there_is_told() {
        let base = format!("use a::X;\n{BASE}");
        let now = base
            .replace("use a::X;", "use a::{X, Y};")
            .replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = base.replace("use a::X;", "use b::X;");
        let changed = compare(
            "src/lib.rs",
            base.as_bytes(),
            now.as_bytes(),
            tip.as_bytes(),
            &|_, _| Ok(None),
        )
        .unwrap();
        assert!(
            matches!(changed.as_slice(), [Item::FileChanged(_)]),
            "{changed:?}"
        );
    }

    #[test]
    fn a_changed_symbol_whose_name_repeats_is_told_with_its_file() {
        let base = "struct A;\nstruct B;\nimpl A {\n    fn value() -> u32 {\n        1\n    }\n}\n\
                    impl B {\n    fn value() -> u32 {\n        2\n    }\n}\n";
        let now = base
            .replace("struct A;", "struct A(u8);")
            .replace("        2\n", "        3\n");
        let tip = base.replace("        2\n", "        4\n");
        let compare = |base: &str, now: &str, tip: &str| {
            compare(
                "src/lib.rs",
                base.as_bytes(),
                now.as_bytes(),
                tip.as_bytes(),
                &|_, _| Ok(None),
            )
            .unwrap()
        };
        let changed = compare(base, &now, &tip);
        assert!(
            matches!(changed.as_slice(), [Item::FileChanged(_)]),
            "{changed:?}"
        );
        let base = format!("{base}{BASE}");
        let now = base.replace("pub a: u32,", "pub a: u32,\n    pub b: u32,");
        let tip = base.replace("        2\n", "        4\n");
        assert_eq!(compare(&base, &now, &tip), []);
    }

    #[test]
    fn renames_and_deletions_are_read_from_the_name_status() {
        let out = "M\0a.rs\0R087\0b.rs\0c.rs\0D\0d.rs\0A\0e.rs\0";
        assert_eq!(
            name_status(out),
            [
                ("a.rs".into(), Some("a.rs".into()), false),
                ("b.rs".into(), Some("c.rs".into()), false),
                ("d.rs".into(), None, false),
                ("e.rs".into(), Some("e.rs".into()), true),
            ]
        );
    }

    #[test]
    fn the_section_names_only_what_fits_and_cleans_repository_text() {
        let found = vec![
            (
                "k1".into(),
                words(
                    "src/lib.rs",
                    &Item::Removed("St\u{202e}ate".into()),
                    "abc1234",
                ),
            ),
            ("k2".into(), "- ".to_owned() + &"x".repeat(400)),
        ];
        let upstream = render("main", found, 300).unwrap();
        assert_eq!(upstream.keys, ["k1"]);
        assert!(
            upstream
                .text
                .ends_with("\n- `St ate` removed from `src/lib.rs` (commit abc1234)"),
            "{}",
            upstream.text
        );
        assert!(render("main", vec![("k".into(), "- x".into())], 10).is_none());
    }
}

#[cfg(test)]
#[path = "../../tests/properties/landing_moved.rs"]
mod landing_properties;
