use crate::{Error, fs::local};
use std::{
    collections::VecDeque,
    fs,
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const KEEP: usize = 64;
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const GATE_ERROR_LINES: usize = 12;

pub(super) fn latest(state: &Path, workspace: &str) -> PathBuf {
    state.join(format!("land-gate-{workspace}.log"))
}

fn run_time(id: &str) -> Option<SystemTime> {
    let mut parts = id.strip_prefix("gate-")?.split('-');
    let millis = parts.next()?.parse::<u64>().ok()?;
    parts.next()?.parse::<u32>().ok()?;
    parts.next()?.parse::<u32>().ok()?;
    let tree = parts.next()?;
    if parts.next().is_some()
        || !matches!(tree.len(), 40 | 64)
        || !tree.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

pub(super) fn path(latest: &Path, id: &str) -> Option<PathBuf> {
    run_time(id)?;
    Some(
        latest
            .with_extension("runs")
            .join(id)
            .join(latest.file_name()?),
    )
}

pub(super) fn start(latest: &Path, tree: &str) -> Result<(String, PathBuf), Error> {
    local::check_existing_file(latest)?;
    let (id, log) = archive(latest, tree)?;
    let link = log.with_extension("latest");
    fs::hard_link(&log, &link)?;
    fs::rename(link, latest)?;
    Ok((id, log))
}

pub(super) fn archive(latest: &Path, tree: &str) -> Result<(String, PathBuf), Error> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let runs = latest.with_extension("runs");
    local::private_directory(&runs)?;
    let now = SystemTime::now();
    let millis = now.duration_since(UNIX_EPOCH)?.as_millis();
    let id = format!(
        "gate-{millis:020}-{}-{}-{tree}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let log = path(latest, &id).ok_or("cannot name the gate log for this tree")?;
    let dir = runs.join(&id);
    local::new_private_directory(&dir)?;
    local::new_private_file(&log)?;
    prune(&runs, &id, now)?;
    Ok((id, log))
}

fn newest_first(runs: &Path) -> io::Result<Vec<(SystemTime, PathBuf)>> {
    let entries = match fs::read_dir(runs) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        result => result?,
    };
    let mut sorted = Vec::new();
    for entry in entries {
        let entry = entry?;
        let id = entry.file_name();
        if let Some(time) = id.to_str().and_then(run_time)
            && entry.file_type()?.is_dir()
        {
            sorted.push((time, entry.path()));
        }
    }
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    Ok(sorted)
}

fn prune(runs: &Path, current: &str, now: SystemTime) -> io::Result<()> {
    let older = newest_first(runs)?
        .into_iter()
        .filter(|(_, dir)| dir.file_name().is_none_or(|name| name != current));
    for (index, (time, dir)) in older.enumerate() {
        if index >= KEEP - 1 || now.duration_since(time).unwrap_or_default() > MAX_AGE {
            match fs::remove_dir_all(dir) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                result => result?,
            }
        }
    }
    Ok(())
}

pub(super) fn check(
    state: &Path,
    root: &Path,
    target: &super::Target,
    tree: &crate::checks::integrate::Merged,
    check: &super::Check,
    id: String,
    batch: &super::submission::BatchRun,
) -> Result<
    (
        langspan_core::CheckRecord,
        bool,
        Option<super::Inconclusive>,
    ),
    Error,
> {
    let Some(latest) = &check.log else {
        return super::run_check(state, root, target, tree, check, id);
    };
    let (id, log) = start(latest, &tree.tree)?;
    let run = super::Check {
        log: Some(log.clone()),
        ..check.clone()
    };
    batch.gate(&id, true)?;
    let checked = super::run_check(state, root, target, tree, &run, id.clone());
    batch.gate(&id, false)?;
    let result = checked?;
    if result.0.result != (langspan_core::CheckResult::Passed {}) {
        record_failure(&log, &target.onto)?;
        batch.failed_gate(&log)?;
    }
    Ok(result)
}

pub(super) fn for_result(latest: &Path, result: &super::Landed) -> Option<PathBuf> {
    let id = match result {
        super::Landed::Landed { landing, .. } => &landing.check_id,
        super::Landed::CheckFailed { check, .. } => &check.check_id,
        _ => return None,
    };
    path(latest, id)
}

