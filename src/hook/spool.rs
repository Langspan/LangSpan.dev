//! Observations the coordinator never got, kept and sent again
//! ([ADR 0014](../../docs/adr/0014-observation-spool.md)).
//!
//! When a completed tool call's report (an edit's PostToolUse, a read, a
//! shell command's comparison) cannot reach the daemon, the hook keeps what
//! it would have sent, here, and the next hook run that reaches the daemon
//! sends it first. Each entry is one file named by its request ID, the
//! deterministic `wire_id` of the report, so a resend that the daemon already
//! recorded is answered from its receipt and recorded once.
//!
//! Bounded every way: at most 3 tries per entry, counted before sending; an
//! hour old, it is dropped unsent; at most 200 entries and 512 KiB in all,
//! the oldest dropped first; at most 20 resends per hook run, within half of
//! what is left of the hook's budget, stopping at the first that does not
//! reach the daemon. A newer report of the same session and files replaces
//! an older one.
//!
//! Concurrent hook runs share the directory without a lock. Every write is a
//! private temporary file renamed into place, and a try is counted only when
//! the entry still reads as it did when this run chose it.

use langspan_core::{ObservedFile, ToolResult};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_ENTRIES: usize = 200;
const MAX_TOTAL_BYTES: u64 = 512 * 1024;
/// One entry: 64 paths and their digests fit with room to spare.
const MAX_ENTRY_BYTES: u64 = 64 * 1024;
const MAX_AGE_MS: u64 = 60 * 60 * 1000;
const MAX_TRIES: u32 = 3;
const MAX_RESENDS: usize = 20;

/// What a kept report needs to be sent again as it would have been.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    /// The report's request ID, and the entry's file name.
    pub request_id: String,
    /// When it was kept, on `crate::time::clock` (sleep-inclusive, since boot).
    pub created_ms: u64,
    /// The same moment on the wall clock: a reboot restarts the other one.
    pub created_wall_ms: u64,
    pub tries: u32,
    pub workspace_id: String,
    pub root: PathBuf,
    pub source: String,
    pub host_session: String,
    pub tool_use_id: String,
    pub tool: String,
    pub input_digest: String,
    pub parent: Option<String>,
    pub report: Report,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Report {
    /// An edit tool's PostToolUse or PostToolUseFailure. `files` are the
    /// versions on disk when the report failed, not when it is resent.
    Post {
        result: ToolResult,
        paths: Vec<String>,
        files: Vec<ObservedFile>,
    },
    /// A completed read, with the versions read.
    Read { files: Vec<ObservedFile> },
    /// A shell command whose comparison is kept in its run record
    /// (`crate::shell`); the resend records that outcome.
    Shell,
}

impl Entry {
    fn session_id(&self) -> String {
        format!("{}.{}", self.source, self.host_session)
    }

    /// Whether a newer report by `session` of `paths` makes this one owed no
    /// longer. A newer edit report replaces an older edit or read of the
    /// same files; a newer read replaces only an older read, since an edit
    /// also tells peers who changed the file. A shell report is never
    /// replaced: its changes are attributed by comparison.
    fn superseded_by(&self, session: &str, newer: Superseding<'_>) -> bool {
        if self.session_id() != session {
            return false;
        }
        match &self.report {
            Report::Post { paths, .. } => {
                newer.edit && !paths.is_empty() && paths.iter().all(|p| newer.paths.contains(p))
            }
            Report::Read { files } => {
                !files.is_empty() && files.iter().all(|f| newer.paths.contains(&f.path))
            }
            Report::Shell => false,
        }
    }
}

/// A newer report: the files it names, and whether it is an edit's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Superseding<'a> {
    pub paths: &'a [String],
    pub edit: bool,
}

pub(crate) fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join("spool")
}

/// Both clocks now.
pub(crate) fn clocks() -> (u64, u64) {
    use crate::time::clock::{UnixMs, now_ms};
    (now_ms(), UnixMs::now().as_millis())
}

/// Too old to send, by either clock, or from before a reboot.
fn expired(entry: &Entry, (now, wall): (u64, u64)) -> bool {
    entry.created_ms > now
        || now - entry.created_ms > MAX_AGE_MS
        || wall.saturating_sub(entry.created_wall_ms) > MAX_AGE_MS
        || entry.created_wall_ms > wall.saturating_add(MAX_AGE_MS)
}

