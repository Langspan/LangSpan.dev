//! The untracked files of a checkout, and what shows that one came or went.

use super::{
    Indexed, Limits, Listing, Mode, NAMES_PER_CALL, check_deadline, git_records,
    memo::{Memo, Seen, Watched, never, stamp_below, unmoved},
    path_text, status,
};
use crate::git::GitError;
use rustix::fd::OwnedFd;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    time::Instant,
};

const MANY_DIRECTORIES: usize = 512;
const MANY_NAMES: usize = 2048;

#[derive(Default)]
pub(super) struct Tree {
    pub(super) directories: BTreeMap<String, Seen>,
    decisive: Watched,
    /// Folders with a `.git` of their own, each with a `/` at its end.
    inner: Vec<String>,
    pub(super) untracked: BTreeSet<String>,
    /// Whether this is one answer of Git, with nothing put in or taken out.
    pub(super) whole: bool,
    /// Whether the index spells a folder otherwise than the disk does. Git
    /// then answers about single paths otherwise than about the whole tree.
    pub(super) respelled: bool,
    pub(super) reported: BTreeSet<String>,
}

pub(super) struct Asker<'a> {
    pub(super) root: &'a Path,
    pub(super) folder: &'a OwnedFd,
    pub(super) deadline: Instant,
    pub(super) limits: Limits,
}

impl Asker<'_> {
    fn untracked(&self, only: &[&str], found: &mut BTreeSet<String>) -> Result<(), GitError> {
        let mut arguments = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
        arguments.extend(only);
        git_records(self.root, &arguments, self.deadline, self.limits, |path| {
            found.insert(path_text(path)?);
            Ok(())
        })
    }

    fn ignored(
        &self,
        only: &[&str],
        reported: &mut BTreeSet<String>,
    ) -> Result<HashSet<Vec<u8>>, GitError> {
        let mut ignored = HashSet::new();
        status(
            self.root,
            &["--ignored=matching"],
            only,
            self.deadline,
            self.limits,
            |letters, path| {
                if letters != b"!! " {
                    reported.insert(path_text(path)?);
                } else if let Some(directory) = path.strip_suffix(b"/") {
                    ignored.insert(directory.to_vec());
                }
                Ok(())
            },
        )?;
        Ok(ignored)
    }
}

fn below(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_owned()
    } else {
        format!("{directory}/{name}")
    }
}

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn inside(directory: &str) -> (std::ops::Bound<String>, std::ops::Bound<String>) {
    use std::ops::Bound::{Excluded, Unbounded};
    if directory.is_empty() {
        (Unbounded, Unbounded)
    } else {
        (
            Excluded(format!("{directory}/")),
            Excluded(format!("{directory}0")),
        )
    }
}

impl Tree {
    pub(super) fn holds(&self) -> bool {
        unmoved(&self.decisive)
    }

    /// Ask Git about the whole tree. The untracked files are asked last, when
    /// every directory they could appear in has been stamped.
    pub(super) fn whole(memo: &Memo, asker: &Asker<'_>) -> Result<Self, GitError> {
        let mut tree = Self::default();
        let ignored = asker.ignored(&[], &mut tree.reported)?;
        let mut walked = BTreeMap::new();
        tree.walk(memo, asker, vec![String::new()], &ignored, &mut walked)?;
        tree.directories = walked;
        asker.untracked(&[], &mut tree.untracked)?;
        tree.whole = true;
        Ok(tree)
    }

