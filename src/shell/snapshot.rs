//! What Git reports as differing from `HEAD`, read within bounds and a
//! deadline, and the files whose content differs between two snapshots.

use langspan_core::{FileKind, FileState};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

/// At most this many changed paths in one snapshot.
pub const MAX_SNAPSHOT_FILES: usize = 1024;
/// At most this many bytes of changed files are read for one snapshot.
pub const MAX_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_STATUS_BYTES: usize = 1024 * 1024;

/// One path Git reports as differing from `HEAD` or the index: its status
/// codes (two with `--no-renames` when, say, it is both deleted from the
/// index and untracked) and its content version on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub codes: Vec<String>,
    pub state: FileState,
}

impl Entry {
    fn is_not_in_head(&self) -> bool {
        let is_new = |code: &String| code == "??" || code.contains('A');
        self.codes.iter().any(is_new)
    }
}

/// What Git reports as differing, with each such file's content version. A
/// warning means Git may have missed untracked files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub head: Option<String>,
    /// The branch checked out, as `refs/heads/NAME`; `None` when `HEAD` is
    /// detached, or in a record written before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default)]
    pub warned: bool,
    pub files: BTreeMap<String, Entry>,
    /// A merge, rebase, cherry-pick or revert is under way, or a file is
    /// conflicted. Nothing is denied then.
    pub in_progress: bool,
}

const UNVERSIONED: &str =
    "a changed file cannot be versioned (over 4 MiB, a symlink or not a regular file)";

fn git_line(bytes: &[u8]) -> Result<&str, &'static str> {
    std::str::from_utf8(bytes)
        .map(|text| text.trim_end_matches('\n'))
        .map_err(|_| "Git printed a path that is not UTF-8")
}

/// One listing gives the commit checked out and what differs from it.
const STATUS: [&str; 8] = [
    "status",
    "--porcelain=v2",
    "--branch",
    "--no-ahead-behind",
    "-z",
    "--untracked-files=all",
    "--ignore-submodules=all",
    "--no-renames",
];

/// The Git directory of the working tree whose top level is `root`.
fn git_dir_of_top(root: &Path, deadline: Instant) -> Result<PathBuf, crate::Error> {
    const NOT_THE_TOP: &str = "the workspace root is not the top level of its Git working tree";
    if let Some(checkout) = crate::git::own_checkout::checkout(root, deadline) {
        return (checkout.root == root)
            .then_some(checkout.git_dir)
            .ok_or_else(|| NOT_THE_TOP.into());
    }
    let paths = crate::git::output(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--absolute-git-dir",
        ],
        deadline,
        16 * 1024,
    )
    .map_err(|_| "the workspace is not a Git working tree")?;
    let lines: Vec<&str> = git_line(&paths)?.lines().collect();
    let [top, git_dir] = lines.as_slice() else {
        return Err("Git did not report the working tree's paths".into());
    };
    let top = fs::canonicalize(top).map_err(|e| format!("cannot resolve the working tree: {e}"))?;
    if top != root {
        return Err(NOT_THE_TOP.into());
    }
    Ok(PathBuf::from(git_dir))
}

type Listed<'a> = Vec<(String, &'a str)>;

/// The commit checked out, `None` before the first, and each listed path
/// with its two status letters, a space for an unchanged side.
fn parse_status(listing: &[u8]) -> Result<(Option<String>, Listed<'_>), crate::Error> {
    const UNEXPECTED: &str = "an unexpected git status entry";
    let mut head = None;
    let mut entries = Vec::new();
    for entry in listing.split(|b| *b == 0).filter(|entry| !entry.is_empty()) {
        let entry = std::str::from_utf8(entry).map_err(|_| "a changed path is not UTF-8")?;
        let (kind, rest) = entry.split_once(' ').ok_or(UNEXPECTED)?;
        let fields = match kind {
            "#" => {
                if let Some(oid) = rest.strip_prefix("branch.oid ") {
                    head = Some((oid != "(initial)").then(|| oid.to_owned()));
                }
                continue;
            }
            "?" => {
                entries.push(("??".to_owned(), rest));
                continue;
            }
            "1" => 8,
            "u" => 10,
            _ => return Err(UNEXPECTED.into()),
        };
        let mut words = rest.splitn(fields, ' ');
        let code = words.next().ok_or(UNEXPECTED)?.replace('.', " ");
        let path = words.nth(fields - 2).ok_or(UNEXPECTED)?;
        entries.push((code, path));
    }
    Ok((head.ok_or("git status named no commit")?, entries))
}