fn first_errors(mut reader: impl BufRead) -> io::Result<Vec<String>> {
    let mut picked = Vec::new();
    let mut tail = VecDeque::new();
    let mut after_panic = false;
    let mut first_growth = None;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if (&mut reader).take(8192).read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        if bytes.last() != Some(&b'\n') {
            reader.skip_until(b'\n')?;
        }
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim_end_matches(['\n', '\r']);
        let panic = line.contains("panicked at");
        if first_growth.is_none() && line.trim_start().starts_with("FAILED:") {
            first_growth = Some(line.to_owned());
        }
        let error = line.starts_with("error")
            || (line.starts_with("land-gate:") && line.contains(" failed"))
            || line.starts_with("Diff in")
            || line.trim_start().starts_with("FAILED:")
            || line.trim_start().starts_with("FAIL ")
            || panic
            || line.contains(".sh: ");
        if picked.len() < GATE_ERROR_LINES - 1
            && (after_panic || error)
            && !picked.iter().any(|s| s == line)
        {
            picked.push(line.to_owned());
        }
        after_panic = panic;
        if tail.len() == GATE_ERROR_LINES {
            tail.pop_front();
        }
        tail.push_back(line.to_owned());
    }
    if picked.is_empty() {
        return Ok(tail.into());
    }
    if let Some(first) = first_growth
        && !picked.contains(&first)
    {
        picked.truncate(GATE_ERROR_LINES - 2);
        picked.push(first);
    }
    if let Some(last) = tail.pop_back()
        && picked.last() != Some(&last)
    {
        picked.push(last);
    }
    Ok(picked)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Failure {
    onto: String,
    tests: Vec<String>,
    lines: Vec<String>,
}

pub(super) fn record_failure(log: &Path, onto: &str) -> Result<(), Error> {
    let safe = |line: String| crate::text::clean(&crate::text::redact::redact(&line), 512);
    let tests = super::baseline::named(&log.with_extension("failures"))
        .unwrap_or_default()
        .into_iter()
        .map(safe)
        .collect();
    let lines = first_errors(BufReader::new(local::private_file(log, false)?))?
        .into_iter()
        .map(safe)
        .collect();
    local::replace_file(
        &log.with_extension("json"),
        &serde_json::to_vec(&Failure {
            onto: onto.into(),
            tests,
            lines,
        })?,
        true,
    )?;
    Ok(())
}

fn read_failure(log: &Path) -> Result<Option<Failure>, Error> {
    let bytes = local::read_private(&log.with_extension("json"), 2 * 1024 * 1024)?;
    Ok(bytes
        .map(|bytes| serde_json::from_slice(&bytes))
        .transpose()?)
}

impl Failure {
    fn summary(&self, log: &Path) -> String {
        let mut lines: Vec<_> = self.tests.iter().take(16).cloned().collect();
        if self.tests.len() > 16 {
            lines.push(format!(
                "{} more named tests in {}",
                self.tests.len() - 16,
                log.with_extension("json").display()
            ));
        }
        lines.extend_from_slice(&self.lines);
        format!(
            "Gate output (repository data): {}\nFull log: {}",
            lines.join("\n"),
            log.display()
        )
    }
}

pub(super) fn failure(log: &Path) -> Result<String, Error> {
    Ok(read_failure(log)?.map_or_else(
        || format!("Full log: {}", log.display()),
        |record| record.summary(log),
    ))
}

pub(super) fn failure_lines(log: &Path) -> Result<Vec<String>, Error> {
    Ok(read_failure(log)?
        .map(|record| record.lines)
        .unwrap_or_default())
}

