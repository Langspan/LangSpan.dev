//! How a briefing names a peer's worktree (issue #674).

use crate::text::quoted;
use std::path::Path;

/// Quote a peer's worktree, using a relative path from `own_root` when shorter.
pub(crate) fn text(root: &str, own_root: Option<&str>) -> String {
    let relative = own_root.filter(|own| *own != root).and_then(|own| {
        let to: Vec<_> = Path::new(root).components().collect();
        let from: Vec<_> = Path::new(own).components().collect();
        let common = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
        // Sharing only the filesystem root is no shorter.
        (common > 1).then(|| {
            let ups = from.len().saturating_sub(common);
            let mut parts = vec!["..".to_owned(); ups];
            if parts.is_empty() {
                parts.push(".".to_owned());
            }
            parts.extend(
                to.iter()
                    .skip(common)
                    .map(|p| p.as_os_str().to_string_lossy().into_owned()),
            );
            parts.join("/")
        })
    });
    match relative.filter(|path| path.len() < root.len()) {
        Some(path) => format!("{} from yours", quoted(&path)),
        None => quoted(root),
    }
}
