/// Creates `path` as a directory only this user can use, as the coordinator
/// requires of its state directory: mode 0700.
pub fn private_dir(path: &std::path::Path) {
    std::fs::create_dir(path).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(path, mode).unwrap();
}

pub fn scratch_dir(prefix: &str) -> std::path::PathBuf {
    let parent = scratch_root(std::env::var_os(SCRATCH_ROOT).as_deref());
    scratch_dir_in(&parent, prefix)
}

static SHORT_ROOTS: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

pub const SCRATCH_ROOT: &str = "LANGSPAN_TEST_SCRATCH_ROOT";
pub const SCRATCH_ROOT_NAME_MAX: usize = 4;

pub fn scratch_root(given: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    let tmp = std::fs::canonicalize("/tmp").unwrap();
    given
        .and_then(|root| std::fs::canonicalize(root).ok())
        .filter(|root| {
            root.is_dir()
                && root.parent() == Some(tmp.as_path())
                && root
                    .file_name()
                    .is_some_and(|name| name.len() <= SCRATCH_ROOT_NAME_MAX)
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
}

fn under_tmp_or_scratch_root(parent: Option<&std::path::Path>) -> bool {
    let Some(parent) = parent else { return false };
    let tmp = std::fs::canonicalize("/tmp").ok();
    tmp.as_deref() == Some(parent)
        || tmp.is_some_and(|tmp| scratch_root(Some(parent.as_os_str())) == parent && parent != tmp)
}

pub fn adopt_scratch_dir(path: &std::path::Path) {
    let path = std::fs::canonicalize(path).unwrap();
    if under_tmp_or_scratch_root(path.parent()) {
        SHORT_ROOTS.lock().unwrap().push(path);
    }
}

pub fn scratch_dir_in(parent: &std::path::Path, prefix: &str) -> std::path::PathBuf {
    use std::hash::{BuildHasher, RandomState};

    const ATTEMPTS: u32 = 64;
    let parent = std::fs::canonicalize(parent).unwrap();
    for _ in 0..ATTEMPTS {
        let suffix = RandomState::new().hash_one(()) as u32;
        let path = parent.join(format!("{prefix}-{suffix:08x}"));
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&path)
        };
        match created {
            Ok(()) => {
                if under_tmp_or_scratch_root(Some(&parent)) {
                    SHORT_ROOTS.lock().unwrap().push(path.clone());
                }
                return path;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create {}: {error}", path.display()),
        }
    }
    panic!(
        "could not create a fresh {prefix} directory in {} after {ATTEMPTS} attempts",
        parent.display()
    )
}

/// A path `ls-NAME-PID-N` in the system's temporary directory, canonical
/// (so it matches what the coordinator records on macOS, where `/tmp` is a
/// link) and unique to this process and call. It isn't created.
pub fn scratch_path(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!(
            "ls-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
}

pub const SOCKET_PATH_MAX: usize = 100;
pub const MACOS_TEMP_ROOT: usize = 56;

#[track_caller]
pub fn socket_fits<P: AsRef<std::path::Path>>(state_dir: P) -> P {
    {
        let socket = resolved_socket(state_dir.as_ref());
        let in_short = SHORT_ROOTS
            .lock()
            .unwrap()
            .iter()
            .any(|dir| socket.starts_with(dir));
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        assert!(
            in_short
                || !std::fs::canonicalize("/tmp")
                    .ok()
                    .is_some_and(|tmp| tmp != temp && socket.starts_with(&tmp)),
            "{}: test state under /tmp must come from support::scratch_dir so its socket length is measured the same on Linux and macOS; use support::scratch_dir(prefix)",
            state_dir.as_ref().display()
        );
        let length = socket_length_on_macos(state_dir.as_ref());
        assert!(
            length <= SOCKET_PATH_MAX,
            "{}/daemon.sock would be {length} bytes on macOS (temporary directory {MACOS_TEMP_ROOT} bytes, /tmp 12), over the {SOCKET_PATH_MAX} the coordinator accepts, which is stricter than macOS's 104-byte sun_path.\nUse support::scratch_dir with a short prefix, or shorten the name.",
            state_dir.as_ref().display()
        );
    }
    state_dir
}

fn resolved_socket(state_dir: &std::path::Path) -> std::path::PathBuf {
    let mut existing = std::path::absolute(state_dir).unwrap();
    let mut rest = Vec::new();
    let resolved = loop {
        if let Ok(resolved) = std::fs::canonicalize(&existing) {
            break resolved;
        }
        match existing.file_name() {
            Some(name) => rest.push(name.to_owned()),
            None => break existing,
        }
        existing.pop();
    };
    rest.iter()
        .rev()
        .fold(resolved, |path, name| path.join(name))
        .join("daemon.sock")
}

pub fn socket_length_on_macos(state_dir: &std::path::Path) -> usize {
    let socket = resolved_socket(state_dir);
    let short = SHORT_ROOTS.lock().unwrap().clone();
    if short.iter().any(|dir| socket.starts_with(dir)) {
        let tmp = std::fs::canonicalize("/tmp").unwrap();
        let below = socket.strip_prefix(&tmp).unwrap();
        return "/private/tmp".len() + 1 + below.as_os_str().len();
    }
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    if let Ok(below) = socket.strip_prefix(&temp) {
        return temp.as_os_str().len().max(MACOS_TEMP_ROOT) + 1 + below.as_os_str().len();
    }
    socket.as_os_str().len()
}

pub fn line_place(state: &std::path::Path, root: &std::path::Path) -> std::path::PathBuf {
    let common = std::fs::canonicalize(root.join(".git")).unwrap();
    let mut id = Vec::new();
    for field in ["langspan-hook-id", "v1", "line", common.to_str().unwrap()] {
        id.extend_from_slice(&(field.len() as u64).to_be_bytes());
        id.extend_from_slice(field.as_bytes());
    }
    let file = root.join(".git/line-id");
    std::fs::write(&file, id).unwrap();
    let mut sum = std::process::Command::new("shasum");
    let sum = sum.args(["-a", "256"]).arg(&file).output().unwrap();
    let id = String::from_utf8(sum.stdout).unwrap()[..32].to_owned();
    state.join("line").join(format!("lsh1-line-{id}"))
}

pub fn person_agreed(place: &std::path::Path, address: &str, onto: &str, gate: serde_json::Value) {
    let mut folders = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(folders.recursive(true), 0o700);
    folders.create(place).unwrap();
    let yes =
        serde_json::json!({"remote": "origin", "addresses": [address], "onto": onto, "gate": gate});
    std::fs::write(place.join("agreed"), yes.to_string()).unwrap();
}