    /// Stamp every directory from `waiting` down that is not ignored. One that
    /// is not ignored and holds only ignored files counts too: another file
    /// may come to it. A repository inside is walked as well, since whether
    /// Git looks there depends on that repository being whole.
    /// The caller keeps `walked` only once Git has said what is untracked there:
    /// a folder that is known is not asked about again.
    fn walk(
        &mut self,
        memo: &Memo,
        asker: &Asker<'_>,
        mut waiting: Vec<String>,
        ignored: &HashSet<Vec<u8>>,
        walked: &mut BTreeMap<String, Seen>,
    ) -> Result<(), GitError> {
        while let Some(directory) = waiting.pop() {
            check_deadline(asker.deadline)?;
            let seen = memo.seen(stamp_below(asker.folder, &directory));
            let Ok(entries) = std::fs::read_dir(asker.root.join(&directory)) else {
                self.decisive.push(never(asker.root));
                continue;
            };
            for entry in entries {
                let Ok((entry, kind)) = entry.and_then(|entry| {
                    let kind = entry.file_type()?;
                    Ok((entry, kind))
                }) else {
                    self.decisive.push(never(asker.root));
                    continue;
                };
                let name = entry.file_name();
                if name == ".git" {
                    if !directory.is_empty() {
                        let paths = nested(&entry.path()).into();
                        self.decisive.extend(memo.watch(paths));
                        self.inner.push(format!("{directory}/"));
                    }
                } else if name == ".gitignore" {
                    self.decisive.extend(memo.watch(vec![entry.path()]));
                } else if kind.is_dir() {
                    match name.to_str().map(|name| below(&directory, name)) {
                        Some(path) if ignored.contains(path.as_bytes()) => {}
                        Some(path) => waiting.push(path),
                        None => self.decisive.push(never(asker.root)),
                    }
                }
            }
            walked.insert(directory, seen);
        }
        Ok(())
    }

    /// Whether `path` is below a repository inside this one. Git answers about
    /// single paths there otherwise than about the whole tree.
    fn in_another(&self, path: &str) -> bool {
        self.inner.iter().any(|inner| path.starts_with(inner))
    }

    fn distrust(&mut self, directory: &str) {
        if let Some(seen) = self.directories.get_mut(directory) {
            seen.trusted = false;
        }
    }

    pub(super) fn reindex(&mut self, old: &Listing, new: &Listing) -> bool {
        if self.respelled {
            return false;
        }
        let decisive = |path: &str, indexed: Option<&Indexed>| {
            indexed.is_some_and(|indexed| {
                indexed.entry.mode == Mode::Gitlink
                    || indexed.skip_worktree && path.ends_with(".gitignore")
            })
        };
        let moved = |from: &Listing, to: &Listing| {
            let mut paths = from.index.keys();
            paths.any(|path| self.in_another(path) && !to.index.contains_key(path))
        };
        if !self.inner.is_empty() && (moved(old, new) || moved(new, old)) {
            return false;
        }
        for (path, indexed) in &new.index {
            let before = old.index.get(path);
            if before.is_none() && !self.untracked.remove(path) {
                self.distrust(parent(path));
            }
            if before != Some(indexed) && (decisive(path, Some(indexed)) || decisive(path, before))
            {
                return false;
            }
        }
        for (path, indexed) in &old.index {
            if !new.index.contains_key(path) {
                if decisive(path, Some(indexed)) {
                    return false;
                }
                self.distrust(parent(path));
            }
        }
        true
    }

