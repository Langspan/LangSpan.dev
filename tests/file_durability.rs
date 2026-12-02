//! State-file replacement checks for invariant S16.
//!
//! Exercises concurrent multi-thread replacements, owner-only (`0600`)
//! permissions, symbolic-link and non-regular-target refusal, and
//! temporary-file cleanup through public shell state-file entry points.
//!
//! Scope: these tests check in-process replacement behavior and error cleanup
//! on the host filesystem. They do not inject power-loss faults, verify
//! hardware write-cache flushing beyond OS `File::sync_all`, or establish
//! parent-directory durability on Windows or Unix filesystems that reject
//! directory `fsync`.

use langspan::shell::{self, Record};
use langspan_core::{FileKind, FileState};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    base: PathBuf,
    state: PathBuf,
    work: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ls-durability-{name}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        let state = base.join("state");
        let work = base.join("work");
        fs::create_dir_all(&work).unwrap();
        fs::create_dir_all(&state).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
            fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        }
        Self { base, state, work }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn present(digest_char: char) -> FileState {
    FileState::Present {
        digest: std::iter::repeat_n(digest_char, 64).collect(),
        kind: FileKind::Regular,
    }
}

fn sample_record(session_id: &str, workspace: &Path, started_ms: u64, command: &str) -> Record {
    serde_json::from_value(serde_json::json!({
        "session_id": session_id,
        "workspace": shell::workspace_identity(workspace),
        "started_ms": started_ms,
        "admitted": true,
        "before": { "Err": "synthetic" },
        "finished_ms": null,
        "changed": null,
        "named": ["src/lib.rs"],
        "command": command,
    }))
    .unwrap()
}

/// Recursively lists every file under `dir`, asserting that no temporary file
/// remains and that every regular file is owner-only (`0600`) on Unix.
fn assert_clean_and_owner_only(dir: &Path) -> usize {
    let mut files = 0;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for item in entries {
        let entry = item.unwrap();
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".tmp-"),
            "leftover temporary file in {}: {name}",
            dir.display()
        );
        let meta = fs::symlink_metadata(&path).unwrap();
        if meta.is_dir() {
            files += assert_clean_and_owner_only(&path);
        } else if meta.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    meta.permissions().mode() & 0o777,
                    0o600,
                    "state file {} must be 0600",
                    path.display()
                );
            }
            files += 1;
        }
    }
    files
}

#[test]
fn concurrent_shell_change_notes_never_collide_and_stay_valid_and_owner_only() {
    let scratch = Scratch::new("notes");
    shell::note_changes(
        &scratch.state,
        &scratch.work,
        "init-session",
        Some("init-cmd"),
        &[("src/shared.rs".to_owned(), present('0'))],
    )
    .unwrap();

    let writers = 4;
    let readers = 2;
    let iterations = 25;
    let barrier = Arc::new(Barrier::new(writers + readers));
    let done = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicUsize::new(0));

    std::thread::scope(|scope| {
        let mut writer_handles = Vec::new();
        for writer in 0..writers {
            let state = scratch.state.clone();
            let work = scratch.work.clone();
            let barrier = Arc::clone(&barrier);
            writer_handles.push(scope.spawn(move || {
                barrier.wait();
                let digit = char::from_digit((writer + 1) as u32, 16).unwrap();
                for iter in 0..iterations {
                    let session = format!("session-{writer}");
                    let command = format!("cmd-{writer}-{iter}");
                    let files = vec![("src/shared.rs".to_owned(), present(digit))];
                    shell::note_changes(&state, &work, &session, Some(&command), &files)
                        .expect("concurrent note_changes must never collide");
                }
            }));
        }

        let mut reader_handles = Vec::new();
        for _ in 0..readers {
            let state = scratch.state.clone();
            let work = scratch.work.clone();
            let barrier = Arc::clone(&barrier);
            let done = Arc::clone(&done);
            let reads = Arc::clone(&reads);
            reader_handles.push(scope.spawn(move || {
                barrier.wait();
                while !done.load(Ordering::Acquire) {
                    let note = shell::change_note(&state, &work, "src/shared.rs")
                        .expect("change_note must always observe a complete note");
                    let valid = note.session_id == "init-session"
                        || note.session_id.starts_with("session-");
                    assert!(valid, "unexpected note session: {:?}", note);
                    reads.fetch_add(1, Ordering::Relaxed);
                }
            }));
        }

        for handle in writer_handles {
            handle.join().unwrap();
        }
        done.store(true, Ordering::Release);
        for handle in reader_handles {
            handle.join().unwrap();
        }
    });

    assert!(reads.load(Ordering::Relaxed) > 0);
    let final_note = shell::change_note(&scratch.state, &scratch.work, "src/shared.rs").unwrap();
    assert!(final_note.session_id.starts_with("session-"));
    let count = assert_clean_and_owner_only(&scratch.state.join("shell-changes"));
    assert_eq!(count, 1);
}

