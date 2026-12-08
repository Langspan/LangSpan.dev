//! Extract a bounded, sanitized diagnostic and failure classification from
//! the first failing required promotion job (issue #1044).
//!
//! Log text from GitHub Actions is untrusted external data: ANSI escapes and
//! control characters are stripped, secrets are redacted, file paths are
//! validated against the candidate commit's Git tree, and output is bounded
//! before it ever reaches a message or status field.

use super::{Check, call, deciding, not_passed, shown};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Component, Path},
    time::Instant,
};

/// Maximum log bytes scanned from a failed job or focused check.
const MAX_LOG_BYTES: usize = 512 * 1024;
/// Maximum UTF-8 bytes kept for a single diagnostic summary.
const MAX_DIAGNOSTIC_BYTES: usize = 180;
/// Maximum blamed repo-relative paths extracted from one failure.
const MAX_BLAMED_PATHS: usize = 8;
/// Maximum length of a job URL kept in state or notices.
const MAX_URL_BYTES: usize = 256;
/// Maximum length of a single repo-relative path.
const MAX_PATH_BYTES: usize = 512;

/// How a promotion failure is classified for suppression and retry rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum FailureKind {
    /// A reproducible compile, lint, format or test failure.
    Reproducible,
    /// A runner, timeout, cancellation or network infrastructure failure.
    Infrastructure,
    /// A failed check with no parseable log or diagnostic.
    Unknown,
}

impl FailureKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Reproducible => "reproducible",
            Self::Infrastructure => "infrastructure",
            Self::Unknown => "unknown",
        }
    }
}

/// The first failing required check (or concrete failing sub-job in its run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FailedJob {
    pub(super) required_check: String,
    pub(super) job_name: String,
    pub(super) job_url: Option<String>,
    pub(super) job_id: Option<String>,
    pub(super) completed_at: Option<String>,
    pub(super) platform: Option<String>,
    pub(super) conclusion: Option<String>,
}

/// A parsed diagnostic extracted from untrusted job log output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedFailure {
    pub(super) kind: FailureKind,
    pub(super) diagnostic: String,
    pub(super) location: Option<String>,
    pub(super) blamed_paths: Vec<String>,
    pub(super) fingerprint: String,
}

/// Whether `check` completed with a failure verdict.
fn is_failed(check: &Check) -> bool {
    not_passed(std::slice::from_ref(check)).1
}

/// Cleaned name of a check run or status context.
fn check_name(check: &Check) -> String {
    let raw = check
        .name
        .as_deref()
        .or(check.context.as_deref())
        .unwrap_or("unnamed check");
    shown(raw)
}

/// Cleaned, bounded HTTP(S) URL of a check run or status context.
fn check_url(check: &Check) -> Option<String> {
    let raw = check
        .details_url
        .as_deref()
        .or(check.target_url.as_deref())?
        .trim();
    if !(raw.starts_with("https://") || raw.starts_with("http://"))
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.len() > MAX_URL_BYTES
    {
        return None;
    }
    Some(raw.to_owned())
}

/// Extract `(run_id, job_id)` from a GitHub Actions job URL.
pub(super) fn parse_actions_job(url: &str) -> Option<(String, String)> {
    let clean = url.split(['?', '#']).next()?;
    let (_, tail) = clean.split_once("/actions/runs/")?;
    let (run_id, rest) = tail.split_once("/job/")?;
    let job_id = rest.split('/').next()?;
    let digits = |s: &str| !s.is_empty() && s.len() <= 30 && s.bytes().all(|b| b.is_ascii_digit());
    (digits(run_id) && digits(job_id)).then(|| (run_id.to_owned(), job_id.to_owned()))
}

/// Infer the target platform from a check or job name.
pub(super) fn infer_platform(required: &str, job: &str) -> Option<String> {
    let combined = format!("{required} {job}").to_ascii_lowercase();
    if combined.contains("linux") || combined.contains("ubuntu") {
        Some("linux".into())
    } else if combined.contains("macos") || combined.contains("darwin") || combined.contains("osx")
    {
        Some("macos".into())
    } else if combined.contains("windows") || combined.contains("msvc") {
        Some("windows".into())
    } else {
        None
    }
}

