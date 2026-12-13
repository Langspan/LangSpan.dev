//! Evidence from the parent-owned Codex app-server connection. Stored only for
//! the active job. The worker cannot supply these records in a commit request.
use super::worker_commit_native::required;
use crate::{Error, ownership::commit_mine::git_safe};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Instant,
};

const MAX_EVIDENCE: usize = 4 << 20;
const MAX_FILE: usize = 512 << 10;
const MAX_ITEMS: usize = 1024;

pub(super) struct NativeEvidence {
    root: PathBuf,
    thread: String,
    turn: String,
    seen: BTreeSet<String>,
    paths: BTreeMap<String, Vec<(String, String)>>,
    stored: usize,
    invalid: bool,
}

impl NativeEvidence {
    pub(super) fn new(root: PathBuf, thread: String, turn: String) -> Self {
        Self {
            root,
            thread,
            turn,
            seen: BTreeSet::new(),
            paths: BTreeMap::new(),
            stored: 0,
            invalid: false,
        }
    }

    pub(super) fn bind_turn(&mut self, turn: String) -> Result<(), Error> {
        if !self.turn.is_empty() || turn.is_empty() {
            return Err("native turn already bound or missing".into());
        }
        self.turn = turn;
        Ok(())
    }
    /// Only the dedicated reader for this child's stdio may call this.
    pub(super) fn completed_item(&mut self, params: &Value) -> Result<(), Error> {
        let item = required(params, "item")?;
        if required(item, "type")? != "fileChange" {
            return Ok(());
        }
        if self.invalid {
            return Err("native worker evidence is unavailable".into());
        }
        let result = self.record(params, item);
        if result.is_err() {
            self.invalid = true;
        }
        result
    }

    fn record(&mut self, params: &Value, item: &Value) -> Result<(), Error> {
        if required(params, "threadId")?.as_str() != Some(self.thread.as_str())
            || required(params, "turnId")?.as_str() != Some(self.turn.as_str())
            || required(item, "status")? != "completed"
        {
            return Err("incomplete file change or mismatched native turn".into());
        }
        let id = required(item, "id")?
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256)
            .ok_or("missing native file-change ID")?;
        if self.seen.len() >= MAX_ITEMS || !self.seen.insert(id.to_string()) {
            return Err("duplicate native file change or evidence limit reached".into());
        }
        for change in required(item, "changes")?
            .as_array()
            .ok_or("native file-change list missing")?
        {
            let path = Path::new(
                required(change, "path")?
                    .as_str()
                    .ok_or("native file-change path missing")?,
            );
            let rel = if path.is_absolute() {
                path.strip_prefix(&self.root)
                    .map_err(|_| "native path outside checkout")?
            } else {
                path
            };
            if rel.components().any(|c| !matches!(c, std::path::Component::Normal(n) if !n.as_encoded_bytes().eq_ignore_ascii_case(b".git"))) {
                return Err("invalid native file-change path".into());
            }
            let rel = rel
                .to_str()
                .filter(|p| !p.is_empty() && p.len() <= 1024)
                .ok_or("invalid native file-change path")?;
            let kind = required(change, "kind")?;
            let action = required(kind, "type")?
                .as_str()
                .ok_or("native action missing")?;
            if !matches!(action, "add" | "update" | "delete")
                || kind.get("move_path").is_some_and(|value| !value.is_null())
                || kind.get("movePath").is_some_and(|value| !value.is_null())
            {
                return Err("native file operation requires manual verification".into());
            }
            let diff = required(change, "diff")?
                .as_str()
                .ok_or("native file contents missing")?;
            self.stored = self
                .stored
                .saturating_add(diff.len() + rel.len() + action.len() + 1);
            if diff.len() > MAX_FILE || self.stored > MAX_EVIDENCE {
                return Err("native evidence exceeds the job's size limit".into());
            }
            self.paths
                .entry(rel.to_owned())
                .or_default()
                .push((action.to_owned(), diff.to_owned()));
        }
        Ok(())
    }

    pub(super) fn verify_tree(
        &self,
        head: &str,
        tree: &str,
        paths: &[String],
        prefix: &[String],
        deadline: Instant,
    ) -> Result<(), Error> {
        if self.invalid {
            return Err("native worker evidence is unavailable".into());
        }
        let listed = git_safe(
            &self.root,
            prefix,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--name-only",
                "-z",
                head,
                tree,
                "--",
            ],
            None,
            deadline,
            1 << 20,
        )?;
        let changed: BTreeSet<_> = listed
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .collect();
        if changed != paths.iter().map(|p| p.as_bytes()).collect() {
            return Err("proposed tree changed files outside the verified plan".into());
        }
        for path in paths {
            let before = tree_file(&self.root, head, path, prefix, deadline)?;
            let expected = self.expected(path, before)?;
            let after = tree_file(&self.root, tree, path, prefix, deadline)?;
            if expected != after {
                return Err(format!(
                    "proposed contents differ from the native worker edits at {path}"
                )
                .into());
            }
        }
        Ok(())
    }

    fn expected(
        &self,
        path: &str,
        before: Option<(String, String)>,
    ) -> Result<Option<(String, String)>, Error> {
        let changes = self
            .paths
            .get(path)
            .ok_or_else(|| format!("no completed native edit for {path}"))?;
        let mut expected = before;
        for (action, diff) in changes {
            expected = match (action.as_str(), expected) {
                ("add", None) => Some(("100644".into(), diff.clone())),
                ("delete", Some((_, contents))) if contents == *diff => None,
                ("update", Some((mode, contents))) => Some((
                    mode,
                    apply_update(&contents, diff)
                        .ok_or_else(|| format!("native edit has a different preimage at {path}"))?,
                )),
                _ => {
                    return Err(format!(
                        "native file operation has a different preimage at {path}"
                    )
                    .into());
                }
            };
        }
        Ok(expected)
    }

    /// Feed the existing ownership planner only the changes observed on the native
    /// stream. Pre-existing journal entries still protect other sessions' work.
    pub(super) fn observed_entry(
        &self,
        session: &str,
        head: &str,
        path: &str,
        prefix: &[String],
        deadline: Instant,
    ) -> Result<Option<crate::ownership::journal::Entry>, Error> {
        if self.invalid || session != format!("codex.{}", self.thread) {
            return Err("native session binding is unavailable".into());
        }
        if !self.paths.contains_key(path) {
            return Ok(None);
        }
        let before = tree_file(&self.root, head, path, prefix, deadline)?;
        let after = self.expected(path, before.clone())?;
        let old = before
            .as_ref()
            .map_or(b"".as_slice(), |(_, text)| text.as_bytes());
        let new = after
            .as_ref()
            .map_or(b"".as_slice(), |(_, text)| text.as_bytes());
        let state = match &after {
            None => langspan_core::FileState::Missing,
            Some(_) => langspan_core::FileState::Present {
                digest: crate::ids::sha256::hex(&crate::ids::sha256::digest(new)),
                kind: langspan_core::FileKind::Regular,
            },
        };
        Ok(Some(crate::ownership::journal::Entry {
            session_id: session.into(),
            path: path.into(),
            at_ms: crate::time::clock::BootMs::now().as_millis(),
            after: state,
            lines: crate::regions::line_keys::diff_lines(old, new),
            partial: before.is_some() && after.is_some(),
            adopted_from: None,
        }))
    }

    pub(super) fn committed(&mut self, paths: &[String]) {
        for path in paths {
            self.paths.remove(path);
        }
    }
}

