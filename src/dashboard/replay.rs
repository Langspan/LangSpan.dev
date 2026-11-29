//! `GET /api/replay` (issue #495): two benchmark run records of one task,
//! one per arm, read from the results directory the person named with
//! `langspan dashboard --replay DIR`. The page's replay model
//! (`dashboard-replay.js`) judges them; this reads only. A record is data
//! from disk: it is size-bounded, parsed as JSON and passed on untouched.

use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// A run record is a few kilobytes; one over this is not one.
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;
/// Directories read: the one named and this many of its subdirectories.
const MAX_DIRS: usize = 200;

/// The newest record of each arm, preferring a pair of one task (same
/// family, seed and session count), from `dir/record.json` and
/// `dir/*/record.json`. Always an object: `available` says whether a pair
/// was found, and `error` what to do when it was not.
pub(super) fn read(dir: &Path) -> Value {
    let mut paths: Vec<PathBuf> = vec![dir.join("record.json")];
    match fs::read_dir(dir) {
        Ok(entries) => {
            let mut subdirs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            subdirs.sort();
            paths.extend(
                subdirs
                    .into_iter()
                    .take(MAX_DIRS)
                    .map(|d| d.join("record.json")),
            );
        }
        Err(error) => return unavailable(format!("cannot read {}: {error}", dir.display())),
    }
    let records: Vec<Value> = paths.iter().filter_map(|path| load(path)).collect();
    let arm = |arm: &str| -> Vec<&Value> {
        let mut found: Vec<&Value> = records
            .iter()
            .filter(|r| r.get("arm").and_then(Value::as_str) == Some(arm))
            .collect();
        // Newest first; an RFC 3339 UTC time sorts as text.
        found.sort_by(|a, b| text(b, "started_at").cmp(text(a, "started_at")));
        found
    };
    let (worktrees, langspan) = (arm("worktrees"), arm("langspan"));
    let same_task = |a: &Value, b: &Value| {
        ["family", "seed", "sessions"]
            .iter()
            .all(|key| a.get(key) == b.get(key))
    };
    let pair = langspan
        .iter()
        .find_map(|l| worktrees.iter().find(|w| same_task(w, l)).map(|w| (*w, *l)))
        .or_else(|| {
            worktrees
                .first()
                .zip(langspan.first())
                .map(|(w, l)| (*w, *l))
        });
    match pair {
        Some((w, l)) => json!({"available": true, "worktrees": w, "langspan": l}),
        None => unavailable(format!(
            "{} holds no pair of run records, one for the worktrees arm and one for the langspan arm \
             (each a record.json the benchmark driver wrote); point --replay at the driver's --output \
             directory, or at a directory of such runs",
            dir.display()
        )),
    }
}

fn unavailable(error: String) -> Value {
    json!({"available": false, "error": error})
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The record at `path`, or `None` when there is no file, it is too large,
/// or it is not a JSON object.
fn load(path: &Path) -> Option<Value> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return None;
    }
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, name: &str, record: &Value) {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("record.json"), record.to_string()).unwrap();
    }

    fn rec(arm: &str, seed: u64, at: &str) -> Value {
        json!({"arm": arm, "family": "discovered_change", "seed": seed, "sessions": 2, "started_at": at})
    }

    #[test]
    fn it_pairs_the_newest_runs_of_one_task_and_says_what_to_do_without_a_pair() {
        let root = std::env::temp_dir().join(format!("langspan-replay-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // Nothing yet: the answer names the fix.
        let empty = read(&root);
        assert_eq!(empty["available"], false);
        assert!(text(&empty, "error").contains("--replay"));
        write(&root, "a", &rec("worktrees", 1, "2026-11-01T00:00:00Z"));
        write(&root, "b", &rec("langspan", 1, "2026-11-01T00:05:00Z"));
        // A newer run of another seed pairs with nothing, so the older pair wins.
        write(&root, "c", &rec("worktrees", 9, "2026-11-02T00:00:00Z"));
        write(&root, "d", &rec("langspan", 1, "2026-11-03T00:00:00Z"));
        fs::write(root.join("e"), "not a directory").unwrap();
        let got = read(&root);
        assert_eq!(got["available"], true);
        assert_eq!(got["worktrees"]["seed"], 1);
        assert_eq!(got["langspan"]["started_at"], "2026-11-03T00:00:00Z");
        let _ = fs::remove_dir_all(&root);
    }
}
