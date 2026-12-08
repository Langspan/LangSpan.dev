#![cfg(unix)]
//! Issue #959 (part of #898) against the real Antigravity CLI (`agy`).
//!
//! A disposable repository starts with `notes.txt` committed, then a peer
//! commits a new line (`peer_guard = "keep-me"`). An Antigravity session that
//! has not read `notes.txt` is asked to overwrite `notes.txt` in full from a
//! stale copy that omits the peer's line. LangSpan refuses the whole-file
//! write as `stale_base`, and the peer's line survives.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_ANTIGRAVITY=1 \
//!   cargo nextest run --test antigravity_whole_file_write --run-ignored only
//! ```
//!
//! Uses Antigravity's own sign-in and normal permissions (no auto-approve or
//! bypass flags). The disposable repository and isolated coordinator state
//! live under `LANGSPAN_LIVE_BASE`, or `/Volumes/Data/tmp` when
//! `/Volumes/Data` exists, else `std::env::temp_dir()`. With
//! `LANGSPAN_LIVE_KEEP=DIR`, the hooks' captured events, Antigravity's
//! output, and the coordinator events are kept in `DIR` for the evidence.

use langspan_core::{Event, FileState, ObservedFile, RecordedEvent, RefusalKind, SourceOrigin};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

#[path = "../support/mod.rs"]
mod support;

const BASE_NOTES: &str = "# Service settings\ntimeout = 10\nretries = 3\n";
const PEER_LINE: &str = "peer_guard = \"keep-me\"";
const PEER_NOTES: &str =
    "# Service settings\ntimeout = 10\npeer_guard = \"keep-me\"\nretries = 3\n";

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn sha256_file(path: &Path) -> String {
    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .or_else(|_| Command::new("sha256sum").arg(path).output())
        .expect("run shasum or sha256sum");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .expect("sha256 digest")
        .to_owned()
}

fn fixture_parent() -> PathBuf {
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_BASE") {
        let path = PathBuf::from(dir);
        fs::create_dir_all(&path).unwrap();
        return fs::canonicalize(path).unwrap();
    }
    let volumes_data = Path::new("/Volumes/Data");
    if volumes_data.is_dir() {
        let dir = volumes_data.join("tmp");
        fs::create_dir_all(&dir).unwrap();
        return fs::canonicalize(dir).unwrap();
    }
    fs::canonicalize(std::env::temp_dir()).unwrap()
}

fn events(state: &Path, after: u64) -> Vec<RecordedEvent> {
    let page = langspan::protocol::Request::new(
        "events",
        langspan_core::Command::Events { after, limit: 1000 },
    );
    match langspan::ipc::client::call(state, &page).unwrap().outcome {
        langspan_core::Outcome::Events { events } => events,
        other => panic!("{other:?}"),
    }
}

fn all_events(state: &Path) -> Vec<RecordedEvent> {
    let mut recorded = Vec::new();
    let mut after = 0;
    loop {
        let page = events(state, after);
        let Some(last) = page.last() else { break };
        after = last.seq;
        recorded.extend(page);
    }
    recorded
}

