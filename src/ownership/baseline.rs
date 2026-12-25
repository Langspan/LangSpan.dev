use crate::{git::oid::Oid, ownership::journal};
use std::path::{Path, PathBuf};
use std::time::Instant;

const DIR: &str = "baseline";
const MAX_BYTES: u64 = 1 << 20;
const MAX_DIRTY: usize = 4096;
const NO_START: &str = "none";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Since {
    Unchanged,
    Changed(Option<String>),
    Unknown,
}

fn path(state_dir: &Path, session_id: &str) -> PathBuf {
    let name = crate::ids::sha256::hex(&crate::ids::sha256::digest(session_id.as_bytes()));
    state_dir
        .join(DIR)
        .join(name.chars().take(32).collect::<String>())
}

fn git_out(root: &Path, args: &[&str], deadline: Instant, limit: usize) -> Option<Vec<u8>> {
    let (status, out, _) = crate::git::run_with_errors(root, args, &[], deadline, limit).ok()?;
    status.success().then_some(out)
}

#[cfg(test)]
fn record(state_dir: &Path, root: &Path, ids: (&str, &str), deadline: Instant) {
    record_from(crate::shell::now_ms(), state_dir, root, ids, deadline);
}

#[cfg(test)]
fn record_from(
    at_ms: u64,
    state_dir: &Path,
    root: &Path,
    (session_id, by): (&str, &str),
    deadline: Instant,
) {
    begin(at_ms, state_dir, (session_id, by));
    take_picture(state_dir, root, session_id, deadline);
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Begun {
    by: String,
    at_ms: u64,
}

fn begun_path(state_dir: &Path, session_id: &str) -> PathBuf {
    path(state_dir, session_id).with_extension("begun")
}

pub(crate) fn begin(at_ms: u64, state_dir: &Path, (session_id, by): (&str, &str)) {
    let (file, begun) = (
        path(state_dir, session_id),
        begun_path(state_dir, session_id),
    );
    let there = |file: &Path| std::fs::symlink_metadata(file).is_ok();
    if there(&file)
        || there(&begun)
        || crate::fs::local::private_directory(&state_dir.join(DIR)).is_err()
    {
        return;
    }
    let by = by.to_owned();
    if let Ok(note) = serde_json::to_vec(&Begun { by, at_ms })
        && let Ok(mut out) = crate::fs::local::new_private_file(&begun)
    {
        use std::io::Write;
        let _ = out.write_all(&note);
    }
}

pub(crate) fn owes_a_picture(state_dir: &Path, session_id: &str) -> bool {
    std::fs::symlink_metadata(begun_path(state_dir, session_id)).is_ok()
}

fn begun(state_dir: &Path, session_id: &str) -> Option<Begun> {
    let note = std::fs::read(begun_path(state_dir, session_id)).ok()?;
    serde_json::from_slice(&note).ok()
}

#[cfg(test)]
pub(crate) static LISTED: std::sync::Mutex<
    Option<std::sync::mpsc::Sender<std::sync::mpsc::Sender<()>>>,
> = std::sync::Mutex::new(None);

pub(crate) fn take_picture(
    state_dir: &Path,
    root: &Path,
    session_id: &str,
    deadline: Instant,
) -> bool {
    take_pictures(state_dir, root, [session_id], deadline)
}

pub(crate) fn take_pictures<'a>(
    state_dir: &Path,
    root: &Path,
    sessions: impl IntoIterator<Item = &'a str>,
    deadline: Instant,
) -> bool {
    let mut starts: Vec<_> = sessions
        .into_iter()
        .filter_map(|id| Some((id, begun(state_dir, id)?)))
        .collect();
    starts.sort_unstable_by_key(|(_, start)| start.at_ms);
    if starts.is_empty() {
        return true;
    }
    let listed = crate::shell::differing(state_dir, root, deadline);
    #[cfg(test)]
    if let Some(tx) = LISTED.lock().unwrap().take() {
        let (resume, wait) = std::sync::mpsc::channel();
        tx.send(resume).unwrap();
        wait.recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
    }
    let Some((oid, read)) = listed.and_then(|(oid, paths)| Some((oid, versions(root, paths)?)))
    else {
        if Instant::now() >= deadline {
            return false;
        }
        for (id, _) in starts {
            give_up(state_dir, id);
        }
        return true;
    };
    let mut start = Start {
        oid,
        dirty: Dirty::new(),
        by: String::new(),
        at_ms: 0,
        taken_ms: 0,
    };
    let mut files = Vec::new();
    for (path, version) in read {
        let missing = Some(langspan_core::FileState::Missing);
        start.dirty.insert(path.clone(), missing);
        files.push((last_stamp(root, &path), path, version));
    }
    start.taken_ms = crate::shell::now_ms();
    files.sort_unstable_by_key(|(stamp, ..)| *stamp);
    let mut files = files.into_iter().peekable();
    for (id, Begun { by, at_ms }) in starts {
        start.by = by;
        start.at_ms = at_ms;
        while let Some((_, path, version)) = files.next_if(|(stamp, ..)| *stamp <= at_ms) {
            start.dirty.insert(path, version);
        }
        match serde_json::to_vec(&start) {
            Ok(bytes) => keep(state_dir, id, &bytes),
            Err(_) => give_up(state_dir, id),
        }
    }
    true
}