/// Pick the first failing required job from `checks`.
///
/// When a required aggregator check (such as `"Linux"`) failed in a GitHub
/// Actions workflow run alongside concrete failed sub-jobs in the same run
/// whose name starts with `"{required} "` (such as `"Linux build"`), prefers
/// the earliest failed sub-job so the diagnostic points at the real failure.
pub(super) fn first_failing_required_job(
    checks: &[Check],
    required: Option<&BTreeSet<String>>,
) -> Option<FailedJob> {
    let required = required.filter(|names| !names.is_empty())?;
    let deciding_checks = deciding(checks, Some(required));
    let mut candidates: Vec<(bool, Option<&str>, usize, FailedJob)> = Vec::new();
    for (idx, check) in deciding_checks.iter().enumerate() {
        if !is_failed(check) {
            continue;
        }
        let req_name = check_name(check);
        let req_url = check_url(check);
        let req_run = req_url
            .as_deref()
            .and_then(parse_actions_job)
            .map(|(run, _)| run);
        let prefix = format!("{} ", req_name.to_ascii_lowercase());
        let mut sub_found = false;
        if let Some(run_id) = req_run.as_deref() {
            for (sub_idx, other) in checks.iter().enumerate() {
                if !is_failed(other) {
                    continue;
                }
                let other_name = check_name(other);
                if !other_name.to_ascii_lowercase().starts_with(&prefix) {
                    continue;
                }
                let other_url = check_url(other);
                let other_ids = other_url.as_deref().and_then(parse_actions_job);
                if other_ids.as_ref().map(|(r, _)| r.as_str()) != Some(run_id) {
                    continue;
                }
                sub_found = true;
                let job_id = other_ids.map(|(_, j)| j);
                let platform = infer_platform(&req_name, &other_name);
                candidates.push((
                    false,
                    other.completed_at.as_deref(),
                    sub_idx,
                    FailedJob {
                        required_check: req_name.clone(),
                        job_name: other_name,
                        job_url: other_url,
                        job_id,
                        completed_at: other.completed_at.clone(),
                        platform,
                        conclusion: other.conclusion.clone().or_else(|| other.state.clone()),
                    },
                ));
            }
        }
        if !sub_found {
            let job_id = req_url
                .as_deref()
                .and_then(parse_actions_job)
                .map(|(_, j)| j);
            let platform = infer_platform(&req_name, &req_name);
            candidates.push((
                true,
                check.completed_at.as_deref(),
                idx,
                FailedJob {
                    required_check: req_name.clone(),
                    job_name: req_name,
                    job_url: req_url,
                    job_id,
                    completed_at: check.completed_at.clone(),
                    platform,
                    conclusion: check.conclusion.clone().or_else(|| check.state.clone()),
                },
            ));
        }
    }
    fn time_key(t: Option<&str>) -> (bool, &str) {
        (t.is_none(), t.unwrap_or(""))
    }
    candidates.sort_by(|a, b| (time_key(a.1), a.0, a.2).cmp(&(time_key(b.1), b.0, b.2)));
    candidates.into_iter().next().map(|(_, _, _, job)| job)
}

/// Fetch the failed step logs of a GitHub Actions job through `gh`.
/// Returns `None` gracefully when `gh` cannot provide logs.
pub(super) fn fetch_failed_log(
    gh: &Path,
    repository: &str,
    job_id: &str,
    deadline: Instant,
) -> Option<Vec<u8>> {
    if job_id.is_empty() || !job_id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let args = [
        "run",
        "view",
        "--job",
        job_id,
        "--log-failed",
        "-R",
        repository,
    ];
    call(gh, &args, deadline).ok()
}

/// Strip ANSI CSI escape sequences from a log line.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('\x40'..='\x7e').contains(&next) {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Whether `word` looks like an ISO-8601 UTC timestamp from GitHub Actions.
fn is_gha_timestamp(word: &str) -> bool {
    let bytes = word.as_bytes();
    bytes.len() >= 20
        && bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && bytes.get(10) == Some(&b'T')
        && word.ends_with('Z')
}

