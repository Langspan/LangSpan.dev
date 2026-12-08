//! The errors a failing automatic check's output names at files of its
//! workspace (issue #703), so that the session that edited such a file is
//! told its edit broke the shared build, and the others that it did not.
//!
//! Three forms are read, each an error and never a warning or note:
//! rustc's `error...:` line followed by its ` --> path:line:col`, the
//! `path:line[:col]: error: ...` line of C compilers and many linters, and
//! tsc's `path(line,col): error TS...`. Only a path that names a regular
//! file inside the workspace root is kept; the rest of the output is not
//! read for paths. The output is the command's own text: data, bounded and
//! redacted here, never instructions.

use langspan_core::{BuildError, MAX_BUILD_ERROR_MESSAGE_BYTES, MAX_BUILD_ERRORS};
use std::path::{Component, Path};

/// The first error at each file the output names, at most
/// [`MAX_BUILD_ERRORS`]. `cut`: the start of `output` was dropped, so its
/// first, partial line is not read.
pub(super) fn read(root: &Path, output: &[u8], cut: bool) -> Vec<BuildError> {
    let text = String::from_utf8_lossy(output);
    let mut lines = text.lines();
    if cut {
        lines.next();
    }
    let mut errors: Vec<BuildError> = Vec::new();
    // rustc's error line, waiting for the location on a later line.
    let mut header: Option<&str> = None;
    for line in lines {
        if errors.len() >= MAX_BUILD_ERRORS {
            break;
        }
        let found = if let Some(location) = line.trim_start().strip_prefix("--> ") {
            header
                .take()
                .and_then(|message| error_at(root, location, message))
        } else if is_header(line) {
            header = line.starts_with("error").then_some(line);
            None
        } else {
            compiler_line(root, line)
        };
        if let Some(error) = found
            && !errors.iter().any(|known| known.path == error.path)
        {
            errors.push(error);
        }
    }
    errors
}

/// A rustc diagnostic's first line: `error[E0425]: ...`, `warning: ...`.
fn is_header(line: &str) -> bool {
    ["error", "warning", "note", "help"].iter().any(|kind| {
        line.strip_prefix(kind).is_some_and(|rest| {
            rest.starts_with(": ") || (rest.starts_with('[') && rest.contains("]: "))
        })
    })
}

/// `path:line[:col]: error...`, `path:line[:col]: fatal error...` or
/// `path(line,col): error ...`.
fn compiler_line(root: &Path, line: &str) -> Option<BuildError> {
    let at = [": error", ": fatal error"]
        .iter()
        .filter_map(|mark| line.find(mark))
        .min()?;
    let location = line.get(..at)?;
    let message = line.get(at + 2..)?;
    error_at(root, location, message)
}

/// The error `message` at `location`: `path:line`, `path:line:col` or
/// `path(line,col)`, the path relative to `root` or absolute inside it.
fn error_at(root: &Path, location: &str, message: &str) -> Option<BuildError> {
    let location = location.trim();
    let (path, line) = match location.strip_suffix(')') {
        Some(open) => {
            let (path, numbers) = open.rsplit_once('(')?;
            (path, numbers.split(',').next()?)
        }
        None => {
            let mut parts = location.rsplitn(3, ':');
            let last = parts.next()?;
            let before = parts.next()?;
            match parts.next() {
                // `path:line:col`, unless `before` is part of the path.
                Some(path) if before.parse::<u32>().is_ok() => (path, before),
                _ => (location.rsplit_once(':')?.0, last),
            }
        }
    };
    let line: u32 = line.trim().parse().ok().filter(|line| *line > 0)?;
    Some(BuildError {
        path: workspace_path(root, path)?,
        line,
        message: bounded(message),
    })
}

/// `raw` as a path relative to `root`, when it names a regular file there
/// through no symbolic link, within the core's path rules.
fn workspace_path(root: &Path, raw: &str) -> Option<String> {
    let raw = Path::new(raw.trim());
    let relative = if raw.is_absolute() {
        let canonical = root.canonicalize().ok();
        raw.strip_prefix(root)
            .ok()
            .or_else(|| raw.strip_prefix(canonical.as_ref()?).ok())?
    } else {
        raw
    };
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part.to_str()?),
            _ => return None,
        }
    }
    let path = parts.join("/");
    if path.is_empty() || path.len() > 512 || path.contains(['\\', '\0']) {
        return None;
    }
    // A link in any component, a parent directory too, resolves elsewhere.
    let canonical = root.canonicalize().ok()?.join(&path);
    let file =
        canonical.canonicalize().ok()? == canonical && canonical.symlink_metadata().ok()?.is_file();
    file.then_some(path)
}