pub(crate) fn give_up(state_dir: &Path, session_id: &str) {
    keep(state_dir, session_id, NO_START.as_bytes());
}

fn keep(state_dir: &Path, session_id: &str, picture: &[u8]) {
    let kept = crate::fs::local::prepare_file(&path(state_dir, session_id), picture)
        .and_then(crate::fs::local::PreparedFile::publish_once);
    if kept.is_ok() {
        let _ = std::fs::remove_file(begun_path(state_dir, session_id));
    }
}

pub(crate) fn stamp_ms(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    u64::try_from(meta.ctime() * 1000 + meta.ctime_nsec() / 1_000_000).ok()
}

fn last_stamp(root: &Path, path: &str) -> u64 {
    Path::new(path)
        .ancestors()
        .take_while(|above| !above.as_os_str().is_empty())
        .filter_map(|above| stamp_ms(&root.join(above)))
        .max()
        .unwrap_or_default()
}

fn versions(root: &Path, paths: Vec<String>) -> Option<Dirty> {
    let max = crate::fs::file_state::MAX_VERSION_BYTES;
    let version = |path: &str| {
        crate::fs::file_state::read_within(root, path, max)
            .map(|bytes| crate::fs::file_state::version_of(bytes.as_deref()))
    };
    (paths.len() <= MAX_DIRTY).then(|| {
        paths
            .into_iter()
            .map(|path| {
                let version = version(&path);
                (path, version)
            })
            .collect()
    })
}

fn last_peer_write(
    (state_dir, root): (&Path, &Path),
    me: &str,
    file: &langspan_core::ObservedFile,
) -> Option<(String, u64)> {
    journal::entries_for(state_dir, root, std::slice::from_ref(&file.path))
        .into_iter()
        .chain(journal::last_edit(state_dir, root, &file.path))
        .filter(|entry| entry.session_id != me && entry.path == file.path)
        .filter(|entry| !entry.partial && entry.after == file.state)
        .max_by_key(|entry| entry.at_ms)
        .map(|entry| (entry.session_id, entry.at_ms))
}

pub(crate) type Dirty = std::collections::BTreeMap<String, Option<langspan_core::FileState>>;

#[derive(serde::Serialize, serde::Deserialize)]
struct Start {
    oid: String,
    dirty: Dirty,
    by: String,
    at_ms: u64,
    taken_ms: u64,
}

fn recorded(state_dir: &Path, session_id: &str) -> Option<Start> {
    let file = path(state_dir, session_id);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let start: Start = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    Oid::is_valid(&start.oid).then_some(start)
}