/// Remove GitHub Actions `<job>\t<step>\t<timestamp> ` and `##[error]` prefixes.
fn clean_log_line(raw: &str) -> String {
    let stripped = strip_ansi(raw);
    let after_tabs = match stripped.split_once('\t') {
        Some((_, rest)) => match rest.split_once('\t') {
            Some((_, body)) => body,
            None => stripped.as_str(),
        },
        None => stripped.as_str(),
    };
    let after_ts = match after_tabs.split_once(' ') {
        Some((first, rest)) if is_gha_timestamp(first) => rest,
        _ => after_tabs,
    };
    let after_marker = after_ts.strip_prefix("##[error]").unwrap_or(after_ts);
    after_marker.trim_end_matches('\r').to_owned()
}

/// Redact secrets, replace control characters and bound to `MAX_DIAGNOSTIC_BYTES`.
pub(super) fn sanitize_text(text: &str, max_bytes: usize) -> String {
    let redacted = crate::text::redact::redact(text.trim());
    let mut out = String::new();
    for c in redacted.chars() {
        let c = if c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > max_bytes {
            break;
        }
        out.push(c);
    }
    out.trim().to_owned()
}

/// Normalize a candidate source path from untrusted log text.
fn normalize_relative_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(['`', '"', '\'']);
    if trimmed.is_empty() || trimmed.len() > MAX_PATH_BYTES || trimmed.contains(['\\', '\0']) {
        return None;
    }
    let path = Path::new(trimmed);
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part.to_str()?),
            _ => return None,
        }
    }
    let joined = parts.join("/");
    (!joined.is_empty() && joined.len() <= MAX_PATH_BYTES).then_some(joined)
}

/// Check whether `rel_path` exists in `head`'s Git tree (or inside `root`
/// when `head` is empty, for unit tests).
fn path_exists_in_commit(root: &Path, head: &str, rel_path: &str, deadline: Instant) -> bool {
    if !head.is_empty() && head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()) {
        let spec = format!("{head}:{rel_path}");
        if let Ok((status, _)) =
            crate::git::run_with_env(root, &["cat-file", "-e", &spec], &[], deadline, 64)
        {
            return status.success();
        }
    }
    root.join(rel_path)
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file())
}

/// Parse `path:line[:col]` or `path(line,col)` into `(normalized_path, line)`.
fn parse_location(raw: &str) -> Option<(String, u32)> {
    let raw = raw.trim();
    let (path, line_str) = match raw.strip_suffix(')') {
        Some(open) => {
            let (path, nums) = open.rsplit_once('(')?;
            (path, nums.split(',').next()?)
        }
        None => {
            let mut parts = raw.rsplitn(3, ':');
            let last = parts.next()?;
            let before = parts.next()?;
            match parts.next() {
                Some(path) if before.parse::<u32>().is_ok() => (path, before),
                _ => (raw.rsplit_once(':')?.0, last),
            }
        }
    };
    let line = line_str.trim().parse::<u32>().ok().filter(|n| *n > 0)?;
    let normalized = normalize_relative_path(path)?;
    Some((normalized, line))
}

fn is_rustc_header(line: &str) -> bool {
    ["error", "warning", "note", "help"].iter().any(|kind| {
        line.strip_prefix(kind).is_some_and(|rest| {
            rest.starts_with(": ") || (rest.starts_with('[') && rest.contains("]: "))
        })
    })
}

fn parse_compiler_line(line: &str) -> Option<(String, u32, String)> {
    let at = [": error", ": fatal error"]
        .iter()
        .filter_map(|mark| line.find(mark))
        .min()?;
    let loc = line.get(..at)?;
    let msg = line.get(at + 2..)?;
    let (path, line_no) = parse_location(loc)?;
    Some((path, line_no, sanitize_text(msg, MAX_DIAGNOSTIC_BYTES)))
}

fn parse_panic_line(line: &str, next: Option<&str>) -> Option<(String, u32, String)> {
    let (_, after) = line.split_once("panicked at ")?;
    let loc = after.trim_end_matches(':');
    let (path, line_no) = parse_location(loc)?;
    let detail = next
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("panicked at {path}:{line_no}: {s}"))
        .unwrap_or_else(|| format!("panicked at {path}:{line_no}"));
    Some((path, line_no, sanitize_text(&detail, MAX_DIAGNOSTIC_BYTES)))
}

