//! How a briefing names a peer's worktree (issue #674).
use crate::text::quoted;
use std::path::Path;

/// A peer's worktree, quoted: as a path from the reader's own worktree root
/// when that is shorter, such as `"../s1" from yours` for a worktree beside
/// it, and in full otherwise. Only the text is shortened: the wire and the
/// told keys keep the absolute path.
pub(crate) fn text(root: &str, own_root: Option<&str>) -> String {
    let relative = own_root.filter(|own| *own != root).and_then(|own| {
        let to: Vec<_> = Path::new(root).components().collect();
        let from: Vec<_> = Path::new(own).components().collect();
        let common = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
        // Sharing only the filesystem root is no shorter.
        (common > 1).then(|| {
            let mut parts = vec!["..".to_owned(); from.len().saturating_sub(common)];
            if parts.is_empty() {
                parts.push(".".to_owned());
            }
            parts.extend(
                to.iter()
                    .skip(common)
                    .map(|part| part.as_os_str().to_string_lossy().into_owned()),
            );
            parts.join("/")
        })
    });
    match relative.filter(|path| path.len() < root.len()) {
        Some(path) => format!("{} from yours", quoted(&path)),
        None => quoted(root),
    }
}