fn valid_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A kept entry, as read: its file, its bytes on disk.
struct Kept {
    path: PathBuf,
    bytes: u64,
    entry: Entry,
}

fn read_entry(path: &Path) -> Option<(Entry, u64)> {
    let bytes = crate::fs::local::read_private(path, MAX_ENTRY_BYTES).ok()??;
    let entry: Entry = serde_json::from_slice(&bytes).ok()?;
    (path.file_stem().and_then(|s| s.to_str()) == Some(entry.request_id.as_str()))
        .then_some((entry, bytes.len() as u64))
}

fn encode_entry(entry: &Entry) -> Result<Vec<u8>, crate::Error> {
    let bytes = serde_json::to_vec(entry).map_err(|e| format!("spool entry: {e}"))?;
    if bytes.len() as u64 > MAX_ENTRY_BYTES {
        return Err(format!(
            "spool entry of {} bytes is over the {MAX_ENTRY_BYTES}-byte bound",
            bytes.len()
        )
        .into());
    }
    Ok(bytes)
}

fn write_entry(path: &Path, entry: &Entry) -> Result<(), crate::Error> {
    let bytes = encode_entry(entry)?;
    crate::fs::local::replace_file(path, &bytes, true)
        .map_err(|e| format!("spool entry: {e}").into())
}

/// Every entry that reads back, oldest first. A file that does not (another
/// format, over its bound, not owner-only, misnamed) is removed, and counted in
/// the log: it can never be sent. Temporary files older than a minute are left-overs of a run that
/// died between writing and renaming.
fn entries(state_dir: &Path) -> Vec<Kept> {
    let Ok(listing) = fs::read_dir(directory(state_dir)) else {
        return Vec::new();
    };
    let mut kept = Vec::new();
    let mut unread = 0;
    for item in listing.filter_map(Result::ok).take(4 * MAX_ENTRIES) {
        let path = item.path();
        match path.extension().and_then(|e| e.to_str()) {
            Some("json") => match read_entry(&path) {
                Some((entry, bytes)) => kept.push(Kept { path, bytes, entry }),
                None => unread += usize::from(fs::remove_file(&path).is_ok()),
            },
            Some(ext)
                if ext.starts_with("tmp-")
                    && item
                        .metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|m| m.elapsed().ok())
                        .is_some_and(|age| age.as_secs() > 60) =>
            {
                let _ = fs::remove_file(&path);
            }
            _ => {}
        }
    }
    if unread > 0 {
        crate::text::log_line::log_json(
            &serde_json::json!({"event":"kept_reports_not_read","count":unread}),
        );
    }
    kept.sort_by(|a, b| {
        (a.entry.created_wall_ms, &a.entry.request_id)
            .cmp(&(b.entry.created_wall_ms, &b.entry.request_id))
    });
    kept
}

/// Keep `entry` to send again. An entry already kept under the same request
/// ID stays as it is, tries and all: a report is owed once however often it
/// failed. Older reports it supersedes and expired ones are dropped, then the
/// oldest until the bounds hold, which the answer says.
pub(crate) fn keep(
    state_dir: &Path,
    entry: &Entry,
    before_writing: impl FnOnce(),
) -> Result<String, crate::Error> {
    if !valid_name(&entry.request_id) {
        return Err("spool entry request ID is outside the file-name grammar".into());
    }
    let dir = directory(state_dir);
    crate::fs::local::private_directory(&dir).map_err(|e| format!("spool: {e}"))?;
    let path = dir.join(format!("{}.json", entry.request_id));
    let now = clocks();
    let session = entry.session_id();
    let newer = match &entry.report {
        Report::Post { paths, .. } => Some((paths.clone(), true)),
        Report::Read { files } => Some((files.iter().map(|f| f.path.clone()).collect(), false)),
        Report::Shell => None,
    };
    let mut others = Vec::new();
    for kept in entries(state_dir) {
        if kept.entry.request_id == entry.request_id {
            return Ok(String::new());
        }
        let superseded = newer.as_ref().is_some_and(|(paths, edit)| {
            kept.entry
                .superseded_by(&session, Superseding { paths, edit: *edit })
        });
        if superseded || expired(&kept.entry, now) {
            let _ = fs::remove_file(&kept.path);
        } else {
            others.push(kept);
        }
    }
    let bytes = encode_entry(entry)?;
    let mut total: u64 = others.iter().map(|k| k.bytes).sum::<u64>() + bytes.len() as u64;
    let mut count = others.len() + 1;
    for kept in &others {
        if count <= MAX_ENTRIES && total <= MAX_TOTAL_BYTES {
            break;
        }
        let _ = fs::remove_file(&kept.path);
        count -= 1;
        total -= kept.bytes;
    }
    before_writing();
    crate::fs::local::replace_file(&path, &bytes, true).map_err(|e| format!("spool entry: {e}"))?;
    Ok(match others.len() + 1 - count {
        0 => String::new(),
        dropped => format!("; no room for {dropped} older report(s), dropped unsent"),
    })
}

