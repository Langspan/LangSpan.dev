//! What `git status` says of a checkout, asked with a private copy of its
//! index. The copy holds Git's untracked cache and what Git last saw of every
//! file, so the answer costs what changed. Git compares the bytes on the disk
//! as they are: no attribute, filter or line-ending setting is applied.

use super::{Entry, Indexed, Limits, git_output, optional_line, path_text, raw, validate_object};
use crate::{
    git::{GitError, Identity, Locks},
    ids::wire_id,
    shell::kept_index::unix::{Making, Source, repositories_still, stamps_folders},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

/// Git writes what it saw into the copy again after this long.
const RENEW: Duration = Duration::from_secs(10 * 60);
/// With more entries changed than this, a new copy costs less.
const MANY: usize = 2048;
const STATUS: &str = "status --porcelain=v2 --branch -z --untracked-files=all \
    --ignore-submodules=dirty --no-renames --no-ahead-behind";

pub(super) type Index = Arc<BTreeMap<String, Indexed>>;

/// The checkout a scan is about, as Git finds it.
pub(super) struct Place {
    pub(super) identity: Identity,
    pub(super) index: PathBuf,
    /// The length of an object ID, in hexadecimal characters.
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

/// The paths whose entries moved, or `None` when anything may have.
pub(super) type Moved = Option<Vec<String>>;

pub(super) struct Kept {
    file: u64,
    index: Index,
    made: Instant,
}

pub(super) struct Asker {
    folder: Option<PathBuf>,
    /// `None` when the next answer needs a new copy.
    pub(super) kept: Option<Kept>,
    /// How often the whole index was copied, and Git asked without a copy.
    #[cfg(test)]
    pub(super) copies: usize,
    #[cfg(test)]
    pub(super) without: usize,
}

impl Place {
    pub(super) fn of(root: &Path, within: (Instant, Limits)) -> Result<Self, GitError> {
        let identity = crate::git::identity(root, within.0)?;
        let registered = fs::canonicalize(root)
            .map_err(|error| format!("cannot resolve observed workspace: {error}"))?;
        if registered != identity.root {
            return Err("Git observation requires the registered physical workspace root to be the Git toplevel".into());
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

    /// Whether attributes apply that no option of Git switches off.
    fn converts(&self) -> bool {
        let attributes = self.identity.common_dir.join("info/attributes");
        fs::metadata(attributes).is_ok_and(|file| file.len() > 0)
    }
}

impl Status {
    fn note(&mut self, record: &[u8]) -> Result<(), String> {
        let malformed = || "Git status enumeration is malformed".to_owned();
        if let Some(path) = record.strip_prefix(b"? ") {
            self.untracked.insert(path_text(path)?);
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
        let fields = match record.first() {
            Some(b'1') => 9,
            Some(b'u') => 11,
            _ => return Err(malformed()),
        };
        let all: Vec<_> = record.splitn(fields, |byte| *byte == b' ').collect();
        let (path, fields) = all.split_last().ok_or_else(malformed)?;
        let path = path_text(path)?;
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

fn ask(
    place: &Place,
    copy: Option<(&Path, Locks)>,
    within: (Instant, Limits),
) -> Result<Status, GitError> {
    let cache = format!("core.untrackedCache={}", copy.is_some());
    let empty = if place.object_length == 64 {
        "--attr-source=6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321"
    } else {
        "--attr-source=4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    };
    let threads = match copy {
        Some((_, Locks::None)) => "core.preloadIndex=false",
        _ => "core.preloadIndex=true",
    };
    let mut arguments = raw(&["-c", &cache, "-c", threads, empty]);
    arguments.extend(STATUS.split_whitespace());
    let (index, locks) = copy.unwrap_or((&place.index, Locks::None));
    let mut env = vec![("GIT_INDEX_FILE", index.as_os_str())];
    let noted = index.with_extension("noted");
    if copy.is_some() {
        env.push(("GIT_TRACE2_PERF", noted.as_os_str()));
    }
    let mut status = Status::default();
    crate::git::records(
        &place.identity.root,
        &arguments,
        &env,
        locks,
        within.0,
        within.1.max_git_output_bytes,
        |record| status.note(record),
    )?;
    Ok(status)
}

/// Whether Git read no folder again, and whether it names every file whose
/// stamp moved. Its cache is wrong about a folder that became a repository.
fn noted(copy: &Path, status: &Status, index: &Index, put: &[String]) -> Option<(bool, bool)> {
    let file = copy.with_extension("noted");
    let text = fs::read_to_string(&file).ok()?;
    fs::remove_file(&file).ok()?;
    let number = |name| {
        let mut lines = text.lines().rev();
        lines.find_map(|line| line.rsplit_once(name)?.1.trim().parse::<usize>().ok())
    };
    let there = |path: &&String| {
        status.reported.get(*path) != Some(&true)
            && index.get(*path).is_some_and(|entry| !entry.conflicted)
    };
    let named: BTreeSet<_> = status.reported.keys().chain(put).filter(there).collect();
    Some((
        number("opendir:")? == 0,
        number("sum_scan:")? <= named.len(),
    ))
}

/// The paths `then` and `now` do not hold the same, unless a copy cannot be
/// brought from the one to the other entry by entry.
fn moved(then: &Index, now: &Index) -> Option<Vec<String>> {
    if Arc::ptr_eq(then, now) {
        return Some(Vec::new());
    }
    let differs = |(path, held): &(&String, &Indexed)| then.get(*path) != Some(held);
    let gone = then.keys().filter(|path| !now.contains_key(*path));
    let new = now.iter().filter(differs).map(|(path, _)| path);
    let paths: Vec<_> = new.chain(gone).take(MANY + 1).cloned().collect();
    let marked = |entry: &Indexed| entry.conflicted || entry.skip_worktree;
    let mut entries = paths
        .iter()
        .flat_map(|path| [then.get(path), now.get(path)]);
    let putable = paths.len() <= MANY && !entries.any(|entry| entry.is_some_and(marked));
    putable.then_some(paths)
}

impl Asker {
    pub(super) fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            kept: None,
            #[cfg(test)]
            copies: 0,
            #[cfg(test)]
            without: 0,
        }
    }

    pub(super) fn ask(
        &mut self,
        place: &Place,
        index: &Index,
        within: (Instant, Limits),
    ) -> Result<(Status, Moved), GitError> {
        if let Some((status, moved)) = self.by_copy(place, index, within)
            && repositories_still(&place.identity.root, status.untracked.iter())
        {
            return Ok((status, moved.filter(|_| !place.converts())));
        }
        self.kept = None;
        #[cfg(test)]
        {
            self.without += 1;
        }
        Ok((ask(place, None, within)?, None))
    }

    fn by_copy(
        &mut self,
        place: &Place,
        index: &Index,
        within: (Instant, Limits),
    ) -> Option<(Status, Moved)> {
        let root = &place.identity.root;
        let folder = self.folder.as_ref().filter(|_| stamps_folders(root))?;
        let name = wire_id("scan", &[&root.to_string_lossy()]);
        let path = folder.join(&name);
        let file = |path: &Path| fs::symlink_metadata(path).ok().map(|found| found.ino());
        let mut held = self.kept.take();
        held = held.filter(|kept| file(&path) == Some(kept.file));
        let changed = held.as_ref().and_then(|held| moved(&held.index, index));
        if let Some([]) = changed.as_deref()
            && let Some(kept) = held.as_mut().filter(|held| held.made.elapsed() < RENEW)
        {
            let status = ask(place, Some((&path, Locks::None)), within).ok()?;
            (file(&path) == Some(kept.file)).then_some(())?;
            if noted(&path, &status, index, &[]) == Some((true, true)) {
                kept.index = index.clone();
                self.kept = held;
                return Some((status, changed));
            }
        }
        #[cfg(test)]
        {
            self.copies += usize::from(changed.is_none());
        }
        let from = changed.as_ref().map_or(&place.index, |_| &path);
        let clock = UNIX_EPOCH + Duration::from_millis(crate::store::wall_now_ms());
        let making = Making::new(folder, &name, &Source::of(from)?, clock)?;
        let (options, input): (&[&str], String) = if let Some(changed) = &changed {
            let none = "0".repeat(place.object_length);
            let gone = changed.iter().map(|path| format!("0 {none}\t{path}\0"));
            let put = changed.iter().filter_map(|path| {
                let entry = &index.get(path)?.entry;
                let (mode, object) = (entry.mode.octal(), &entry.object);
                Some(format!("{mode} {object} 0\t{path}\0"))
            });
            (&["--index-info"], gone.chain(put).collect())
        } else {
            let assumed = index.iter().filter(|(_, indexed)| indexed.assumed);
            let assumed = assumed.map(|(path, _)| format!("{path}\0"));
            (&["--no-assume-unchanged", "--stdin"], assumed.collect())
        };
        let without = "-c core.untrackedCache=false update-index --no-untracked-cache -z";
        let without: Vec<_> = without.split(' ').collect();
        let copy = making.index();
        let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", copy.as_os_str())];
        let arguments = [raw(&without), options.to_vec()].concat();
        let ran = crate::git::run_with_input(root, &arguments, &env, input, within.0, 0);
        ran.ok().filter(|(status, _)| status.success())?;
        let status = ask(place, Some((&copy, Locks::Optional)), within).ok()?;
        let put = changed.as_deref().unwrap_or_default();
        let all_named = noted(&copy, &status, index, put).is_some_and(|(_, named)| named);
        if making.publish(&path, Some(place.object_length / 2)) {
            self.kept = Some(Kept {
                file: file(&path)?,
                index: index.clone(),
                made: Instant::now(),
            });
        } else if changed.is_some() {
            let made = Instant::now();
            self.kept = held.map(|held| Kept { made, ..held });
        }
        Some((status, changed.filter(|_| all_named)))
    }
}