#[test]
fn concurrent_shell_records_and_edit_marks_never_collide_and_leave_no_temp_files() {
    let scratch = Scratch::new("records-marks");
    let now = shell::now_ms();
    let initial = sample_record("init", &scratch.work, now, "echo init");
    shell::start(&scratch.state, "shared-op", &initial).unwrap();

    let writers = 4;
    let readers = 2;
    let iterations = 20;
    let barrier = Arc::new(Barrier::new(writers + readers));
    let done = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicUsize::new(0));

    std::thread::scope(|scope| {
        let mut writer_handles = Vec::new();
        for writer in 0..writers {
            let state = scratch.state.clone();
            let work = scratch.work.clone();
            let barrier = Arc::clone(&barrier);
            writer_handles.push(scope.spawn(move || {
                barrier.wait();
                for iter in 0..iterations {
                    let session = format!("session-{writer}");
                    let record = sample_record(
                        &session,
                        &work,
                        now + iter as u64,
                        &format!("cargo check --iter {writer}-{iter}"),
                    );
                    shell::computed(&state, "shared-op", &record)
                        .expect("concurrent shell::computed must never collide");

                    let before = BTreeMap::from([("src/lib.rs".to_owned(), Some(present('a')))]);
                    shell::edit_started(&state, "shared-edit", &session, &work, before)
                        .expect("concurrent edit_started must never collide");
                }
            }));
        }

        let mut reader_handles = Vec::new();
        for _ in 0..readers {
            let state = scratch.state.clone();
            let barrier = Arc::clone(&barrier);
            let done = Arc::clone(&done);
            let reads = Arc::clone(&reads);
            reader_handles.push(scope.spawn(move || {
                barrier.wait();
                while !done.load(Ordering::Acquire) {
                    let loaded = shell::load(&state, "shared-op")
                        .expect("shell::load must always observe a complete record");
                    assert!(
                        loaded.session_id == "init" || loaded.session_id.starts_with("session-"),
                        "unexpected record: {:?}",
                        loaded
                    );
                    reads.fetch_add(1, Ordering::Relaxed);
                }
            }));
        }

        for handle in writer_handles {
            handle.join().unwrap();
        }
        done.store(true, Ordering::Release);
        for handle in reader_handles {
            handle.join().unwrap();
        }
    });

    assert!(reads.load(Ordering::Relaxed) > 0);
    let finished = sample_record("final", &scratch.work, now, "echo done");
    shell::finish(&scratch.state, "shared-op", &finished).unwrap();
    let final_record = shell::load(&scratch.state, "shared-op").unwrap();
    assert_eq!(final_record.session_id, "final");

    let after = BTreeMap::from([("src/lib.rs".to_owned(), Some(present('b')))]);
    shell::edit_finished(&scratch.state, "shared-edit", "final", &scratch.work, after).unwrap();

    let count = assert_clean_and_owner_only(&scratch.state.join("shell"));
    assert_eq!(
        count, 2,
        "expected one finished run record and one edit mark"
    );
}