pub(crate) fn at_the_first_look(
    (state_dir, root): (&Path, &Path),
    session_id: &str,
    deadline: Instant,
) -> Option<(u64, Dirty)> {
    take_picture(state_dir, root, session_id, deadline);
    recorded(state_dir, session_id).map(|start| (start.at_ms, start.dirty))
}

#[cfg(test)]
fn unchanged(
    dirs: (&Path, &Path),
    sessions: &[&str],
    file: &langspan_core::ObservedFile,
    deadline: Instant,
) -> bool {
    since_start(dirs, (sessions, "now"), file, deadline) == Since::Unchanged
}

pub(crate) fn since_start(
    (state_dir, root): (&Path, &Path),
    (sessions, now): (&[&str], &str),
    file: &langspan_core::ObservedFile,
    deadline: Instant,
) -> Since {
    let (Some(&me), Some(start)) = (
        sessions.first(),
        sessions.iter().find_map(|session| {
            if begun(state_dir, session).is_some_and(|begun| begun.by != now) {
                take_picture(state_dir, root, session, deadline);
            }
            recorded(state_dir, session).filter(|start| start.by != now)
        }),
    ) else {
        return Since::Unknown;
    };
    if !matches!(file.state, langspan_core::FileState::Present { .. }) {
        return Since::Unknown;
    }
    let peer = last_peer_write((state_dir, root), me, file);
    if let Some((peer, _)) = peer.as_ref().filter(|(_, at)| *at >= start.at_ms) {
        return Since::Changed(Some(peer.clone()));
    }
    if let Some(at_start) = start.dirty.get(&file.path) {
        return match at_start {
            Some(version) if *version != file.state => Since::Changed(None),
            Some(_) => Since::Unchanged,
            None => Since::Unknown,
        };
    }
    let stamp = stamp_ms(&root.join(&file.path));
    if stamp.is_some_and(|stamp| stamp > start.at_ms && stamp <= start.taken_ms) {
        return Since::Changed(None);
    }
    let path = format!("./{}", file.path);
    let ls_tree = ["ls-tree", "-z", &start.oid, "--", &path];
    let Some(listed) = git_out(root, &ls_tree, deadline, 4096) else {
        return Since::Unknown;
    };
    if !listed.is_empty() {
        let entry = listed.split(|&b| b == b'\t').next().unwrap_or_default();
        let mut fields = entry.split(|&b| b == b' ');
        let (Some(b"blob"), Some(blob)) = (fields.nth(1), fields.next()) else {
            return Since::Unknown;
        };
        let filter = ["check-attr", "filter", "--", &file.path];
        let plain = git_out(root, &filter, deadline, 4096)
            .is_some_and(|out| out.ends_with(b": unspecified\n"));
        let raw = if plain { None } else { Some("--no-filters") };
        let args: Vec<&str> = ["hash-object"]
            .into_iter()
            .chain(raw)
            .chain(["--", &path])
            .collect();
        let hash = git_out(root, &args, deadline, 256);
        let max = crate::fs::file_state::MAX_VERSION_BYTES;
        let now = crate::fs::file_state::read_within(root, &file.path, max)
            .map(|bytes| crate::fs::file_state::version_of(bytes.as_deref()));
        let Some(hash) = hash.filter(|_| now.as_ref() == Some(&file.state)) else {
            return Since::Unknown;
        };
        if hash.trim_ascii() == blob {
            return Since::Unchanged;
        }
        if !plain {
            return Since::Unknown;
        }
    }
    Since::Changed(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_session_without_a_recorded_baseline_has_no_unchanged_file() {
        let state = std::env::temp_dir().join(format!("ls-baseline-{}", std::process::id()));
        let file = langspan_core::ObservedFile {
            path: "a.txt".into(),
            state: crate::fs::file_state::version_of(Some(b"x")),
        };
        assert!(!unchanged(
            (&state, &state),
            &["claude-code.none"],
            &file,
            Instant::now() + Duration::from_secs(5)
        ));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ls-baseline-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn committed(dir: &Path, deadline: Instant) {
        let git = |args: &[&str]| crate::git::output(dir, args, deadline, 1 << 16).unwrap();
        git(&["init", "--quiet"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "init",
        ]);
    }

    fn present(path: &str, bytes: &[u8]) -> langspan_core::ObservedFile {
        langspan_core::ObservedFile {
            path: path.into(),
            state: crate::fs::file_state::version_of(Some(bytes)),
        }
    }

    #[test]
    fn comparing_with_the_start_commit_runs_no_filter_program() {
        let (dir, state) = (scratch("filter"), scratch("filter-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join(".gitattributes"), "a.txt filter=mark\n").unwrap();
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        let marker = state.join("filter-ran");
        let program = format!("touch '{}'; cat", marker.display());
        for setting in ["filter.mark.smudge", "filter.mark.clean"] {
            crate::git::output(&dir, &["config", setting, &program], deadline, 1024).unwrap();
        }
        record(&state, &dir, ("s", "start"), deadline);
        let _ = unchanged((&state, &dir), &["s"], &present("a.txt", b"x\n"), deadline);
        assert!(!marker.exists(), "a filter program ran");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn line_endings_are_equal_only_where_git_converts_them() {
        let (dir, state) = (scratch("eol"), scratch("eol-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join(".gitattributes"), "a.txt -text\nb.txt eol=crlf\n").unwrap();
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        std::fs::write(dir.join("b.txt"), "x\r\n").unwrap();
        committed(&dir, deadline);
        record(&state, &dir, ("s", "start"), deadline);
        std::fs::write(dir.join("a.txt"), "x\r\n").unwrap();
        let file = present("a.txt", b"x\r\n");
        assert!(matches!(
            since_start((&state, &dir), (&["s"], "now"), &file, deadline),
            Since::Changed { .. }
        ));
        assert!(unchanged(
            (&state, &dir),
            &["s"],
            &present("b.txt", b"x\r\n"),
            deadline
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn every_kind_of_checkout_records_what_differs_from_its_commit() {
        let deadline = Instant::now() + Duration::from_secs(60);
        for (format, below, linked) in [
            ("sha1", "", false),
            ("sha1", "sub dir", false),
            ("sha1", "sub dir", true),
            ("sha1", "cafe\u{301}", false),
            ("sha256", "", false),
            ("sha256", "sub dir", true),
        ] {
            let folder = if below.is_empty() { "sub dir" } else { below };
            let (dir, state) = (scratch("kinds"), scratch("kinds-state"));
            let main = std::fs::canonicalize(&dir).unwrap().join("main");
            std::fs::create_dir_all(main.join(folder)).unwrap();
            let git = |root: &Path, args: &[&str]| {
                crate::git::output(root, args, deadline, 1 << 16).unwrap()
            };
            git(&main, &["init", "--quiet", "--object-format", format]);
            std::fs::write(main.join(".gitignore"), "ignored\n").unwrap();
            for name in ["same", "edited", "staged", "gone"] {
                std::fs::write(main.join(folder).join(name), "x\n").unwrap();
            }
            committed(&main, deadline);
            let top = if linked {
                git(&main, &["worktree", "add", "-q", "--detach", "../linked"]);
                main.with_file_name("linked")
            } else {
                main.clone()
            };
            let sub = top.join(folder);
            for name in ["edited", "staged", "new", "ignored"] {
                std::fs::write(sub.join(name), "y\n").unwrap();
            }
            std::fs::write(top.join("above"), "y\n").unwrap();
            std::fs::remove_file(sub.join("gone")).unwrap();
            git(&sub, &["add", "staged"]);
            let root = if below.is_empty() {
                top
            } else {
                top.join(below)
            };
            record(&state, &root, ("s", "start"), deadline);
            let start = recorded(&state, "s").unwrap();
            let mut expected = ["edited", "gone", "new", "staged"]
                .map(str::to_owned)
                .to_vec();
            if below.is_empty() {
                expected = expected
                    .iter()
                    .map(|name| format!("sub dir/{name}"))
                    .collect();
                expected.insert(0, "above".to_owned());
            }
            let found: Vec<String> = start.dirty.keys().cloned().collect();
            assert_eq!(found, expected, "{format} {below} {linked}");
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(&state);
        }
    }

    #[test]
    fn a_path_absent_from_the_start_commit_is_a_change_since_the_start() {
        let (dir, state) = (scratch("new"), scratch("new-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        record(&state, &dir, ("s", "start"), deadline);
        std::fs::write(dir.join("c.txt"), "new\n").unwrap();
        let file = present("c.txt", b"new\n");
        assert!(matches!(
            since_start((&state, &dir), (&["s"], "now"), &file, deadline),
            Since::Changed { .. }
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn an_aged_start_outlives_other_sessions_and_a_resumed_hook() {
        let (dir, state) = (scratch("aged"), scratch("aged-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        record(&state, &dir, ("old", "start"), deadline);
        let aged = std::time::SystemTime::now() - Duration::from_secs(90 * 24 * 3600);
        std::fs::File::options()
            .write(true)
            .open(path(&state, "old"))
            .unwrap()
            .set_modified(aged)
            .unwrap();
        std::fs::write(dir.join("a.txt"), "y\n").unwrap();
        crate::git::output(
            &dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "--quiet",
                "-am",
                "peer",
            ],
            deadline,
            1 << 16,
        )
        .unwrap();
        record(&state, &dir, ("new", "start"), deadline);
        record(&state, &dir, ("old", "start"), deadline);
        let dirs = (state.as_path(), dir.as_path());
        assert!(!unchanged(
            dirs,
            &["old"],
            &present("a.txt", b"y\n"),
            deadline
        ));
        assert!(unchanged(
            dirs,
            &["new"],
            &present("a.txt", b"y\n"),
            deadline
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_peer_writing_a_dirty_file_back_to_the_start_commit_is_a_change_by_that_peer() {
        let (dir, state) = (scratch("dirty"), scratch("dirty-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        std::fs::write(dir.join("a.txt"), "dirty\n").unwrap();
        record(&state, &dir, ("alice", "start"), deadline);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        crate::ownership::worktree::write_for_test(&state, &dir, "bob-1", "bob", "a.txt");
        assert_eq!(
            since_start(
                (&state, &dir),
                (&["alice"], "now"),
                &present("a.txt", b"x\n"),
                deadline
            ),
            Since::Changed(Some("bob".into()))
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_peer_edit_between_registration_and_the_start_capture_is_a_change_by_that_peer() {
        let (dir, state) = (scratch("capture"), scratch("capture-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        std::fs::write(dir.join("a.txt"), "dirty\n").unwrap();
        let registered = crate::shell::now_ms();
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        crate::ownership::worktree::write_for_test(&state, &dir, "bob-1", "bob", "a.txt");
        record_from(registered, &state, &dir, ("alice", "start"), deadline);
        let captured = std::time::SystemTime::now() + Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(path(&state, "alice"))
            .unwrap()
            .set_modified(captured)
            .unwrap();
        assert_eq!(
            since_start(
                (&state, &dir),
                (&["alice"], "now"),
                &present("a.txt", b"x\n"),
                deadline
            ),
            Since::Changed(Some("bob".into()))
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_dirty_file_back_at_the_start_commit_with_no_edit_evidence_is_a_change() {
        let (dir, state) = (scratch("evicted"), scratch("evicted-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        std::fs::write(dir.join("a.txt"), "dirty\n").unwrap();
        record(&state, &dir, ("alice", "start"), deadline);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        assert_eq!(
            since_start(
                (&state, &dir),
                (&["alice"], "now"),
                &present("a.txt", b"x\n"),
                deadline
            ),
            Since::Changed(None)
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_start_that_could_not_be_read_is_not_replaced_by_a_later_one() {
        let (dir, state) = (scratch("absent"), scratch("absent-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        record(&state, &dir, ("s", "start"), deadline);
        committed(&dir, deadline);
        record(&state, &dir, ("s", "start"), deadline);
        assert!(!unchanged(
            (&state, &dir),
            &["s"],
            &present("a.txt", b"x\n"),
            deadline
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_start_kept_by_the_same_call_does_not_count_but_a_parents_earlier_one_does() {
        let (dir, state) = (scratch("same-call"), scratch("same-call-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        record(&state, &dir, ("lead", "start"), deadline);
        record(&state, &dir, ("sub", "now"), deadline);
        let dirs = (state.as_path(), dir.as_path());
        let file = present("a.txt", b"x\n");
        assert_eq!(
            since_start(dirs, (&["sub"], "now"), &file, deadline),
            Since::Unknown
        );
        assert!(unchanged(dirs, &["sub", "lead"], &file, deadline));
        assert!(unchanged(dirs, &["lead"], &file, deadline));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn what_changed_before_the_first_look_is_not_known_from_the_start() {
        let (dir, state) = (scratch("gap"), scratch("gap-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
        for folder in ["old", "aside"] {
            std::fs::create_dir(dir.join(folder)).unwrap();
        }
        for path in ["kept.txt", "back.txt", "late.txt", "old/a.txt"] {
            write(path, "x\n");
        }
        committed(&dir, deadline);
        for path in ["kept.txt", "back.txt", "aside/a.txt"] {
            write(path, "dirty\n");
        }
        std::thread::sleep(Duration::from_millis(5));
        begin(crate::shell::now_ms(), &state, ("s", "start"));
        std::thread::sleep(Duration::from_millis(5));
        write("late.txt", "late\n");
        write("back.txt", "x\n");
        std::fs::rename(dir.join("old"), dir.join("older")).unwrap();
        std::fs::rename(dir.join("aside"), dir.join("old")).unwrap();
        let since = |path: &str, bytes: &[u8]| {
            let dirs = (state.as_path(), dir.as_path());
            since_start(dirs, (&["s"], "now"), &present(path, bytes), deadline)
        };
        assert_eq!(since("kept.txt", b"dirty\n"), Since::Unchanged);
        assert_eq!(since("late.txt", b"late\n"), Since::Changed(None));
        assert_eq!(since("back.txt", b"x\n"), Since::Changed(None));
        assert_eq!(since("old/a.txt", b"dirty\n"), Since::Changed(None));
        assert!(!owes_a_picture(&state, "s"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_look_cut_off_leaves_the_picture_to_the_next_one() {
        let (dir, state) = (scratch("cut"), scratch("cut-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        begin(crate::shell::now_ms(), &state, ("s", "start"));
        assert!(!take_picture(&state, &dir, "s", Instant::now()));
        assert!(owes_a_picture(&state, "s"));
        crate::fs::local::disk_flushes();
        assert!(take_picture(&state, &dir, "s", deadline));
        assert_eq!(crate::fs::local::disk_flushes(), 0);
        let (dirs, file) = ((&*state, &*dir), present("a.txt", b"x\n"));
        assert!(unchanged(dirs, &["s"], &file, deadline));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_picture_runs_no_program_of_the_repository() {
        let (dir, state) = (scratch("programs"), scratch("programs-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        let ran = dir.join("ran");
        std::fs::write(dir.join(".gitattributes"), "*.txt filter=own\n").unwrap();
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        let program = format!("touch '{}'; cat #", ran.display());
        for name in ["core.fsmonitor", "filter.own.clean", "filter.own.process"] {
            crate::git::output(&dir, &["config", name, &program], deadline, 64).unwrap();
        }
        std::fs::write(dir.join("a.txt"), "y\n").unwrap();
        begin(crate::shell::now_ms(), &state, ("s", "start"));
        assert!(take_picture(&state, &dir, "s", deadline));
        assert!(!owes_a_picture(&state, "s"));
        assert!(!ran.exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }
}