/// One line, redacted, without control characters, within the bound.
fn bounded(message: &str) -> String {
    let text = crate::text::redact::redact(message.trim());
    let mut kept = String::new();
    for c in text.chars() {
        let c = if c.is_control() { ' ' } else { c };
        if kept.len() + c.len_utf8() > MAX_BUILD_ERROR_MESSAGE_BYTES {
            break;
        }
        kept.push(c);
    }
    kept.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A temporary workspace, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A temporary workspace holding `files`. Real files, since the
    /// filesystem is what is verified: the reader keeps only paths that
    /// name a regular file inside the root.
    fn workspace(files: &[&str]) -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "ls-build-errors-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        std::fs::create_dir_all(&root).unwrap();
        Scratch(root)
    }

    fn read_text(root: &Path, text: &str) -> Vec<(String, u32, String)> {
        read(root, text.as_bytes(), false)
            .into_iter()
            .map(|error| (error.path, error.line, error.message))
            .collect()
    }

    #[test]
    fn rustc_errors_are_read_at_their_location_and_warnings_are_not() {
        let root = workspace(&["src/cli/run.rs", "src/lib.rs"]);
        let output = "\
warning: unused variable: `x`
  --> src/lib.rs:3:9
   |
error[E0425]: cannot find function `missing` in this scope
  --> src/cli/run.rs:12:5
   |
12 |     missing();
   |     ^^^^^^^ not found in this scope

error: could not compile `langspan` (bin) due to 1 previous error
";
        assert_eq!(
            read_text(root.path(), output),
            [(
                "src/cli/run.rs".to_owned(),
                12,
                "error[E0425]: cannot find function `missing` in this scope".to_owned()
            )]
        );
    }

    #[test]
    fn compiler_and_tsc_error_lines_are_read() {
        let root = workspace(&["lib/a.c", "web/b.ts", "c.go"]);
        let output = format!(
            "lib/a.c:3:5: error: unknown type name 'foo'\n\
             web/b.ts(7,2): error TS2304: Cannot find name 'bar'.\n\
             lib/a.c:9:1: warning: unused\n\
             {}/c.go:4: fatal error: no such file\n",
            root.path().display()
        );
        assert_eq!(
            read_text(root.path(), &output),
            [
                (
                    "lib/a.c".to_owned(),
                    3,
                    "error: unknown type name 'foo'".to_owned()
                ),
                (
                    "web/b.ts".to_owned(),
                    7,
                    "error TS2304: Cannot find name 'bar'.".to_owned()
                ),
                ("c.go".to_owned(), 4, "fatal error: no such file".to_owned()),
            ]
        );
    }

    #[cfg(unix)] // Unix only: Windows needs a privilege to make a symbolic link.
    #[test]
    fn only_regular_files_inside_the_root_are_kept() {
        let root = workspace(&["in.rs"]);
        let outside = workspace(&["out.rs"]);
        std::os::unix::fs::symlink(outside.path().join("out.rs"), root.path().join("link.rs"))
            .unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("linked")).unwrap();
        std::fs::create_dir(root.path().join("dir")).unwrap();
        let output = format!(
            "../out.rs:1:1: error: a\n\
             {}/out.rs:1:1: error: b\n\
             link.rs:1:1: error: c\n\
             linked/out.rs:1:1: error: through a linked directory\n\
             dir:1:1: error: d\n\
             missing.rs:1:1: error: e\n\
             in.rs:0:1: error: line zero\n\
             ./in.rs:2:1: error: kept\n",
            outside.path().display()
        );
        assert_eq!(
            read_text(root.path(), &output),
            [("in.rs".to_owned(), 2, "error: kept".to_owned())]
        );
    }

    #[test]
    fn errors_are_bounded_one_per_file_and_their_messages_redacted() {
        let files: Vec<String> = (0..=MAX_BUILD_ERRORS).map(|n| format!("f{n}.rs")).collect();
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        let root = workspace(&names);
        let mut output = String::from("f0.rs:1:1: error: first\nf0.rs:2:1: error: second\n");
        for file in &files {
            output.push_str(&format!("{file}:5:1: error: {}\n", "é".repeat(300)));
        }
        output.push_str(concat!(
            "f9.rs:1:1: error: token ",
            "ghp",
            "_abcdefghijklmnopqrstuvwxyz0123456789\n"
        ));
        let errors = read(root.path(), output.as_bytes(), false);
        assert_eq!(errors.len(), MAX_BUILD_ERRORS);
        assert_eq!(errors[0].message, "error: first");
        assert!(
            errors
                .iter()
                .all(|error| error.message.len() <= MAX_BUILD_ERROR_MESSAGE_BYTES)
        );
        let root = workspace(&["s.rs"]);
        let secret = read(
            root.path(),
            concat!(
                "s.rs:1:1: error: token ",
                "ghp",
                "_abcdefghijklmnopqrstuvwxyz0123456789\n"
            )
            .as_bytes(),
            false,
        );
        assert!(!secret[0].message.contains("ghp_abcdef"), "{secret:?}");
        // A cut output's first line can be the end of a longer one.
        assert!(read(root.path(), b"s.rs:1:1: error: partial\n", true).is_empty());
    }
}