#[cfg(unix)]
#[test]
fn shell_state_writes_refuse_symlink_targets_and_symlink_parents() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let scratch = Scratch::new("symlinks");
    let outside = scratch.base.join("outside.txt");
    fs::write(&outside, b"untouched").unwrap();

    // Symlinked change-notes parent directory is refused without writing to target.
    let target_dir = scratch.base.join("target-notes");
    fs::create_dir(&target_dir).unwrap();
    fs::set_permissions(&target_dir, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&target_dir, scratch.state.join("shell-changes")).unwrap();
    assert!(
        shell::note_changes(
            &scratch.state,
            &scratch.work,
            "alice",
            Some("echo hi"),
            &[("a.txt".to_owned(), present('1'))],
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(&target_dir).unwrap().count(), 0);
    fs::remove_file(scratch.state.join("shell-changes")).unwrap();

    // Create a legitimate change note, replace it with a symlink, and confirm refusal.
    shell::note_changes(
        &scratch.state,
        &scratch.work,
        "alice",
        Some("echo first"),
        &[("a.txt".to_owned(), present('1'))],
    )
    .unwrap();
    let ws_notes_dir = fs::read_dir(scratch.state.join("shell-changes"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let note_file = fs::read_dir(&ws_notes_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::remove_file(&note_file).unwrap();
    symlink(&outside, &note_file).unwrap();
    assert!(
        shell::note_changes(
            &scratch.state,
            &scratch.work,
            "alice",
            Some("echo second"),
            &[("a.txt".to_owned(), present('2'))],
        )
        .is_err()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    assert!(
        fs::symlink_metadata(&note_file)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(assert_clean_and_owner_only(&ws_notes_dir), 0);

    // Symlinked edit-mark parent directory is refused without writing to target.
    let shell_dir = scratch.state.join("shell");
    fs::create_dir(&shell_dir).unwrap();
    fs::set_permissions(&shell_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let target_edits = scratch.base.join("target-edits");
    fs::create_dir(&target_edits).unwrap();
    fs::set_permissions(&target_edits, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&target_edits, shell_dir.join("edits")).unwrap();
    let before = BTreeMap::from([("a.txt".to_owned(), Some(present('1')))]);
    assert!(
        shell::edit_started(
            &scratch.state,
            "op-parent",
            "alice",
            &scratch.work,
            before.clone()
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(&target_edits).unwrap().count(), 0);
    fs::remove_file(shell_dir.join("edits")).unwrap();

    // Symlinked edit-mark target file is refused without touching target or leaving temps.
    let edits_dir = shell_dir.join("edits");
    fs::create_dir(&edits_dir).unwrap();
    fs::set_permissions(&edits_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let mark_link = edits_dir.join("op-link.json");
    symlink(&outside, &mark_link).unwrap();
    assert!(
        shell::edit_started(&scratch.state, "op-link", "alice", &scratch.work, before).is_err()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    assert!(
        fs::symlink_metadata(&mark_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(assert_clean_and_owner_only(&edits_dir), 0);

    // Symlinked shell run record target is refused without touching target or leaving temps.
    let run_link = shell_dir.join("op-run.run");
    symlink(&outside, &run_link).unwrap();
    let record = sample_record("alice", &scratch.work, shell::now_ms(), "echo hi");
    assert!(shell::start(&scratch.state, "op-run", &record).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    assert!(
        fs::symlink_metadata(&run_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(assert_clean_and_owner_only(&shell_dir), 0);
}

#[test]
fn shell_state_writes_refuse_directory_targets_and_leave_no_temp_files() {
    let scratch = Scratch::new("dir-targets");
    let shell_dir = scratch.state.join("shell");
    let edits_dir = shell_dir.join("edits");
    fs::create_dir_all(&edits_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&shell_dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&edits_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }

    let assert_no_tmp_files = |dir: &Path| {
        for item in fs::read_dir(dir).unwrap() {
            let name = item.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.contains(".tmp-"),
                "leftover temporary file in {}: {name}",
                dir.display()
            );
        }
    };

    // Existing directory at shell run record path: refused, untouched, no temp leaked.
    let run_dir = shell_dir.join("op-dir.run");
    fs::create_dir(&run_dir).unwrap();
    let run_sentinel = run_dir.join("keep");
    fs::write(&run_sentinel, b"stay").unwrap();
    let record = sample_record("alice", &scratch.work, shell::now_ms(), "echo hi");
    assert!(shell::start(&scratch.state, "op-dir", &record).is_err());
    assert!(run_dir.is_dir());
    assert_eq!(fs::read(&run_sentinel).unwrap(), b"stay");
    assert_no_tmp_files(&shell_dir);

    // Existing directory at edit mark path: refused, untouched, no temp leaked.
    let mark_dir = edits_dir.join("op-dir.json");
    fs::create_dir(&mark_dir).unwrap();
    let mark_sentinel = mark_dir.join("keep");
    fs::write(&mark_sentinel, b"stay").unwrap();
    let before = BTreeMap::from([("a.txt".to_owned(), Some(present('1')))]);
    assert!(shell::edit_started(&scratch.state, "op-dir", "alice", &scratch.work, before).is_err());
    assert!(mark_dir.is_dir());
    assert_eq!(fs::read(&mark_sentinel).unwrap(), b"stay");
    assert_no_tmp_files(&edits_dir);

    // Existing directory at change note path: refused, untouched, no temp leaked.
    shell::note_changes(
        &scratch.state,
        &scratch.work,
        "alice",
        Some("echo first"),
        &[("a.txt".to_owned(), present('1'))],
    )
    .unwrap();
    let ws_notes_dir = fs::read_dir(scratch.state.join("shell-changes"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let note_path = fs::read_dir(&ws_notes_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::remove_file(&note_path).unwrap();
    fs::create_dir(&note_path).unwrap();
    let note_sentinel = note_path.join("keep");
    fs::write(&note_sentinel, b"stay").unwrap();
    assert!(
        shell::note_changes(
            &scratch.state,
            &scratch.work,
            "alice",
            Some("echo second"),
            &[("a.txt".to_owned(), present('2'))],
        )
        .is_err()
    );
    assert!(note_path.is_dir());
    assert_eq!(fs::read(&note_sentinel).unwrap(), b"stay");
    assert_no_tmp_files(&ws_notes_dir);
}