fn tree_file(
    root: &Path,
    rev: &str,
    path: &str,
    prefix: &[String],
    deadline: Instant,
) -> Result<Option<(String, String)>, Error> {
    let spec = format!(":(literal){path}");
    let entry = git_safe(
        root,
        prefix,
        &["ls-tree", "-z", "--full-tree", rev, "--", &spec],
        None,
        deadline,
        4096,
    )?;
    if entry.is_empty() {
        return Ok(None);
    }
    let (header, actual) = entry
        .strip_suffix(&[0])
        .and_then(|row| std::str::from_utf8(row).ok())
        .and_then(|row| row.split_once('\t'))
        .ok_or("invalid Git tree entry")?;
    let mut fields = header.split(' ');
    let mode = fields.next().ok_or("missing mode")?;
    if !matches!(mode, "100644" | "100755") || fields.next() != Some("blob") || actual != path {
        return Err("native verification requires a regular text file".into());
    }
    let hash = fields.next().ok_or("missing blob")?;
    let bytes = git_safe(
        root,
        prefix,
        &["cat-file", "blob", hash],
        None,
        deadline,
        MAX_FILE,
    )?;
    Ok(Some((
        mode.into(),
        String::from_utf8(bytes).map_err(|_| "native verification requires UTF-8 contents")?,
    )))
}
/// Apply the native host's update to the exact input positions it reported.
/// An earlier peer insertion may shift a hunk and require a manual commit.
fn apply_update(before: &str, diff: &str) -> Option<String> {
    let source: Vec<_> = before.split_inclusive('\n').collect();
    let mut lines = diff.split_inclusive('\n').peekable();
    let mut result = String::new();
    let mut cursor = 0;
    let mut emitted: usize = 0;
    let mut changed = false;
    while let Some(header) = lines.next() {
        let header = header.strip_prefix("@@ -")?.split_once(" @@")?.0;
        let (old, new) = header.split_once(" +")?;
        let (start, old_count) = range(old)?;
        let (target, new_count) = range(new)?;
        let gap = source.get(cursor..start)?;
        if emitted.checked_add(gap.len())? != target {
            return None;
        }
        for line in gap {
            result.push_str(line);
        }
        cursor = start;
        emitted = target;
        let mut consumed = 0;
        let mut produced = 0;
        while lines.peek().is_some_and(|line| !line.starts_with("@@ ")) {
            let line = lines.next()?;
            let (op, mut payload) = line.split_at_checked(1)?;
            if lines
                .peek()
                .is_some_and(|s| s.trim_end_matches('\n') == "\\ No newline at end of file")
            {
                lines.next();
                payload = payload.strip_suffix('\n')?;
            }
            if op != "+" {
                if *source.get(cursor)? != payload {
                    return None;
                }
                cursor += 1;
                consumed += 1;
            }
            match op {
                " " | "+" => {
                    result.push_str(payload);
                    produced += 1;
                }
                "-" => {}
                _ => return None,
            }
            changed |= op != " ";
        }
        if consumed != old_count || produced != new_count {
            return None;
        }
        emitted = emitted.checked_add(produced)?;
    }
    for line in source.get(cursor..)? {
        result.push_str(line);
    }
    changed.then_some(result)
}