fn parse_diff_in_line(line: &str) -> Option<(String, u32, String)> {
    let rest = line.strip_prefix("Diff in ")?;
    let (path, line_part) = rest.split_once(" at line ")?;
    let digits = line_part.trim_end_matches(':').trim();
    let line_no = digits.parse::<u32>().ok().filter(|n| *n > 0)?;
    let normalized = normalize_relative_path(path)?;
    Some((
        normalized,
        line_no,
        sanitize_text(line, MAX_DIAGNOSTIC_BYTES),
    ))
}

/// Whether the log or conclusion indicates a transient infrastructure failure.
fn is_infrastructure_failure(job: &FailedJob, lines: &[String]) -> bool {
    if job
        .conclusion
        .as_deref()
        .is_some_and(|c| matches!(c, "TIMED_OUT" | "CANCELLED" | "STARTUP_FAILURE" | "STALE"))
    {
        return true;
    }
    const MARKERS: &[&str] = &[
        "the runner has received a shutdown signal",
        "runner lost communication",
        "lost communication with the server",
        "no space left on device",
        "connection reset by peer",
        "could not resolve host",
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
        "tls handshake timeout",
        "the hosted runner",
        "unable to reserve cache",
        "api rate limit exceeded",
    ];
    lines.iter().any(|line| {
        let lower = line.to_ascii_lowercase();
        MARKERS.iter().any(|marker| lower.contains(marker))
    })
}

/// Extract a bounded diagnostic, source locations and classification from a
/// failing job and its optional raw log output.
pub(super) fn parse_diagnostic(
    root: &Path,
    head: &str,
    job: &FailedJob,
    raw_log: Option<&[u8]>,
    deadline: Instant,
) -> ParsedFailure {
    let lines: Vec<String> = match raw_log {
        Some(bytes) => {
            let slice = bytes.get(..bytes.len().min(MAX_LOG_BYTES)).unwrap_or(bytes);
            String::from_utf8_lossy(slice)
                .lines()
                .map(clean_log_line)
                .collect()
        }
        None => Vec::new(),
    };

    let mut located: Vec<(String, u32, String)> = Vec::new();
    let mut unlocated: Option<String> = None;
    let mut rustc_header: Option<String> = None;

    for (idx, line) in lines.iter().enumerate() {
        if located.len() >= MAX_BLAMED_PATHS {
            break;
        }
        let trimmed = line.trim_start();
        if let Some(loc_raw) = trimmed.strip_prefix("--> ") {
            if let Some(header) = rustc_header.take()
                && let Some((path, line_no)) = parse_location(loc_raw)
                && path_exists_in_commit(root, head, &path, deadline)
            {
                located.push((path, line_no, sanitize_text(&header, MAX_DIAGNOSTIC_BYTES)));
            }
            continue;
        }
        if is_rustc_header(trimmed) {
            if trimmed.starts_with("error") {
                if unlocated.is_none()
                    && !trimmed.starts_with("error: could not compile")
                    && !trimmed.starts_with("error: aborting due to")
                {
                    unlocated = Some(sanitize_text(trimmed, MAX_DIAGNOSTIC_BYTES));
                }
                rustc_header = Some(trimmed.to_owned());
            } else {
                rustc_header = None;
            }
            continue;
        }
        if let Some((path, line_no, msg)) = parse_compiler_line(trimmed)
            .or_else(|| parse_panic_line(trimmed, lines.get(idx + 1).map(String::as_str)))
            .or_else(|| parse_diff_in_line(trimmed))
            && path_exists_in_commit(root, head, &path, deadline)
        {
            located.push((path, line_no, msg));
            continue;
        }
        if unlocated.is_none()
            && (trimmed.contains("FAIL [")
                || (trimmed.starts_with("test ") && trimmed.ends_with("FAILED"))
                || trimmed.starts_with("error: could not compile"))
        {
            unlocated = Some(sanitize_text(trimmed, MAX_DIAGNOSTIC_BYTES));
        }
    }

    let mut blamed_paths = Vec::new();
    for (path, _, _) in &located {
        if !blamed_paths.contains(path) && blamed_paths.len() < MAX_BLAMED_PATHS {
            blamed_paths.push(path.clone());
        }
    }

    let (kind, diagnostic, location) = if let Some((path, line_no, msg)) = located.first() {
        (
            FailureKind::Reproducible,
            msg.clone(),
            Some(format!("{path}:{line_no}")),
        )
    } else if let Some(msg) = unlocated {
        (FailureKind::Reproducible, msg, None)
    } else if is_infrastructure_failure(job, &lines) {
        let msg = lines
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| sanitize_text(l, MAX_DIAGNOSTIC_BYTES))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{} failed ({})",
                    job.job_name,
                    job.conclusion.as_deref().unwrap_or("infrastructure")
                )
            });
        (FailureKind::Infrastructure, msg, None)
    } else {
        let fallback = lines
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| sanitize_text(l, MAX_DIAGNOSTIC_BYTES))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("required check {} failed", job.job_name));
        (FailureKind::Unknown, fallback, None)
    };

    let fingerprint = fingerprint_of(kind, &job.required_check, &blamed_paths, &diagnostic);
    ParsedFailure {
        kind,
        diagnostic,
        location,
        blamed_paths,
        fingerprint,
    }
}

