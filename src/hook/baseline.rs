use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DIR: &str = "baseline";
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_OID_BYTES: u64 = 128;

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
    if std::fs::symlink_metadata(&file).is_ok() {
        return;
    }
    let Some(head) = git_out(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        deadline,
        256,
    ) else {
        return;
    };
    let head = String::from_utf8_lossy(&head).trim().to_owned();
    let dir = state_dir.join(DIR);
    if !valid_oid(&head) || crate::fs::local::private_directory(&dir).is_err() {
        return;
    }
    prune(&dir);
    if let Ok(mut out) = crate::fs::local::new_private_file(&file) {
        use std::io::Write;
        let _ = out.write_all(head.as_bytes());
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

pub(super) fn unchanged(
    (state_dir, root): (&Path, &Path),
    sessions: &[&str],
    file: &langspan_core::ObservedFile,
    deadline: Instant,
) -> bool {
    let Some(oid) = sessions
        .iter()
        .find_map(|session| recorded(state_dir, session))
    else {
        return false;
    };
    if !matches!(file.state, langspan_core::FileState::Present { .. }) {
        return false;
    }
    let spec = format!("{oid}:./{}", file.path);
    let limit = usize::try_from(crate::fs::file_state::MAX_VERSION_BYTES + 1).unwrap_or(usize::MAX);
    git_out(root, &["cat-file", "--filters", &spec], deadline, limit)
        .is_some_and(|blob| crate::fs::file_state::version_of(Some(&blob)) == file.state)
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
}