/// A nonempty range starts on a one-based line; an empty range starts just
/// after its anchor, including zero for an insertion before the first line.
fn range(value: &str) -> Option<(usize, usize)> {
    let (start, count) = value.split_once(',').unwrap_or((value, "1"));
    let start: usize = start.parse().ok()?;
    let count: usize = count.parse().ok()?;
    Some((
        if count == 0 {
            start
        } else {
            start.checked_sub(1)?
        },
        count,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_each_hunk_only_at_its_verified_occurrence() {
        let original = "same\nkeep\nsame\nmore\nlast\n";
        let patch = "@@ -3,2 +3,2 @@\n-same\n+worker\n more\n@@ -5 +5,2 @@\n last\n+end\n";
        assert_eq!(
            apply_update(original, patch).as_deref(),
            Some("same\nkeep\nworker\nmore\nlast\nend\n")
        );
        assert_eq!(apply_update("same\nkeep\npeer\nmore\nlast\n", patch), None);
        assert_eq!(apply_update(original, &patch.replace("+3,2", "+1,2")), None);
        assert_eq!(apply_update(original, &patch.replace("-3,2", "-3,4")), None);
    }

    #[test]
    fn handles_empty_ranges_and_last_lines_without_a_newline() {
        assert_eq!(
            apply_update("", "@@ -0,0 +1 @@\n+new\n").as_deref(),
            Some("new\n")
        );
        let patch =
            "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
        assert_eq!(apply_update("old", patch).as_deref(), Some("new"));
        assert_eq!(apply_update("old\n", patch), None);
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;
    use serde_json::json;
    use std::{fs, process::Command, time::Duration};

    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn verifies_exact_tree_contents_and_refuses_an_unobserved_file_or_line() {
        let root = std::env::temp_dir().join(format!(
            "langspan-evidence-{}",
            super::super::worker_commit_channel::random_token().unwrap()
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        git(&root, &["init", "-q"]);
        fs::write(root.join("a.txt"), "same\nx\nsame\n").unwrap();
        git(&root, &["add", "a.txt"]);
        git(
            &root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "base",
            ],
        );
        let mut source = NativeEvidence::new(root.clone(), "thread".into(), "turn".into());
        let item = json!({"threadId":"thread","turnId":"turn","item":{"type":"fileChange","id":"patch1","status":"completed","changes":[{"path":root.join("a.txt"),"kind":{"type":"update"},"diff":"@@ -3 +3 @@\n-same\n+worker\n"}]}});
        source.completed_item(&item).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        fs::write(root.join("a.txt"), "same\nx\nworker\n").unwrap();
        git(&root, &["add", "a.txt"]);
        let tree = git(&root, &["write-tree"]);
        let paths = vec!["a.txt".into()];
        source
            .verify_tree("HEAD", &tree, &paths, &[], deadline)
            .unwrap();
        fs::write(root.join("a.txt"), "worker\nx\nsame\n").unwrap();
        git(&root, &["add", "a.txt"]);
        let misplaced = git(&root, &["write-tree"]);
        assert!(
            source
                .verify_tree("HEAD", &misplaced, &paths, &[], deadline)
                .is_err()
        );
        fs::write(root.join("a.txt"), "same\nx\nworker\n").unwrap();
        fs::write(root.join("peer.txt"), "peer\n").unwrap();
        git(&root, &["add", "."]);
        let extra = git(&root, &["write-tree"]);
        assert!(
            source
                .verify_tree("HEAD", &extra, &paths, &[], deadline)
                .is_err()
        );
        source.committed(&paths);
        assert!(
            source
                .verify_tree("HEAD", &tree, &paths, &[], deadline)
                .is_err()
        );
        assert!(
            source.completed_item(&item).is_err(),
            "replayed event must not credit a second request"
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