/// Deterministic failure fingerprint from kind, required check, blamed paths and diagnostic.
fn fingerprint_of(
    kind: FailureKind,
    required_check: &str,
    blamed_paths: &[String],
    diagnostic: &str,
) -> String {
    let mut input = Vec::new();
    input.extend_from_slice(b"langspan-promote-failure-v1\0");
    input.extend_from_slice(kind.as_str().as_bytes());
    input.push(0);
    input.extend_from_slice(required_check.as_bytes());
    input.push(0);
    for path in blamed_paths {
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }
    input.extend_from_slice(diagnostic.as_bytes());
    let hex = crate::ids::sha256::hex(&crate::ids::sha256::digest(&input));
    hex.get(..16).unwrap_or(&hex).to_owned()
}

/// Parse an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS[.frac]Z`) into Unix milliseconds.
pub(super) fn parse_iso_ms(ts: &str) -> Option<u64> {
    let clean = ts.trim().strip_suffix('Z')?;
    let (date, time) = clean.split_once('T')?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    if d.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hms, frac) = match time.split_once('.') {
        Some((hms, frac)) => (hms, Some(frac)),
        None => (time, None),
    };
    let mut t = hms.split(':');
    let hour: u64 = t.next()?.parse().ok()?;
    let min: u64 = t.next()?.parse().ok()?;
    let sec: u64 = t.next()?.parse().ok()?;
    if t.next().is_some() || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let secs = u64::try_from(days).ok()?.checked_mul(86_400)? + hour * 3600 + min * 60 + sec;
    let millis = frac
        .and_then(|f| {
            let digits: String = f.chars().take(3).collect();
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let val: u64 = digits.parse().ok()?;
            Some(match digits.len() {
                1 => val * 100,
                2 => val * 10,
                _ => val,
            })
        })
        .unwrap_or(0);
    secs.checked_mul(1000)?.checked_add(millis)
}