/// How one resend went.
pub(crate) enum Sent {
    /// The daemon answered: recorded, answered from its receipt, or refused.
    /// Either way nothing more is owed.
    Answered,
    /// It did not reach the daemon, or no answer came in time.
    Unreachable,
}

/// What a resend pass did, for the hook's diagnostic.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Pass {
    sent: usize,
    expired: usize,
    superseded: usize,
    spent: usize,
}

impl Pass {
    pub(crate) fn given_up(&self) -> Option<String> {
        (self.spent > 0).then(|| format!(
            "LangSpan could not pass on {} earlier report(s) of files that agents read or changed here, so the others do not hear of them. Read a file again before you edit it.",
            self.spent
        ))
    }

    pub(crate) fn describe(&self) -> Option<String> {
        let mut parts = Vec::new();
        for (count, label) in [
            (self.sent, "earlier observation(s) sent again"),
            (
                self.superseded,
                "superseded by this report and dropped unsent",
            ),
            (self.expired, "too old to send, dropped"),
        ] {
            if count > 0 {
                parts.push(format!("{count} {label}"));
            }
        }
        if self.spent > 0 {
            parts.push(format!("{} dropped after {MAX_TRIES} tries", self.spent));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// The report a hook run makes after sending what is owed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Live<'a> {
    pub session: &'a str,
    /// Its request ID: a redelivered hook makes the same report again.
    pub request_id: Option<&'a str>,
    /// The files it names, when it is an edit's or a read's.
    pub newer: Option<Superseding<'a>>,
    pub tells: bool,
}

/// Send what is owed, least-tried and oldest first, through `send`, at most
/// `MAX_RESENDS` and stopping at the first that does not reach the daemon.
/// What `live`, the report this run makes right after, makes again or
/// supersedes is dropped unsent. The caller checks that the daemon is
/// reachable first, so a daemon that is plainly down spends no tries.
pub(crate) fn resend(
    state_dir: &Path,
    live: &Live<'_>,
    mut send: impl FnMut(&Entry) -> Sent,
) -> Pass {
    let mut pass = Pass::default();
    let mut owed = entries(state_dir);
    if owed.is_empty() {
        return pass;
    }
    let now = clocks();
    owed.sort_by_key(|kept| kept.entry.tries);
    let mut stopped = false;
    let mut attempts = 0;
    for kept in owed {
        let entry = &kept.entry;
        let drop_count = if expired(entry, now) {
            Some(&mut pass.expired)
        } else if live.request_id == Some(entry.request_id.as_str())
            || live
                .newer
                .is_some_and(|newer| entry.superseded_by(live.session, newer))
        {
            Some(&mut pass.superseded)
        } else if entry.tries >= MAX_TRIES {
            if !live.tells {
                continue;
            }
            Some(&mut pass.spent)
        } else {
            None
        };
        if let Some(counter) = drop_count {
            let _ = fs::remove_file(&kept.path);
            *counter += 1;
            continue;
        }
        if stopped || attempts >= MAX_RESENDS {
            continue;
        }
        // Counted before sending, and only if no other run changed it since
        // it was read: a run killed mid-send still spends a try.
        if !matches!(read_entry(&kept.path), Some((current, _)) if current == *entry) {
            continue;
        }
        let mut counted = entry.clone();
        counted.tries += 1;
        if write_entry(&kept.path, &counted).is_err() {
            continue;
        }
        attempts += 1;
        match send(entry) {
            Sent::Answered => {
                let _ = fs::remove_file(&kept.path);
                pass.sent += 1;
            }
            Sent::Unreachable => {
                if counted.tries >= MAX_TRIES && live.tells {
                    let _ = fs::remove_file(&kept.path);
                    pass.spent += 1;
                }
                stopped = true;
            }
        }
    }
    pass
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ls-spool-unit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        crate::fs::local::private_directory(&dir).unwrap();
        dir
    }

    fn entry(id: &str, session: &str, path: &str) -> Entry {
        let (created_ms, created_wall_ms) = clocks();
        Entry {
            request_id: id.into(),
            created_ms,
            created_wall_ms,
            tries: 0,
            workspace_id: "work".into(),
            root: "/repos/work".into(),
            source: "claude-code".into(),
            host_session: session.into(),
            tool_use_id: id.into(),
            tool: "Write".into(),
            input_digest: "0".repeat(64),
            parent: None,
            report: Report::Post {
                result: ToolResult::Succeeded,
                paths: vec![path.into()],
                files: Vec::new(),
            },
        }
    }

    #[test]
    fn spool_preserves_evidence_and_charges_only_current_attempts() {
        let state = scratch("resend");
        let paths = ["file".to_string()];
        let mut old = entry("old", "s", "file");
        let read = Report::Read {
            files: vec![ObservedFile {
                path: "file".into(),
                state: langspan_core::FileState::Missing,
            }],
        };
        for (report, replaced) in [
            (old.report.clone(), [true, false, false]),
            (read, [true, true, false]),
            (Report::Shell, [false; 3]),
        ] {
            old.report = report;
            for (newer, expected) in [Some(true), Some(false), None].into_iter().zip(replaced) {
                keep(&state, &old, || ()).unwrap();
                let live = Live {
                    session: "claude-code.s",
                    request_id: None,
                    newer: newer.map(|edit| Superseding {
                        paths: &paths,
                        edit,
                    }),
                    tells: true,
                };
                let pass = resend(&state, &live, |_| Sent::Answered);
                assert_eq!(
                    (pass.sent, pass.superseded),
                    (usize::from(!expected), usize::from(expected))
                );
            }
        }
        let live = Live {
            session: "other",
            request_id: None,
            newer: None,
            tells: true,
        };
        let path = |id: &str| directory(&state).join(format!("{id}.json"));
        let wall = clocks().1;
        for n in 0..24 {
            let mut report = entry(&n.to_string(), "s", "file");
            report.created_wall_ms = wall - 24 + n;
            report.tries = u32::from(n % 2 == 0);
            write_entry(&path(&report.request_id), &report).unwrap();
        }
        let mut sent = Vec::new();
        resend(&state, &live, |report| {
            let id = &report.request_id;
            assert_eq!(read_entry(&path(id)).unwrap().0.tries, report.tries + 1);
            if sent.is_empty() {
                let mut changed = read_entry(&path("3")).unwrap().0;
                changed.tries = 2;
                write_entry(&path("3"), &changed).unwrap();
            }
            sent.push(id.parse::<u32>().unwrap());
            Sent::Answered
        });
        assert_eq!(
            sent,
            [
                1, 5, 7, 9, 11, 13, 15, 17, 19, 21, 23, 0, 2, 4, 6, 8, 10, 12, 14, 16
            ]
        );
        assert_eq!(read_entry(&path("3")).unwrap().0.tries, 2);
        let mut attempts = 0;
        resend(&state, &live, |_| {
            attempts += 1;
            Sent::Unreachable
        });
        assert_eq!(attempts, 1);
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn an_entry_that_lacks_a_field_is_removed_unsent() {
        let state = scratch("lacks");
        keep(&state, &entry("old", "s", "a.txt"), || ()).unwrap();
        let path = entries(&state).remove(0).path;
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("tool").unwrap();
        crate::fs::local::replace_file(&path, &serde_json::to_vec(&value).unwrap(), true).unwrap();
        assert!(entries(&state).is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn a_kept_shell_report_syncs_its_run_record_once() {
        use std::os::unix::fs::MetadataExt;
        let state = scratch("shell-record");
        let mut shell = entry("sh", "s", "a.txt");
        shell.report = Report::Shell;
        let ids = super::super::identities_for("claude-code", "s", "sh");
        let run = serde_json::from_value(serde_json::json!({
            "session_id": ids.session_id, "workspace": "/repos/work", "admitted": false,
            "started_ms": 1, "started_clock_ms": 1, "before": {"Err": "test"},
            "finished_ms": 2, "changed": ["a.txt"],
        }))
        .unwrap();
        let path = state
            .join("shell")
            .join(format!("{}.run", ids.operation_id));
        crate::fs::local::private_directory(&state.join("shell")).unwrap();
        crate::shell::computed(&state, &ids.operation_id, &run).unwrap();
        let (kept, written) = (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().ino());
        let sync = || crate::shell::sync_computed(&state, &ids.operation_id).unwrap();
        keep(&state, &entry("edit", "s", "b.txt"), || ()).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), written);
        keep(&state, &shell, sync).unwrap();
        let synced = fs::metadata(&path).unwrap().ino();
        assert_ne!(synced, written);
        keep(&state, &shell, sync).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), synced);
        assert_eq!(fs::read(&path).unwrap(), kept);

        fs::remove_file(&path).unwrap();
        shell.request_id = "no-record".into();
        keep(&state, &shell, sync).unwrap();
        assert_eq!(entries(&state).len(), 3);
    }