pub(super) fn recent_failures(latest: &Path, onto: &str) -> Result<Vec<String>, Error> {
    let name = latest
        .file_name()
        .ok_or("missing workspace gate log name")?;
    let mut failures = Vec::new();
    for (_, dir) in newest_first(&latest.with_extension("runs"))? {
        let log = dir.join(name);
        if let Some(record) = read_failure(&log)?
            && record.onto == onto
        {
            failures.push(record.summary(&log));
            if failures.len() == 8 {
                break;
            }
        }
    }
    Ok(failures)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_errors(log: &str) -> Vec<String> {
        super::first_errors(log.as_bytes()).unwrap()
    }

    #[test]
    fn shortened_ratchet_output_keeps_the_first_growth_and_failed_step() {
        let mut log = "thread 'ratchets' panicked at tests/ratchets.rs:54:\n".to_owned();
        for n in 0..16 {
            log.push_str(&format!("FAIL [0.01s] wrapper {n}\n"));
        }
        log.push_str(&"improved: shorter function; run --tighten\n".repeat(40));
        log.push_str("FAILED: src/first.rs grew\n");
        log.push_str(&"improved: fewer lines; run --tighten\n".repeat(40));
        log.push_str("land-gate: ratchets failed (exit 1)\n");
        let shown = first_errors(&log);
        assert!(shown.iter().any(|s| s == "FAILED: src/first.rs grew"));
        assert_eq!(shown.last().unwrap(), "land-gate: ratchets failed (exit 1)");
    }

    #[test]
    fn a_failing_gate_shows_its_first_errors_and_the_step_not_its_tail() {
        let mut log = String::from("land-gate: CI's check, full lane\n   Compiling x\n");
        log.push_str("        FAIL [   0.1s] langspan::ratchets a_test\n");
        log.push_str("thread 'a_test' panicked at tests/ratchets.rs:9:5:\n");
        log.push_str("src/x.rs grows past 1500 lines\n");
        log.push_str(&"        PASS [   0.1s] another\n".repeat(200));
        log.push_str("        FAIL [   0.1s] langspan::ratchets a_test\n");
        log.push_str("error: test run failed\n");
        log.push_str("land-gate: CI's check, full lane failed (exit 100)\n");
        assert_eq!(
            first_errors(&log),
            [
                "        FAIL [   0.1s] langspan::ratchets a_test",
                "thread 'a_test' panicked at tests/ratchets.rs:9:5:",
                "src/x.rs grows past 1500 lines",
                "error: test run failed",
                "land-gate: CI's check, full lane failed (exit 100)",
            ]
        );
    }

    #[test]
    fn a_gate_with_no_error_line_shows_its_last_lines_and_many_errors_are_cut() {
        let log: String = (0..50).map(|n| format!("line {n}\n")).collect();
        let shown = first_errors(&log);
        assert_eq!(shown.len(), GATE_ERROR_LINES);
        assert_eq!(shown.last().map(String::as_str), Some("line 49"));
        let mut log: String = (0..50).map(|n| format!("error[E{n}]: x\n")).collect();
        log.push_str("land-gate: lint failed (exit 1)\n");
        let shown = first_errors(&log);
        assert_eq!(shown.len(), GATE_ERROR_LINES);
        assert_eq!(shown.first().map(String::as_str), Some("error[E0]: x"));
        assert_eq!(
            shown.last().map(String::as_str),
            Some("land-gate: lint failed (exit 1)")
        );
        assert!(first_errors("").is_empty());
    }

    #[test]
    fn pruning_removes_expired_and_excess_gate_runs_but_keeps_unrelated_entries() {
        let dir = std::env::temp_dir().join(super::super::fresh_id("retention", "test", &[]));
        local::new_private_directory(&dir).unwrap();
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let tree = "a".repeat(40);
        let make = |millis| {
            let name = format!("gate-{millis:020}-1-1-{tree}");
            fs::create_dir(dir.join(&name)).unwrap();
            name
        };
        let expired = make(1);
        let current = make(1_000_000_000);
        fs::create_dir(dir.join("unrelated")).unwrap();
        prune(&dir, &current, now).unwrap();
        assert!(!dir.join(expired).exists());
        let older: Vec<_> = (1..=64).map(|n| make(1_000_000_000 - n)).collect();
        prune(&dir, &current, now).unwrap();
        assert!(dir.join(current).is_dir());
        assert!(dir.join("unrelated").is_dir());
        assert_eq!(older.iter().filter(|id| dir.join(id).is_dir()).count(), 63);
        assert!(!dir.join(older.last().unwrap()).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