/// Days since 1970-01-01 (Howard Hinnant's civil-to-days algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days >= 0).then_some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_repo(files: &[&str]) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ls-promote-diag-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for file in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        dir
    }

    #[test]
    fn picks_earliest_failed_sub_job_of_required_check() {
        let checks: Vec<Check> = serde_json::from_str(
            r#"[
                {"name":"CLA signatures","status":"COMPLETED","conclusion":"FAILURE",
                 "detailsUrl":"https://github.com/Langspan/LangSpan.dev/actions/runs/999/job/1",
                 "completedAt":"2026-12-02T12:21:00Z"},
                {"name":"Linux build","status":"COMPLETED","conclusion":"FAILURE",
                 "detailsUrl":"https://github.com/Langspan/LangSpan.dev/actions/runs/46880253133/job/143457077299",
                 "completedAt":"2026-12-02T12:23:27Z"},
                {"name":"Linux lint","status":"COMPLETED","conclusion":"FAILURE",
                 "detailsUrl":"https://github.com/Langspan/LangSpan.dev/actions/runs/46880253133/job/143457077046",
                 "completedAt":"2026-12-02T12:22:17Z"},
                {"name":"Linux","status":"COMPLETED","conclusion":"FAILURE",
                 "detailsUrl":"https://github.com/Langspan/LangSpan.dev/actions/runs/46880253133/job/143458433529",
                 "completedAt":"2026-12-02T12:23:51Z"}
            ]"#,
        )
        .unwrap();
        let required: BTreeSet<String> = ["Linux".into(), "Content".into()].into();
        assert!(first_failing_required_job(&checks, None).is_none());
        let picked = first_failing_required_job(&checks, Some(&required)).unwrap();
        assert_eq!(picked.required_check, "Linux");
        assert_eq!(picked.job_name, "Linux lint");
        assert_eq!(picked.job_id.as_deref(), Some("143457077046"));
        assert_eq!(picked.platform.as_deref(), Some("linux"));
        let required_with_cla = ["Linux".into(), "CLA signatures".into()].into();
        let standalone = first_failing_required_job(&checks, Some(&required_with_cla)).unwrap();
        assert_eq!(standalone.job_name, "CLA signatures");
    }

    #[test]
    fn parses_gha_rustc_log_strips_ansi_validates_paths_and_redacts_secrets() {
        let root = scratch_repo(&["src/daemon/prepare.rs", "src/daemon/unix/liveness_tests.rs"]);
        let job = FailedJob {
            required_check: "Linux".into(),
            job_name: "Linux build".into(),
            job_url: Some("https://github.com/Langspan/LangSpan.dev/actions/runs/46880253133/job/143457077299".into()),
            job_id: Some("143457077299".into()),
            completed_at: Some("2026-12-02T12:23:27Z".into()),
            platform: Some("linux".into()),
            conclusion: Some("FAILURE".into()),
        };
        let log = concat!(
            "Linux build\tBuild\t2026-12-02T12:23:12.0000000Z \x1b[1;31merror[E0616]\x1b[0m: field `workspaces` of struct `langspan_core::State` is private\n",
            "Linux build\tBuild\t2026-12-02T12:23:12.0000001Z    --> src/daemon/prepare.rs:693:19\n",
            "Linux build\tBuild\t2026-12-02T12:23:13.0000000Z error[E0616]: secret ",
            "ghp",
            "_abcdefghijklmnopqrstuvwxyz0123456789\n",
            "Linux build\tBuild\t2026-12-02T12:23:13.0000001Z   --> ../escape.rs:1:1\n",
            "Linux build\tBuild\t2026-12-02T12:23:14.0000000Z error[E0616]: field `leases` is private\n",
            "Linux build\tBuild\t2026-12-02T12:23:14.0000001Z   --> src/daemon/unix/liveness_tests.rs:45:31\n",
        );
        let parsed = parse_diagnostic(
            &root,
            "",
            &job,
            Some(log.as_bytes()),
            Instant::now() + super::super::BUDGET,
        );
        assert_eq!(parsed.kind, FailureKind::Reproducible);
        assert_eq!(
            parsed.location.as_deref(),
            Some("src/daemon/prepare.rs:693")
        );
        assert!(parsed.diagnostic.contains("field `workspaces`"));
        assert_eq!(
            parsed.blamed_paths,
            vec![
                "src/daemon/prepare.rs".to_owned(),
                "src/daemon/unix/liveness_tests.rs".to_owned()
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn classifies_infrastructure_failures_separately() {
        let root = scratch_repo(&[]);
        let job = FailedJob {
            required_check: "Linux".into(),
            job_name: "Linux build".into(),
            job_url: None,
            job_id: None,
            completed_at: None,
            platform: Some("linux".into()),
            conclusion: Some("FAILURE".into()),
        };
        let log = b"##[error]The runner has received a shutdown signal.\n";
        let parsed = parse_diagnostic(
            &root,
            "",
            &job,
            Some(log),
            Instant::now() + super::super::BUDGET,
        );
        assert_eq!(parsed.kind, FailureKind::Infrastructure);
        assert!(parsed.blamed_paths.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_iso_timestamps_into_unix_ms() {
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso_ms("2026-12-02T12:23:27Z"),
            Some(1_796_214_207_000)
        );
        assert_eq!(
            parse_iso_ms("2026-12-02T12:23:27.5Z"),
            Some(1_796_214_207_500)
        );
        assert_eq!(parse_iso_ms("not-a-date"), None);
    }
}
