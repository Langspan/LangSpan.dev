use super::*;

/// The workspace key of an existing path a tool looked at, if it is one.
pub(super) fn looked_key(root: &Path, cwd: Option<&str>, path: &str) -> Option<String> {
    let key = file_key(root, cwd, path).ok()?;
    let inside_git = Path::new(&key)
        .components()
        .next()
        .is_some_and(|first| first.as_os_str() == ".git");
    (!inside_git && root.join(&key).symlink_metadata().is_ok()).then_some(key)
}
