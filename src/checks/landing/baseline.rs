//! A landing is refused only for gate failures it adds (issue #877). While
//! the integration branch itself fails a test, every landing's gate fails
//! too; refusing them all stops every agent, and splitting a batch to find
//! the breaking change blames each one in turn.
//!
//! The gate names its failures: `langspan land` sets
//! `LANGSPAN_GATE_FAILURES` to a file, and a gate that fails only on tests
//! writes their names there, one per line. When every name is one the base
//! commit fails too, the landing adds no failure and the check passes, with
//! the excused names in its log and its record's command. A failure the gate
//! does not name (an empty file, a build or lint error) is refused as
//! before: nothing about it can be compared.
//!
//! The base is asked once per commit: the gate runs on it in a checkout of
//! its own with `LANGSPAN_GATE_ONLY` naming the tests to run, and which of
//! them failed is kept in the state directory under the base commit's ID,
//! so the next landing on the same base runs nothing more.
//!
//! This is the gate's own result, apart from stop-the-line (`line`): a
//! promotion's recorded red still holds every landing that does not name it.

use crate::checks::integrate::{self, Ran};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The file the gate names its failures in.
pub(crate) const FAILURES: &str = "LANGSPAN_GATE_FAILURES";
/// The file naming the only tests to run, on the base.
pub(crate) const ONLY: &str = "LANGSPAN_GATE_ONLY";
/// Bounds on what a gate may name: names, and bytes in each.
const MAX_NAMES: usize = 1000;
const MAX_NAME_BYTES: usize = 512;
/// The base commits whose results are kept; older ones are removed.
const KEEP: usize = 64;
/// Making and removing the base's checkout.
const CHECKOUT_BUDGET: Duration = Duration::from_secs(120);

/// What one base commit is known to fail, of the names asked so far.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Known {
    asked: BTreeSet<String>,
    failing: BTreeSet<String>,
    /// The base failed in a way its gate could not name: nothing on it can
    /// be compared.
    unnamed: bool,
}

/// The failures a gate named in the file at `path`, one per line. `None`
/// when it named none, or more or longer names than the bounds allow: the
/// failure is then one it could not name.
pub(crate) fn named(path: &Path) -> Option<BTreeSet<String>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > MAX_NAMES * (MAX_NAME_BYTES + 1) {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    let names: BTreeSet<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let bounded = names.len() <= MAX_NAMES
        && names
            .iter()
            .all(|name| name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control));
    (!names.is_empty() && bounded).then_some(names)
}

/// An empty, owner-only file at `path` for the gate to write in.
pub(crate) fn empty(path: &Path) -> Result<(), crate::Error> {
    let file = crate::fs::local::private_file(path, true)?;
    file.set_len(0)?;
    Ok(())
}

/// For a check that compares with its base, an empty file beside its log
/// for the gate to name its failures in.
pub(super) fn failures_file(check: &super::Check) -> Result<Option<PathBuf>, crate::Error> {
    let (Some(log), true) = (&check.log, check.baseline) else {
        return Ok(None);
    };
    let path = log.with_extension("failures");
    empty(&path)?;
    Ok(Some(path))
}

fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join("land-gate-base")
}

/// Whether `base` fails every one of `names` too. The gate runs on `base`
/// for the names not asked about before, with its output added to `log`;
/// what it found is kept for the next landing on the same base. A run that
/// does not finish says nothing and is not kept.
pub(crate) fn base_fails_all(
    state_dir: &Path,
    root: &Path,
    base: &str,
    argv: &[String],
    limit: Duration,
    log: &File,
    names: &BTreeSet<String>,
) -> Result<bool, crate::Error> {
    if base.is_empty() || !base.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("the base {base:?} is not a commit ID").into());
    }
    let dir = directory(state_dir);
    crate::fs::local::private_directory(&dir)?;
    let kept = dir.join(format!("{base}.json"));
    let mut known: Known = match crate::fs::local::private_file(&kept, false) {
        Ok(file) => serde_json::from_reader(file).unwrap_or_else(|error| {
            if let Some(name) = crate::text::unknown_name(&error) {
                crate::text::log_line::log_json(&serde_json::json!({"level": "warn", "message": format!(
                    "{} was written by a newer LangSpan (`{name}` is unknown to this build); the base is asked again",
                    kept.display()
                )}));
            }
            Known::default()
        }),
        Err(_) => Known::default(),
    };
    let unasked: BTreeSet<String> = names.difference(&known.asked).cloned().collect();
    if !known.unnamed && !unasked.is_empty() {
        let only = dir.join(format!("{base}.only"));
        let failures = dir.join(format!("{base}.failures"));
        empty(&failures)?;
        let mut list = crate::fs::local::private_file(&only, true)?;
        list.set_len(0)?;
        for name in &unasked {
            writeln!(list, "{name}")?;
        }
        drop(list);
        let mut sink = log.try_clone()?;
        writeln!(
            sink,
            "\nlangspan: the gate failed on {} test(s); running them on the base, {base}, to learn which it fails too",
            names.len()
        )?;
        let env = [(FAILURES, failures.as_path()), (ONLY, only.as_path())];
        super::retention::check_floor(state_dir, None)?;
        let ran = integrate::with_checkout(root, base, Instant::now() + CHECKOUT_BUDGET, |dir| {
            integrate::run_command_logged(dir, argv, limit, log, &env).map(|(ran, _)| ran)
        })?;
        match ran {
            Ran::Exited(0) => {}
            Ran::Exited(_) => match named(&failures) {
                Some(failing) => known.failing.extend(failing),
                None => known.unnamed = true,
            },
            Ran::Unfinished => return Ok(false),
        }
        known.asked.extend(unasked);
        let mut file = crate::fs::local::private_file(&kept, true)?;
        file.set_len(0)?;
        serde_json::to_writer(&mut file, &known)?;
        prune(&dir);
    }
    Ok(!known.unnamed && names.is_subset(&known.failing))
}

