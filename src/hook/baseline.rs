use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

const DIR: &str = "baseline";
const MAX_BYTES: u64 = 1 << 20;
const NO_START: &str = "none";
const UNREAD: &str = "?";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Since {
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

pub(super) fn record(state_dir: &Path, root: &Path, session_id: &str, deadline: Instant) {
    let file = path(state_dir, session_id);
    let dir = state_dir.join(DIR);
    if std::fs::symlink_metadata(&file).is_ok()
        || crate::fs::local::private_directory(&dir).is_err()
    {
        return;
    }
    let head = git_out(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        deadline,
        256,
    )
    .map(|head| String::from_utf8_lossy(&head).trim().to_owned())
    .filter(|head| valid_oid(head));
    let start = head.and_then(|head| Some(format!("{head}\0{}", dirty(root, deadline)?)));
    if let Ok(mut out) = crate::fs::local::new_private_file(&file) {
        use std::io::Write;
        let _ = out.write_all(start.as_deref().unwrap_or(NO_START).as_bytes());
    }
}

fn dirty(root: &Path, deadline: Instant) -> Option<String> {
    let overrides = crate::git::filter_overrides(root, deadline).ok()?;
    let mut args: Vec<&str> = overrides.iter().map(String::as_str).collect();
    args.extend([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=all",
        "--no-renames",
    ]);
    let listing = git_out(root, &args, deadline, 1 << 18)?;
    let mut out = String::new();
    for entry in listing.split(|&b| b == 0).filter(|entry| entry.len() > 3) {
        let path = std::str::from_utf8(entry.get(3..)?).ok()?;
        let max = crate::fs::file_state::MAX_VERSION_BYTES;
        let state = crate::fs::file_state::read_within(root, path, max)
            .map(|bytes| crate::fs::file_state::version_of(bytes.as_deref()))
            .and_then(|state| serde_json::to_string(&state).ok());
        out.extend([path, "\0", state.as_deref().unwrap_or(UNREAD), "\0"]);
    }
    (u64::try_from(out.len()).ok()? < MAX_BYTES / 2).then_some(out)
}

fn valid_oid(oid: &str) -> bool {
    crate::git::oid::Oid::is_valid(oid)
}

struct Start {
    oid: String,
    at_ms: u64,
    dirty: BTreeMap<String, String>,
}

fn recorded(state_dir: &Path, session_id: &str) -> Option<Start> {
    let file = path(state_dir, session_id);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let at = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let at_ms = u64::try_from(at.as_millis()).ok()?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut fields = text.split('\0');
    let oid = fields.next()?.trim().to_owned();
    let rest: Vec<&str> = fields.collect();
    let dirty = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[path, state]| ((*path).to_owned(), (*state).to_owned()))
        .collect();
    valid_oid(&oid).then_some(Start { oid, at_ms, dirty })
}

#[cfg(test)]
fn unchanged(
    dirs: (&Path, &Path),
    sessions: &[&str],
    file: &langspan_core::ObservedFile,
    deadline: Instant,
) -> bool {
    since_start(dirs, sessions, file, deadline) == Since::Unchanged
}

pub(super) fn since_start(
    (state_dir, root): (&Path, &Path),
    sessions: &[&str],
    file: &langspan_core::ObservedFile,
    deadline: Instant,
) -> Since {
    let (Some(&me), Some(start)) = (
        sessions.first(),
        sessions
            .iter()
            .find_map(|session| recorded(state_dir, session)),
    ) else {
        return Since::Unknown;
    };
    if !matches!(file.state, langspan_core::FileState::Present { .. }) {
        return Since::Unknown;
    }
    let peer = crate::ownership::worktree::last_peer_write((state_dir, root), me, file);
    if let Some((peer, _)) = peer.clone().filter(|(_, at)| *at >= start.at_ms) {
        return Since::Changed(Some(peer));
    }
    let dirty = start.dirty.get(&file.path);
    let same = match dirty {
        Some(state) => (state != UNREAD)
            .then(|| serde_json::to_string(&file.state).ok().as_ref() == Some(state)),
        None => same_as_commit(root, &start.oid, file, deadline),
    };
    match same {
        Some(true) if dirty.is_some() && peer.is_some() => Since::Unknown,
        Some(true) => Since::Unchanged,
        Some(false) => Since::Changed(None),
        None => Since::Unknown,
    }
}

fn same_as_commit(
    root: &Path,
    oid: &str,
    file: &langspan_core::ObservedFile,
    deadline: Instant,
) -> Option<bool> {
    let path = format!("./{}", file.path);
    let listed = git_out(root, &["ls-tree", "-z", oid, "--", &path], deadline, 4096)?;
    if listed.is_empty() {
        return Some(false);
    }
    let entry = listed.split(|&b| b == b'\t').next().unwrap_or_default();
    let mut fields = entry.split(|&b| b == b' ');
    let (Some(b"blob"), Some(blob)) = (fields.nth(1), fields.next()) else {
        return None;
    };
    let filter = ["check-attr", "filter", "--", &file.path];
    let plain =
        git_out(root, &filter, deadline, 4096).is_some_and(|out| out.ends_with(b": unspecified\n"));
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
    let hash = hash.filter(|_| now.as_ref() == Some(&file.state))?;
    let same = hash.trim_ascii() == blob;
    (same || plain).then_some(same)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_a_full_hex_object_id_is_a_baseline() {
        assert!(valid_oid(&"a".repeat(40)));
        assert!(valid_oid(&"0".repeat(64)));
        assert!(!valid_oid(&"a".repeat(39)));
        assert!(!valid_oid(&format!("{}g", "a".repeat(39))));
        assert!(!valid_oid(""));
    }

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
        dir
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
        record(&state, &dir, "s", deadline);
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
        record(&state, &dir, "s", deadline);
        std::fs::write(dir.join("a.txt"), "x\r\n").unwrap();
        let file = present("a.txt", b"x\r\n");
        assert!(matches!(
            since_start((&state, &dir), &["s"], &file, deadline),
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
    fn a_path_absent_from_the_start_commit_is_a_change_since_the_start() {
        let (dir, state) = (scratch("new"), scratch("new-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        committed(&dir, deadline);
        record(&state, &dir, "s", deadline);
        std::fs::write(dir.join("c.txt"), "new\n").unwrap();
        let file = present("c.txt", b"new\n");
        assert!(matches!(
            since_start((&state, &dir), &["s"], &file, deadline),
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
        record(&state, &dir, "old", deadline);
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
        record(&state, &dir, "new", deadline);
        record(&state, &dir, "old", deadline);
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
        record(&state, &dir, "alice", deadline);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        crate::ownership::worktree::write_for_test(&state, &dir, "bob-1", "bob", "a.txt");
        assert_eq!(
            since_start(
                (&state, &dir),
                &["alice"],
                &present("a.txt", b"x\n"),
                deadline
            ),
            Since::Changed(Some("bob".into()))
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_start_that_could_not_be_read_is_not_replaced_by_a_later_one() {
        let (dir, state) = (scratch("absent"), scratch("absent-state"));
        let deadline = Instant::now() + Duration::from_secs(20);
        std::fs::write(dir.join("a.txt"), "x\n").unwrap();
        record(&state, &dir, "s", deadline);
        committed(&dir, deadline);
        record(&state, &dir, "s", deadline);
        assert!(!unchanged(
            (&state, &dir),
            &["s"],
            &present("a.txt", b"x\n"),
            deadline
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&state);
    }
}