/// Runs no program of the repository: a file Git would convert is listed as different.
pub(crate) fn differing(
    state_dir: &Path,
    root: &Path,
    deadline: Instant,
) -> Option<(String, Vec<String>)> {
    let (git_dir, prefix) = placed(root, deadline)?;
    let within: &[&str] = if prefix.is_empty() { &[] } else { &["--", "."] };
    let listing = EMPTY_TREES.iter().find_map(|attributes| {
        let args: Vec<&str> = [*attributes, "-c", "core.fsmonitor=false"]
            .iter()
            .chain(&STATUS)
            .chain(within)
            .copied()
            .collect();
        super::kept_index::status(
            super::kept_index::Copy::Find,
            state_dir,
            (root, &git_dir),
            &args,
            deadline,
            2 * MAX_STATUS_BYTES,
        )
        .ok()
    })?;
    let (head, entries) = parse_status(&listing.bytes).ok()?;
    let paths = entries
        .into_iter()
        .filter_map(|(_, path)| path.strip_prefix(prefix.as_str()))
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    Some((head?, paths))
}

const EMPTY_TREES: [&str; 2] = [
    "--attr-source=4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    "--attr-source=6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
];

fn placed(root: &Path, deadline: Instant) -> Option<(PathBuf, String)> {
    if let Some(checkout) = crate::git::own_checkout::checkout(root, deadline) {
        let below = root.strip_prefix(&checkout.root).ok()?.to_str()?;
        let git_may_compose_it = !below.is_ascii();
        if !git_may_compose_it {
            let end = if below.is_empty() { "" } else { "/" };
            return Some((checkout.git_dir, format!("{below}{end}")));
        }
    }
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--absolute-git-dir",
        "--show-prefix",
    ];
    let printed = crate::git::output(root, &args, deadline, 16 * 1024).ok()?;
    let (git_dir, prefix) = std::str::from_utf8(&printed).ok()?.split_once('\n')?;
    Some((git_dir.into(), prefix.trim_end_matches('\n').to_owned()))
}

pub(crate) fn wants_a_copy(state_dir: &Path, root: &Path, deadline: Instant) -> bool {
    git_dir_of_top(root, deadline)
        .is_ok_and(|git_dir| super::kept_index::is_due(state_dir, root, &git_dir))
}

pub(crate) fn keep_a_copy(
    state_dir: &Path,
    root: &Path,
    deadline: Instant,
) -> Result<bool, crate::git::GitError> {
    let Ok(git_dir) = git_dir_of_top(root, deadline) else {
        return Ok(false);
    };
    let filters = crate::git::filter_overrides(root, deadline)?;
    let filters = filters.iter().map(String::as_str);
    let args: Vec<&str> = filters
        .chain(["-c", "core.fsmonitor=false"])
        .chain(STATUS)
        .collect();
    let keep = super::kept_index::Copy::Keep;
    let places = (state_dir, root, git_dir.as_path());
    super::kept_index::from_copy(keep, places, &args, deadline, MAX_STATUS_BYTES)
        .map(|copy| copy.is_some())
}

/// Snapshot the workspace at `root`, which must be the top level of a Git
/// working tree. Only files Git lists are read, so the cost follows the
/// number of changed files, not the size of the repository. Git's own
/// racy-clean check compares the content of a file modified too recently to
/// trust its timestamp. Every failure and every bound is an error: an
/// incomplete snapshot is never used.
pub fn snapshot(state_dir: &Path, root: &Path, deadline: Instant) -> Result<Snapshot, String> {
    let git_dir = git_dir_of_top(root, deadline).map_err(|e| e.to_string())?;
    let in_progress = [
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
    ]
    .iter()
    .any(|marker| git_dir.join(marker).symlink_metadata().is_ok());
    let listing = super::kept_index::status(
        super::kept_index::Copy::Make,
        state_dir,
        (root, &git_dir),
        &STATUS,
        deadline,
        MAX_STATUS_BYTES,
    )
    .map_err(|e| format!("git status: {e}"))?;
    let (head, entries) = parse_status(&listing.bytes).map_err(|e| e.to_string())?;
    let mut snapshot = Snapshot {
        head,
        warned: listing.warned,
        branch: checked_out_branch(&git_dir),
        files: BTreeMap::new(),
        in_progress,
    };
    let mut bytes = 0_u64;
    for (code, path) in entries {
        let code = code.as_str();
        if matches!(code, "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU") {
            snapshot.in_progress = true;
        }
        // A nested repository is listed as a directory; it is not covered.
        if path.ends_with('/') {
            continue;
        }
        if path.len() > 512 || path.contains('\\') || path.chars().any(char::is_control) {
            return Err("a changed path cannot be named as a workspace file".into());
        }
        if let Some(seen) = snapshot.files.get_mut(path) {
            seen.codes.push(code.into());
            continue;
        }
        if snapshot.files.len() >= MAX_SNAPSHOT_FILES {
            return Err(format!(
                "more than {MAX_SNAPSHOT_FILES} files differ from HEAD"
            ));
        }
        if Instant::now() >= deadline {
            return Err("the hook deadline elapsed during the snapshot".into());
        }
        bytes += fs::symlink_metadata(root.join(path)).map_or(0, |m| m.len());
        if bytes > MAX_SNAPSHOT_BYTES {
            return Err("the changed files are larger than the snapshot bound".into());
        }
        let state = version(root, path).ok_or(UNVERSIONED)?;
        snapshot.files.insert(
            path.to_owned(),
            Entry {
                codes: vec![code.into()],
                state,
            },
        );
    }
    Ok(snapshot)
}

