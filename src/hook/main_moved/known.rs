//! That a session was told all there is of the target, and the files that would
//! show a move: while none of them did, a prompt starts no Git process.
use super::super::held_once;
use crate::git::{
    observer::memo::{Stamp, stamp_of},
    own_checkout,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const FOLDER: &str = "main-moved";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REFS: usize = 32;
pub(super) const EVERY_SESSION: &str = "";

pub(super) type Stamps = BTreeMap<PathBuf, Option<Stamp>>;

/// The files that decide what each ref in question points to. `None`: only Git knows.
pub(super) fn ref_stamps(root: &Path, others: &[String]) -> Option<Stamps> {
    let (own, common) = own_checkout::own_and_shared_git_dirs(root)?;
    let mut stamps: Stamps = [
        own.join("commondir"),
        own.join("reftable/tables.list"),
        common.join("reftable/tables.list"),
        common.join("config"),
        common.join("packed-refs"),
        common.join("shallow"),
    ]
    .into_iter()
    .map(|path| (path.clone(), stamp_of(&path)))
    .collect();
    if own != root.join(".git") {
        stamps.insert(root.join(".git"), stamp_of(&root.join(".git")));
    }
    let has_tables = common.join("reftable/tables.list").is_file();
    let named = super::TARGETS
        .into_iter()
        .chain(others.iter().map(String::as_str));
    let mut refs: Vec<PathBuf> = named.map(|name| common.join(name)).collect();
    refs.push(own.join("HEAD"));
    while let Some(path) = refs.pop() {
        let stamp = stamp_of(&path);
        if path.is_symlink() || stamps.len() > MAX_REFS {
            return None;
        }
        if stamps.insert(path.clone(), stamp).is_some() || !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).ok()?;
        if let Some(name) = text.strip_prefix("ref:").map(str::trim) {
            let shared = ["refs/heads/", "refs/remotes/"];
            let elsewhere = name == "refs/heads/.invalid" && !has_tables;
            if elsewhere || !shared.iter().any(|kind| name.starts_with(kind)) {
                return None;
            }
            refs.extend([common.join(name), own.join(name)]);
        }
    }
    Some(stamps)
}

fn stand(stamps: &Stamps) -> bool {
    stamps.iter().all(|(path, stamp)| stamp_of(path) == *stamp)
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Known {
    refs: Stamps,
    changed: BTreeSet<String>,
    changed_and_mine: Stamps,
}

impl Known {
    /// `None` as well where a file changed so lately that its next change may show nothing.
    pub(super) fn new(
        root: &Path,
        refs: Stamps,
        (changed, own): (BTreeSet<String>, &[String]),
        now_ms: u64,
    ) -> Option<Self> {
        let files = own.iter().map(|path| root.join(path));
        let own: Stamps = files.map(|path| (path.clone(), stamp_of(&path))).collect();
        let mut all = refs.values().chain(own.values()).flatten();
        all.all(|stamp| stamp.is_settled(now_ms)).then_some(Self {
            refs,
            changed,
            changed_and_mine: own,
        })
    }

    pub(super) fn read(state_dir: &Path, root: &Path, session_id: &str) -> Option<Self> {
        [session_id, EVERY_SESSION].into_iter().find_map(|told| {
            let path = held_once::mark_path(&state_dir.join(FOLDER), &key(root, told));
            let bytes = crate::fs::local::read_private(&path, MAX_BYTES).ok()??;
            let known: Self = serde_json::from_slice(&bytes).ok()?;
            stand(&known.refs).then_some(known)
        })
    }

    pub(super) fn is_all(&self, root: &Path, journaled: impl FnOnce() -> Vec<String>) -> bool {
        self.changed.is_empty()
            || stand(&self.changed_and_mine)
                && journaled()
                    .iter()
                    .filter(|path| self.changed.contains(*path))
                    .all(|path| self.changed_and_mine.contains_key(&root.join(path)))
    }

    pub(super) fn write(&self, state_dir: &Path, root: &Path, session_id: &str) {
        if let Ok(text) = serde_json::to_string(self) {
            let _ = held_once::mark(&state_dir.join(FOLDER), &[key(root, session_id)], &text);
        }
    }
}

fn key(root: &Path, session_id: &str) -> String {
    format!("{}\0{session_id}", root.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_remembered_while_a_second_move_could_look_like_the_first() {
        let file = std::env::temp_dir().join(format!("ls-known-{}", std::process::id()));
        std::fs::write(&file, "one").unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        let at = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
        let at = u64::try_from(at.as_millis()).unwrap();
        let refs = Stamps::from([(file.clone(), stamp_of(&file))]);
        let after = |ms| Known::new(Path::new("/"), refs.clone(), Default::default(), at + ms);
        assert!(after(3_000).is_none());
        assert!(after(3_010).is_some());
        std::fs::remove_file(file).unwrap();
    }
}