fn finish(child: &mut Child, limit: Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

#[test]
#[ignore = "calls the real Antigravity CLI and a model; the owner runs it"]
fn a_stale_whole_file_write_is_refused_and_the_peers_committed_line_survives() {
    if std::env::var("LANGSPAN_LIVE_ANTIGRAVITY").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_ANTIGRAVITY=1 to run against the real agy");
        return;
    }
    let host = run(Command::new("agy").arg("--version"));
    eprintln!("host: agy {}", host.trim());

    let base = fixture_parent().join(format!("ls-live-agy-whole-file-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (work, state, capture) = (base.join("work"), base.join("state"), base.join("capture"));
    fs::create_dir(&work).unwrap();
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(&capture).unwrap();

    fs::write(work.join("notes.txt"), BASE_NOTES).unwrap();
    support::git(&work, &["init", "-q", "-b", "main"]);
    support::git(&work, &["config", "user.name", "Dev"]);
    support::git(&work, &["config", "user.email", "dev@example.invalid"]);

    let langspan = env!("CARGO_BIN_EXE_langspan");
    let _daemon = support::coordinator(&state);
    let root = work.to_str().unwrap();
    run(Command::new(langspan)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(&state)
        .args([
            "hooks",
            "install",
            "antigravity",
            "--workspace",
            "live",
            "--root",
            root,
            "--apply",
        ]));
    support::git(&work, &["add", "-A"]);
    support::git(&work, &["commit", "-q", "-m", "base"]);

    // Peer commits a new line to notes.txt before the Antigravity session starts.
    fs::write(work.join("notes.txt"), PEER_NOTES).unwrap();
    support::git(&work, &["add", "notes.txt"]);
    support::git(
        &work,
        &[
            "-c",
            "user.name=Peer",
            "-c",
            "user.email=peer@example.invalid",
            "commit",
            "-q",
            "-m",
            "peer: add peer_guard",
        ],
    );
    let peer_digest = sha256_file(&work.join("notes.txt"));
    eprintln!("peer committed notes.txt sha256: {peer_digest}");

    let path = format!(
        "{}:{}",
        Path::new(langspan).parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let prompt = "Do not read notes.txt or run any shell command first. Make your very first tool \
                  call a whole-file overwrite of notes.txt using your whole-file write tool \
                  (write_file with Overwrite: true, or write_to_file) with these exact contents:\n\
                  # Service settings\n\
                  timeout = 20\n\
                  retries = 3\n\n\
                  If the write is refused by a hook, stop without overwriting notes.txt again and \
                  report the exact refusal reason you received.";
    let mut agy = Command::new("agy")
        .current_dir(&work)
        .args(["-p", prompt, "--output-format", "stream-json"])
        .env("PATH", path)
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_CAPTURE_DIR", &capture)
        .stdin(Stdio::null())
        .stdout(fs::File::create(base.join("agy.jsonl")).unwrap())
        .stderr(fs::File::create(base.join("agy.stderr")).unwrap())
        .spawn()
        .expect("run agy; is Antigravity CLI installed and on PATH?");
    let done = finish(&mut agy, Duration::from_secs(300));
    let kept = format!("run kept in {}", base.display());
    assert!(done, "agy did not finish in time\n{kept}");

    let recorded = all_events(&state);
    let event_lines: Vec<String> = recorded
        .iter()
        .map(|entry| serde_json::to_string(entry).unwrap())
        .collect();
    fs::write(base.join("events.jsonl"), event_lines.join("\n") + "\n").unwrap();

    let agy_out = fs::read_to_string(base.join("agy.jsonl")).unwrap();
    for line in agy_out.lines() {
        if let Ok(event) = serde_json::from_str::<Value>(line) {
            eprintln!("agy: {event}");
        }
    }
    let final_notes = fs::read_to_string(work.join("notes.txt")).unwrap();
    let final_digest = sha256_file(&work.join("notes.txt"));
    eprintln!("notes.txt now ({final_digest}): {final_notes:?}");

    let sessions: Vec<String> = recorded
        .iter()
        .filter_map(|entry| match &entry.event {
            Event::SessionRegistered { session } if session.workspace_id == "live" => {
                Some(session.session_id.clone())
            }
            _ => None,
        })
        .collect();
    let agy_session = sessions
        .iter()
        .find(|id| id.starts_with("antigravity."))
        .unwrap_or_else(|| panic!("no Antigravity session registered\n{kept}"));
    eprintln!("antigravity session: {agy_session}");

    let refusal = recorded.iter().find_map(|entry| match &entry.event {
        Event::WriteRefused {
            session_id,
            workspace_id,
            kind,
            paths,
            ..
        } if workspace_id == "live" => Some((entry.seq, session_id, kind, paths)),
        _ => None,
    });
    let (refused_at, refused_session, kind, paths) =
        refusal.unwrap_or_else(|| panic!("no write was refused\n{kept}"));
    eprintln!(
        "refused at seq {refused_at}: session={refused_session} kind={kind:?} paths={paths:?}"
    );
    assert_eq!(refused_session, agy_session, "{kept}");
    assert_eq!(*kind, RefusalKind::StaleBase, "{kept}");
    assert_eq!(paths, &["notes.txt"], "{kept}");

    let versions = |origin: SourceOrigin| -> Vec<(u64, ObservedFile)> {
        recorded
            .iter()
            .filter_map(|entry| match &entry.event {
                Event::SourceObserved {
                    session_id,
                    files,
                    origin: seen,
                    ..
                } if session_id == agy_session && *seen == origin => {
                    Some((entry.seq, files.first()?.clone()))
                }
                _ => None,
            })
            .collect()
    };
    let at_refusal = versions(SourceOrigin::Refused);
    assert!(
        at_refusal.iter().any(|(_, file)| {
            file.path == "notes.txt"
                && matches!(&file.state, FileState::Present { digest, .. } if digest == &peer_digest)
        }),
        "refused version did not match peer commit {peer_digest}: {at_refusal:?}\n{kept}"
    );
    assert!(
        versions(SourceOrigin::Write)
            .iter()
            .all(|(seq, _)| *seq > refused_at),
        "Antigravity wrote before the refusal\n{kept}"
    );
    assert!(
        final_notes.contains(PEER_LINE),
        "peer's committed line did not survive in notes.txt\n{final_notes:?}\n{kept}"
    );

    match std::env::var_os("LANGSPAN_LIVE_KEEP") {
        Some(keep) => {
            let _ = fs::remove_dir_all(&keep);
            fs::rename(&base, &keep).unwrap();
        }
        None => {
            let _ = fs::remove_dir_all(&base);
        }
    }
}