/// The version of a file on disk; a symbolic link's is its target.
pub(crate) fn version(root: &Path, path: &str) -> Option<FileState> {
    crate::fs::file_state::file_state(root, path).or_else(|| {
        let target = fs::read_link(root.join(path)).ok()?;
        let digest = crate::ids::sha256::digest(target.as_os_str().as_encoded_bytes());
        let (digest, kind) = (crate::ids::sha256::hex(&digest), FileKind::Symlink);
        Some(FileState::Present { digest, kind })
    })
}

/// The branch `HEAD` names in the Git directory `git_dir`, as
/// `refs/heads/NAME`, read from its `HEAD` file (at most 1 KiB). `None` when
/// it is detached or cannot be read.
fn checked_out_branch(git_dir: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    fs::File::open(git_dir.join("HEAD"))
        .ok()?
        .take(1024)
        .read_to_string(&mut text)
        .ok()?;
    let reference = text.strip_prefix("ref: ")?.trim_end();
    reference
        .strip_prefix("refs/heads/")
        .is_some_and(|name| !name.is_empty() && !name.chars().any(char::is_control))
        .then(|| reference.to_owned())
}

/// The checkout a run's Git command left (`Record::checkout`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutLeft {
    pub branch: Option<String>,
    pub head: Option<String>,
    /// It changed no file's content, as a commit does. Absent from a record
    /// written before it was kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub files_unchanged: bool,
}

/// What a run whose command runs a Git operation that changes the checkout
/// (`moves_checkout`) left, when the checkout changed while it ran: another
/// branch or HEAD, or files changed with them in place (a restore or stash).
pub fn checkout_left(
    before: &Snapshot,
    after: &Snapshot,
    changed_files: bool,
) -> Option<CheckoutLeft> {
    (before.head != after.head || before.branch != after.branch || changed_files).then(|| {
        CheckoutLeft {
            branch: after.branch.clone(),
            head: after.head.clone(),
            files_unchanged: !changed_files,
        }
    })
}