/// How many named failures the base fails too, and how many its quarantine
/// lists, when those cover every one: the landing adds none. `None` when it
/// named none, or one the base passes and the quarantine does not list.
pub(super) fn excused(
    state_dir: &Path,
    root: &Path,
    target: &super::Target,
    merged: &crate::checks::integrate::Merged,
    check: &super::Check,
    failures: &Option<PathBuf>,
    quarantine: &super::quarantine::Quarantine,
) -> Result<Option<(usize, usize)>, crate::Error> {
    let (Some(failures), Some(log), Some(base)) = (failures, &check.log, merged.inputs.first())
    else {
        return Ok(None);
    };
    let Some(names) = named(failures) else {
        return Ok(None);
    };
    use std::io::{Seek, SeekFrom, Write};
    let quarantine_report = log.with_extension("quarantine");
    let log = crate::fs::local::private_file(log, true)?;
    let mut sink = &log;
    sink.seek(SeekFrom::End(0))?;
    for note in &quarantine.left_out {
        writeln!(sink, "\nlangspan: {note}")?;
    }
    let (listed, rest): (BTreeSet<String>, BTreeSet<String>) = names
        .into_iter()
        .partition(|name| quarantine.excused.contains_key(name));
    if !listed.is_empty() {
        let notes: Vec<_> = listed
            .iter()
            .filter_map(|name| {
                let entry = quarantine.excused.get(name)?;
                let name = crate::text::redact::redact(name);
                Some(format!(
                    "{name} (issue #{}, quarantined until {})",
                    entry.issue, entry.expires
                ))
            })
            .collect();
        for note in &notes {
            writeln!(sink, "  {note}")?;
        }
        crate::fs::local::replace_file(&quarantine_report, &serde_json::to_vec(&notes)?, true)?;
    }
    let limit = Duration::from_secs(check.timeout_s);
    if !rest.is_empty() {
        match super::full_result::diagnose(state_dir, root, target, base, &log) {
            Ok(true) => return Ok(None),
            Ok(false) => {}
            Err(error) => {
                writeln!(
                    sink,
                    "langspan: cannot compare the base's full check: {error}"
                )?;
                return Ok(None);
            }
        }
        if !base_fails_all(state_dir, root, base, &check.argv, limit, &log, &rest)? {
            return Ok(None);
        }
        writeln!(
            sink,
            "\nlangspan: the base, {base}, fails each of these too, so this landing adds no failure:"
        )?;
        for name in &rest {
            writeln!(sink, "  {name}")?;
        }
    }
    writeln!(sink, "langspan: the landing lands.")?;
    Ok(Some((rest.len(), listed.len())))
}

pub(super) fn short(oid: &str) -> &str {
    oid.get(..12).unwrap_or(oid)
}

/// Keep the newest `KEEP` base results, by modification time.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .collect();
    kept.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, path) in kept.into_iter().skip(KEEP) {
        for ext in ["json", "only", "failures"] {
            let _ = std::fs::remove_file(path.with_extension(ext));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file holding `text`, in a directory of this test's own.
    fn file(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ls-baseline-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("failures");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_gate_names_its_failures_one_per_line_and_an_empty_file_names_none() {
        let path = file(
            "named",
            "langspan::graph a\n\n  langspan::graph b \nlangspan::graph a\n",
        );
        let names: Vec<String> = named(&path).unwrap().into_iter().collect();
        assert_eq!(names, ["langspan::graph a", "langspan::graph b"]);
        for text in ["", "\n \n"] {
            let path = file("none", text);
            assert_eq!(named(&path), None, "{text:?}");
        }
        assert_eq!(named(Path::new("/nonexistent/failures")), None);
    }

    #[test]
    fn names_over_the_bounds_or_with_control_characters_name_nothing() {
        let long = "x".repeat(MAX_NAME_BYTES + 1);
        let many: String = (0..=MAX_NAMES).map(|n| format!("t{n}\n")).collect();
        for text in [long.as_str(), many.as_str(), "a\u{7}b\n"] {
            let path = file("bounds", text);
            assert_eq!(named(&path), None);
        }
    }

    #[test]
    fn a_kept_base_result_from_a_newer_build_is_asked_again_with_one_warning() {
        let state = std::env::temp_dir().join(format!("ls-baseline-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        crate::fs::local::private_directory(&directory(&state)).unwrap();
        let kept = directory(&state).join("abc.json");
        crate::fs::local::replace_private(
            &directory(&state),
            "abc.json",
            br#"{"asked":[],"failing":[],"unnamed":false,"from_the_future":1}"#,
        )
        .unwrap();
        let log = crate::fs::local::private_file(&state.join("log"), true).unwrap();
        let _ = crate::text::log_line::logged();
        assert!(
            base_fails_all(
                &state,
                &state,
                "abc",
                &[],
                Duration::from_secs(1),
                &log,
                &BTreeSet::new()
            )
            .unwrap()
        );
        let shown = kept.display().to_string();
        assert_eq!(
            crate::text::log_line::logged(),
            [serde_json::json!({"level": "warn", "message": format!(
                "{shown} was written by a newer LangSpan (`from_the_future` is unknown to this build); the base is asked again"
            )})]
        );
        std::fs::remove_dir_all(state).unwrap();
    }
}