    #[test]
    fn the_spool_is_bounded_in_entries_and_bytes_and_owner_only() {
        let state = scratch("bounds");
        for n in 0..(MAX_ENTRIES + 10) {
            let mut e = entry(&format!("e{n:04}"), "s", &format!("f{n}.txt"));
            e.created_wall_ms += n as u64;
            let dropped = keep(&state, &e, || ()).unwrap();
            assert_eq!(dropped.contains("no room for 1 older"), n >= MAX_ENTRIES);
        }
        let kept = entries(&state);
        assert_eq!(kept.len(), MAX_ENTRIES);
        assert_eq!(kept[0].entry.request_id, "e0010", "the oldest went first");
        crate::fs::local::check_private_directory(&directory(&state)).unwrap();
        crate::fs::local::private_file(&kept[0].path, false).unwrap();

        let state = scratch("bytes");
        for n in 0..40 {
            let mut e = entry(&format!("b{n:04}"), "s", "x");
            e.created_wall_ms += n as u64;
            e.report = Report::Post {
                result: ToolResult::Succeeded,
                paths: (0..64).map(|p| format!("{p:0>200}")).collect(),
                files: Vec::new(),
            };
            keep(&state, &e, || ()).unwrap();
        }
        let kept = entries(&state);
        let total: u64 = kept.iter().map(|k| k.bytes).sum();
        assert!(total <= MAX_TOTAL_BYTES, "{total}");
        assert!(kept.len() < 40 && kept.last().unwrap().entry.request_id == "b0039");

        fs::write(directory(&state).join("junk.json"), "{}").unwrap();
        fs::write(
            directory(&state).join("big.json"),
            vec![b' '; MAX_ENTRY_BYTES as usize + 1],
        )
        .unwrap();
        let before = entries(&state).len();
        assert!(!directory(&state).join("junk.json").exists());
        assert!(!directory(&state).join("big.json").exists());
        assert_eq!(entries(&state).len(), before);
        let _ = fs::remove_dir_all(scratch("bounds"));
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_report_is_kept_once_and_a_newer_one_of_the_same_files_replaces_it() {
        let state = scratch("once");
        keep(&state, &entry("a1", "alice", "b.txt"), || ()).unwrap();
        let mut tried = entry("a1", "alice", "b.txt");
        tried.tries = 2;
        write_entry(&directory(&state).join("a1.json"), &tried).unwrap();
        keep(&state, &entry("a1", "alice", "b.txt"), || ()).unwrap();
        assert_eq!(
            entries(&state)[0].entry.tries,
            2,
            "kept once, tries and all"
        );
        keep(&state, &entry("b1", "bob", "b.txt"), || ()).unwrap();
        assert_eq!(entries(&state).len(), 2);
        keep(&state, &entry("a2", "alice", "b.txt"), || ()).unwrap();
        let ids: Vec<_> = entries(&state)
            .into_iter()
            .map(|k| k.entry.request_id)
            .collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"a2".to_string()) && ids.contains(&"b1".to_string()));
        let _ = fs::remove_dir_all(&state);
    }
}