    pub(super) fn refresh(
        &mut self,
        memo: &Memo,
        listing: &Listing,
        asker: &Asker<'_>,
    ) -> Result<Option<bool>, GitError> {
        let moved: Vec<_> = self
            .directories
            .iter()
            .filter_map(|(path, seen)| {
                let now = stamp_below(asker.folder, path);
                (!seen.still(now)).then(|| (path.clone(), now))
            })
            .collect();
        if moved.is_empty() {
            return Ok(Some(false));
        }
        let another = |(path, _): &(String, _)| self.in_another(&format!("{path}/"));
        if moved.len() > MANY_DIRECTORIES || self.respelled || moved.iter().any(another) {
            return Ok(None);
        }
        self.whole = false;
        let mut ask = Vec::new();
        let (count, untracked) = (self.directories.len(), self.untracked.clone());
        let mut folders = Vec::new();
        let mut looked = Vec::new();
        for (directory, now) in moved {
            if !now.is_some_and(|now| now.is_directory()) {
                let under = format!("{directory}/");
                self.directories
                    .retain(|path, _| *path != directory && !path.starts_with(&under));
                self.untracked.retain(|path| !path.starts_with(&under));
            } else if self.names(asker, listing, &directory, &mut folders, &mut ask)? {
                looked.push((directory, memo.seen(now)));
            } else {
                return Ok(None);
            }
        }
        if ask.len() > MANY_NAMES {
            return Ok(None);
        }
        let mut walked = BTreeMap::new();
        for only in folders.chunks(NAMES_PER_CALL) {
            let only: Vec<&str> = only.iter().map(String::as_str).collect();
            let ignored = asker.ignored(&only, &mut BTreeSet::new())?;
            let start = only
                .iter()
                .filter(|path| !ignored.contains(path.as_bytes()))
                .map(|path| (*path).to_owned())
                .collect();
            self.walk(memo, asker, start, &ignored, &mut walked)?;
        }
        for only in ask.chunks(NAMES_PER_CALL) {
            let only: Vec<&str> = only.iter().map(String::as_str).collect();
            asker.untracked(&only, &mut self.untracked)?;
        }
        self.directories.append(&mut walked);
        for (directory, seen) in looked {
            if let Some(held) = self.directories.get_mut(&directory) {
                *held = seen;
            }
        }
        Ok(Some(
            count != self.directories.len() || !folders.is_empty() || untracked != self.untracked,
        ))
    }

    fn names(
        &mut self,
        asker: &Asker<'_>,
        listing: &Listing,
        directory: &str,
        folders: &mut Vec<String>,
        ask: &mut Vec<String>,
    ) -> Result<bool, GitError> {
        let mut found = HashMap::new();
        let Ok(entries) = std::fs::read_dir(asker.root.join(directory)) else {
            return Ok(false);
        };
        for entry in entries {
            check_deadline(asker.deadline)?;
            let Ok((entry, kind)) = entry.and_then(|entry| {
                let kind = entry.file_type()?;
                Ok((entry, kind))
            }) else {
                return Ok(false);
            };
            let name = entry.file_name();
            let decisive = name == ".gitignore" || name == ".git" && !directory.is_empty();
            if decisive && !self.decisive.iter().any(|(path, _)| *path == entry.path()) {
                return Ok(false);
            }
            if name == ".git" {
                continue;
            }
            let Some(name) = name.to_str() else {
                return Ok(false);
            };
            found.insert(below(directory, name), kind.is_dir());
        }
        let gone: Vec<_> = self
            .untracked
            .range(inside(directory))
            .filter(|path| {
                let name = path.strip_suffix('/');
                parent(name.unwrap_or(path)) == directory
                    && name.is_none_or(|name| found.get(name) != Some(&true))
            })
            .cloned()
            .collect();
        for path in gone {
            self.untracked.remove(&path);
        }
        let renamed: Vec<_> = self
            .directories
            .range(inside(directory))
            .map(|(path, _)| path)
            .filter(|path| !path.is_empty() && parent(path) == directory)
            .filter(|path| !found.contains_key(*path))
            .map(|path| format!("{path}/"))
            .collect();
        for under in renamed {
            self.directories
                .retain(|path, _| !format!("{path}/").starts_with(&under));
            self.untracked.retain(|path| !path.starts_with(&under));
        }
        for (path, folder) in found {
            let known = if folder {
                self.directories.contains_key(&path)
            } else {
                listing.index.contains_key(&path)
            };
            if !known {
                if folder {
                    folders.push(path.clone());
                }
                ask.push(path);
            }
        }
        Ok(true)
    }
}

fn nested(dot_git: &Path) -> [PathBuf; 2] {
    let named = std::fs::read_to_string(dot_git).unwrap_or_default();
    let head = match (named.strip_prefix("gitdir:"), dot_git.parent()) {
        (Some(target), Some(beside)) => beside.join(target.trim()).join("HEAD"),
        _ => dot_git.join("HEAD"),
    };
    [dot_git.to_path_buf(), head]
}
