//! What `git status` says of a checkout. Git compares the bytes on the disk
//! as they are: no attribute, filter or line-ending setting is applied.

use super::{Entry, Indexed, Limits, git_output, listed_name, optional_line, raw, validate_object};
use crate::git::{GitError, Identity};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

const STATUS: &str = "status --porcelain=v2 --branch -z --untracked-files=all \
    --ignore-submodules=dirty --no-renames --no-ahead-behind";

pub(super) type Index = Arc<BTreeMap<String, Indexed>>;

pub(super) struct Place {
    pub(super) identity: Identity,
    pub(super) index: PathBuf,
    pub(super) object_length: usize,
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Status {
    pub(super) head: Option<String>,
    pub(super) branch: Option<String>,
    /// What `HEAD` holds at each path where the index does not hold the same.
    pub(super) head_files: BTreeMap<String, Option<Entry>>,
    pub(super) untracked: BTreeSet<String>,
    /// The files that differ from the index, and whether each is gone.
    pub(super) reported: BTreeMap<String, bool>,
}

impl Place {
    pub(super) fn of(root: &Path, within: (Instant, Limits)) -> Result<Self, GitError> {
        let identity = crate::git::identity(root, within.0)?;
        let registered = fs::canonicalize(root)
            .map_err(|error| format!("cannot resolve observed workspace: {error}"))?;
        if registered != identity.root {
            return Err("Git observation requires the registered physical workspace root to be the Git toplevel".into());
        }
        if let Some(plain) = crate::git::own_checkout::checkout(root, within.0) {
            return Ok(Self {
                index: plain.git_dir.join("index"),
                object_length: 40,
                identity,
            });
        }
        let arguments = [
            "rev-parse",
            "--show-object-format",
            "--path-format=absolute",
            "--git-path",
            "index",
        ];
        let told = git_output(&identity.root, &arguments, within)?;
        let told = String::from_utf8(told).map_err(|_| "Git index path is not UTF-8")?;
        let (format, index) = told
            .trim_end_matches('\n')
            .split_once('\n')
            .ok_or("Git index path is missing")?;
        Ok(Self {
            index: index.into(),
            object_length: if format == "sha256" { 64 } else { 40 },
            identity,
        })
    }
}

impl Status {
    pub(super) fn note(&mut self, record: &[u8]) -> Result<(), String> {
        let malformed = || "Git status enumeration is malformed".to_owned();
        if let Some(path) = record.strip_prefix(b"? ") {
            self.untracked.insert(listed_name(path)?);
            return Ok(());
        }
        if let Some(header) = record.strip_prefix(b"# branch.") {
            let header = optional_line([header, b"\n"].concat())?.ok_or_else(malformed)?;
            match header.split_once(' ').ok_or_else(malformed)? {
                ("oid", "(initial)") | ("head", "(detached)") => {}
                ("oid", head) => {
                    validate_object(head)?;
                    self.head = Some(head.to_owned());
                }
                ("head", branch) => self.branch = Some(branch.to_owned()),
                _ => {}
            }
            return Ok(());
        }
        if record.starts_with(b"# ") {
            return Ok(());
        }
        let fields = match record.first() {
            Some(b'1') => 9,
            Some(b'u') => 11,
            _ => return Err(malformed()),
        };
        let all: Vec<_> = record.splitn(fields, |byte| *byte == b' ').collect();
        let (path, fields) = all.split_last().ok_or_else(malformed)?;
        let path = listed_name(path)?;
        let fields: Vec<_> = fields
            .iter()
            .map(|field| std::str::from_utf8(field).map_err(|_| malformed()))
            .collect::<Result<_, _>>()?;
        let (letters, mode, object) = match fields[..] {
            [_, letters, _, mode, _, _, object, _] => (letters, mode, object),
            [_, letters, _, _, mode, _, _, _, object, _] => (letters, mode, object),
            _ => return Err(malformed()),
        };
        let head = (mode != "000000").then(|| Entry::new(mode, object));
        if record.starts_with(b"u") || head.is_none() || !letters.starts_with('.') {
            self.head_files.insert(path.clone(), head.transpose()?);
        }
        if !letters.ends_with('.') {
            self.reported.insert(path, letters.ends_with('D'));
        }
        Ok(())
    }
}

/// Whether this Git is older than 2.41 and refuses `--attr-source`.
static OLDER: AtomicBool = AtomicBool::new(false);

pub(super) fn ask(
    place: &Place,
    filters: &[String],
    at: &Path,
    deadline: Instant,
) -> Result<Status, GitError> {
    let root = &place.identity.root;
    let empty = if place.object_length == 64 {
        "--attr-source=6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321"
    } else {
        "--attr-source=4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    };
    let mut options: Vec<&str> = filters.iter().map(String::as_str).collect();
    if !OLDER.load(Ordering::Relaxed) {
        options.push(empty);
        let told = ask_with(root, &options, at, deadline);
        let refuses = || {
            let probe = crate::git::run_with_env(root, &[empty, "version"], &[], deadline, 4096);
            probe.is_ok_and(|(status, _)| status.code() == Some(129))
        };
        if told.is_ok() || !refuses() {
            return told;
        }
        OLDER.store(true, Ordering::Relaxed);
        options.pop();
    }
    ask_with(root, &options, at, deadline)
}

fn ask_with(
    root: &Path,
    options: &[&str],
    at: &Path,
    deadline: Instant,
) -> Result<Status, GitError> {
    let untracked = "core.untrackedCache=false";
    let mut arguments = raw(&["-c", untracked, "-c", "core.preloadIndex=true"]);
    arguments.extend(options);
    arguments.extend(STATUS.split_whitespace());
    let mut status = Status::default();
    let at = [("GIT_INDEX_FILE", at.as_os_str())];
    crate::git::records(root, &arguments, &at, deadline, |record| {
        status.note(record)
    })?;
    Ok(status)
}

/// The paths whose bytes in the checkout need not be the blob's, other than by
/// their line endings.
pub(super) fn rewritten_paths<'a>(
    root: &Path,
    paths: impl Iterator<Item = &'a str>,
    deadline: Instant,
) -> Result<BTreeSet<String>, GitError> {
    let encoding = "working-tree-encoding";
    let arguments = ["check-attr", "-z", "--stdin", "filter", encoding];
    let paths = paths.flat_map(|path| [path, "\0"]).collect();
    let (status, told) =
        crate::git::run_with_input(root, &arguments, &[], paths, deadline, usize::MAX)?;
    if !status.success() {
        return Err("Git could not tell which files it rewrites".into());
    }
    let told = String::from_utf8_lossy(&told);
    let mut fields = told.split('\0');
    let mut rewritten = BTreeSet::new();
    while let (Some(path), Some(_), Some(value)) = (fields.next(), fields.next(), fields.next()) {
        if !matches!(value, "unspecified" | "unset") {
            rewritten.insert(path.to_owned());
        }
    }
    Ok(rewritten)
}