/// The files whose content differs between two snapshots of one workspace,
/// and those of them the command may not have changed. One listed only before
/// is compared as it is now, one listed only after with the `HEAD` of before,
/// by `unchanged`, unless Git tells that it changed.
pub fn changed(
    before: &Snapshot,
    after: &Snapshot,
    current: impl Fn(&str) -> Option<FileState>,
    unchanged: impl Fn(&[(&str, &FileState)]) -> BTreeMap<String, bool>,
) -> Result<(Vec<String>, Vec<String>), String> {
    let stayed = before.head == after.head;
    let told = |entry: &Entry| match entry.codes.as_slice() {
        [code] => stayed && (code == "??" || code.starts_with(' ') || code.ends_with(' ')),
        _ => false,
    };
    let new = after
        .files
        .iter()
        .filter(|(path, entry)| !before.files.contains_key(*path) && !told(entry));
    let new = new.map(|(path, entry)| (path.as_str(), &entry.state));
    let unchanged = unchanged(&new.collect::<Vec<_>>());
    let paths: BTreeSet<&String> = before.files.keys().chain(after.files.keys()).collect();
    let (mut changed, mut unsure) = (Vec::new(), Vec::new());
    for path in paths {
        let (differs, sure) = match (before.files.get(path), after.files.get(path)) {
            (Some(old), Some(new)) => (old.state != new.state, true),
            (Some(old), None) => (current(path).ok_or(UNVERSIONED)? != old.state, stayed),
            (None, Some(new)) if before.warned && new.is_not_in_head() => (true, false),
            (None, Some(new)) => match unchanged.get(path) {
                Some(same) => (!same, true),
                None => (true, told(new)),
            },
            (None, None) => (false, true),
        };
        if differs {
            changed.push(path.clone());
        }
        if differs && !sure {
            unsure.push(path.clone());
        }
    }
    Ok((changed, unsure))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn git(root: &Path, args: &[&str]) -> Vec<u8> {
        let mut command = std::process::Command::new("git");
        command.arg("-C").arg(root);
        command.args(["-c", "user.name=t", "-c", "user.email=t@t"]);
        command.args(["-c", "core.hooksPath=/dev/null"]).args(args);
        command.output().unwrap().stdout
    }

    /// What two more Git commands said before one listing gave both.
    fn agrees(root: &Path) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(20);
        let state = root.parent().unwrap().join("state");
        fs::create_dir_all(&state).unwrap();
        let found = snapshot(&state, root, deadline).unwrap();
        let head = git(root, &["rev-parse", "-q", "--verify", "HEAD^{commit}"]);
        let head = String::from_utf8(head).unwrap().trim().to_owned();
        assert_eq!(found.head.clone().unwrap_or_default(), head);
        let listing = git(
            root,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=all",
                "--no-renames",
            ],
        );
        let listing = String::from_utf8(listing).unwrap();
        let mut files: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for entry in listing.split('\0').filter(|entry| !entry.is_empty()) {
            if !entry.ends_with('/') {
                files.entry(&entry[3..]).or_default().push(&entry[..2]);
            }
        }
        let ours: BTreeMap<&str, Vec<&str>> = found
            .files
            .iter()
            .map(|(path, entry)| {
                let codes = entry.codes.iter().map(String::as_str).collect();
                (path.as_str(), codes)
            })
            .collect();
        assert_eq!(ours, files);
        found
    }

    #[test]
    fn one_listing_says_what_three_git_commands_said() {
        let base = std::env::temp_dir().join(format!("ls-snap-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let base = fs::canonicalize(&base).unwrap();
        let root = base.join("work");
        git(&base, &["init", "-q", "-b", "main", "work"]);
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        write("new.txt", "1");
        assert_eq!(agrees(&root).head, None);
        fs::create_dir(root.join("a dir")).unwrap();
        for name in [
            "a dir/kept é.txt",
            "staged",
            "both",
            "gone",
            "unstaged",
            "back",
        ] {
            write(name, "1\n");
        }
        git(&root, &["add", "."]);
        assert_eq!(agrees(&root).head, None);
        git(&root, &["commit", "-qm", "one"]);
        assert!(agrees(&root).files.is_empty());

        write("a dir/kept é.txt", "2\n");
        write("staged", "2\n");
        write("both", "2\n");
        git(&root, &["add", "staged", "both"]);
        write("both", "3\n");
        git(&root, &["rm", "-q", "gone", "--cached", "back"]);
        fs::remove_file(root.join("unstaged")).unwrap();
        write("? odd", "1");
        write("intended", "1");
        git(&root, &["add", "-N", "intended"]);
        git(&root, &["init", "-q", "nested"]);
        git(&root, &["config", "status.showStash", "true"]);
        git(&root, &["config", "status.renames", "copies"]);
        let mixed = agrees(&root);
        assert_eq!(mixed.files["back"].codes, ["D ", "??"]);
        assert_eq!(mixed.files["both"].codes, ["MM"]);
        assert!(mixed.files.contains_key("a dir/kept é.txt"));
        assert_eq!(mixed.branch.as_deref(), Some("refs/heads/main"));

        git(&root, &["reset", "-q", "--hard"]);
        git(&root, &["clean", "-qfd"]);
        write("staged", "3\n");
        git(&root, &["stash", "-q"]);
        agrees(&root);
        git(&root, &["switch", "-qc", "side"]);
        write("both", "side\n");
        git(&root, &["commit", "-qam", "side"]);
        git(&root, &["switch", "-q", "main"]);
        write("both", "main\n");
        git(&root, &["commit", "-qam", "main"]);
        git(&root, &["branch", "-q", "--set-upstream-to=side"]);
        assert!(!agrees(&root).in_progress);
        git(&root, &["merge", "-q", "side"]);
        let conflicted = agrees(&root);
        assert!(conflicted.in_progress);
        assert_eq!(conflicted.files["both"].codes, ["UU"]);
        git(&root, &["merge", "--abort"]);

        let linked = base.join("linked");
        git(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                linked.to_str().unwrap(),
            ],
        );
        fs::write(linked.join("only here"), "1").unwrap();
        let linked = agrees(&linked);
        assert_eq!(linked.branch, None);
        assert_eq!(linked.files.len(), 1);
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(snapshot(&base, &root.join("a dir"), deadline).is_err());
        assert!(snapshot(&base, &base, deadline).is_err());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_listing_that_is_not_whole_is_refused() {
        for listing in [
            "",
            "? a\0",
            "# branch.oid abc\x001 M. N... 1 2 3 x y\0",
            "# branch.oid abc\x002 R. rest\0",
            "# branch.oid abc\0torn\0",
        ] {
            assert!(parse_status(listing.as_bytes()).is_err(), "{listing:?}");
        }
    }
}
