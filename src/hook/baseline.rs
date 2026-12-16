use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DIR: &str = "baseline";
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_OID_BYTES: u64 = 128;
const NO_START: &str = "none";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Since {
    Unchanged,
    Changed,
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
    prune(&dir);
    if let Ok(mut out) = crate::fs::local::new_private_file(&file) {
        use std::io::Write;
        let _ = out.write_all(head.as_deref().unwrap_or(NO_START).as_bytes());
    }
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

fn recorded(state_dir: &Path, session_id: &str) -> Option<String> {
    let file = path(state_dir, session_id);
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > MAX_OID_BYTES {
        return None;
    }
    let oid = std::fs::read_to_string(file).ok()?;
    valid_oid(oid.trim()).then(|| oid.trim().to_owned())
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
    let Some(oid) = sessions
        .iter()
        .find_map(|session| recorded(state_dir, session))
    else {
        return Since::Unknown;
    };
    if !matches!(file.state, langspan_core::FileState::Present { .. }) {
        return Since::Unknown;
    }
    let spec = format!("{oid}:./{}", file.path);
    let limit = usize::try_from(crate::fs::file_state::MAX_VERSION_BYTES + 1).unwrap_or(usize::MAX);
    let Some(blob) = git_out(root, &["cat-file", "blob", &spec], deadline, limit) else {
        return Since::Unknown;
    };
    let same = |bytes: &[u8]| crate::fs::file_state::version_of(Some(bytes)) == file.state;
    if same(&blob) || same(&crlf(&blob)) {
        return Since::Unchanged;
    }
    let filter = ["check-attr", "filter", "--", &file.path];
    match git_out(root, &filter, deadline, 4096) {
        Some(out) if out.ends_with(b": unspecified\n") => Since::Changed,
        _ => Since::Unknown,
    }
}

fn crlf(blob: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(blob.len() + blob.len() / 16);
    for (at, &byte) in blob.iter().enumerate() {
        if byte == b'\n' && (at == 0 || blob[at - 1] != b'\r') {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(10_000) {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > MAX_AGE);
        if old && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!unchanged(dirs, &["old"], &present("a.txt", b"y\n"), deadline));
        assert!(unchanged(dirs, &["new"], &present("a.txt", b"y\n"), deadline));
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
