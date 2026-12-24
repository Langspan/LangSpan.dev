use super::{oid, text, unique_tag};
use crate::git;
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

/// The tree of every tracked and every untracked, unignored file as its raw
/// bytes on disk, built through a private index: the owner's is only read,
/// and no clean or process filter runs. Files whose stat matches the owner's
/// index are not read again, unless its copy cannot answer for the disk.
/// Paths outside a sparse checkout stay as they are in HEAD.
pub fn working_tree(root: &Path, deadline: Instant) -> Result<(Option<String>, String), String> {
    snapshot(root, true, deadline)
        .or_else(|_| rehashed_tree(root, deadline))
        .map_err(|e| e.to_string())
}

pub(crate) fn rehashed_tree(
    root: &Path,
    deadline: Instant,
) -> Result<(Option<String>, String), crate::Error> {
    snapshot(root, false, deadline)
}

fn snapshot(
    root: &Path,
    from_index: bool,
    deadline: Instant,
) -> Result<(Option<String>, String), crate::Error> {
    let tag = unique_tag("index");
    let git_path = |name| {
        let arguments = ["rev-parse", "--path-format=absolute", "--git-path", name];
        text(root, &arguments, deadline)
    };
    let index = PathBuf::from(git_path(&tag)?);
    let _ = fs::remove_file(&index);
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.as_os_str())];
    let result = (|| {
        let head = text(root, &["rev-parse", "--revs-only", "HEAD"], deadline)?;
        let head = (!head.is_empty()).then_some(head);
        let overrides = git::filter_overrides(root, deadline)?;
        let limited = |command: &[&str], limit| {
            let mut arguments: Vec<&str> = overrides.iter().map(String::as_str).collect();
            arguments.extend(["-c", "core.fsmonitor=false", "-c", "core.safecrlf=false"]);
            arguments.extend_from_slice(command);
            git::output_with_env(root, &arguments, &env, deadline, limit)
        };
        let private = |command: &[&str]| limited(command, 256);
        if from_index {
            let size = copy_index(Path::new(&git_path("index")?), &index)
                .map_err(|e| format!("could not copy the index: {e}"))?;
            let flags = limited(&["ls-files", "-v", "-z"], 4 * size + 1024)?;
            let hidden = |entry: &[u8]| matches!(entry.first(), Some(b'S' | b'a'..=b'z'));
            if flags.split(|byte| *byte == 0).any(hidden) {
                return Err("the index hides changes from Git".into());
            }
        }
        match &head {
            Some(head) if from_index => private(&["read-tree", "--reset", head])?,
            Some(head) => private(&["read-tree", head])?,
            None if from_index => return Err("the index has no commit to match".into()),
            None => Vec::new(),
        };
        private(&["-c", "advice.addEmbeddedRepo=false", "add", "-A"])
            .map_err(|e| format!("could not snapshot the working tree: {e}"))?;
        if from_index {
            let converted = converted_paths(&overrides);
            let mut again = vec!["add", "--renormalize", "--"];
            again.extend(converted.iter().map(String::as_str));
            private(&again)?;
        }
        let tree = oid(String::from_utf8_lossy(&private(&["write-tree"])?)
            .trim()
            .to_owned())?;
        Ok((head, tree))
    })();
    let _ = fs::remove_file(&index);
    result
}

/// The copy keeps the original's time: Git reads a file not older than its
/// index again.
fn copy_index(from: &Path, to: &Path) -> std::io::Result<usize> {
    let mut from = fs::File::open(from)?;
    let modified = from.metadata()?.modified()?;
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    let size = std::io::copy(&mut from, &mut to)?;
    to.set_modified(modified)?;
    usize::try_from(size).map_err(std::io::Error::other)
}

/// The files whose stored form can differ from the disk's while their stat
/// matches the index. Not `text=auto`: it leaves stored CRLF alone.
fn converted_paths(overrides: &[String]) -> Vec<String> {
    let filters = overrides
        .iter()
        .filter_map(|o| o.strip_prefix("filter.")?.strip_suffix(".clean="))
        .map(|name| format!("filter={name}"));
    [
        "text",
        "ident",
        "eol=lf !text",
        "eol=crlf !text",
        "crlf !text",
        "crlf=input !text",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(filters)
    .map(|attributes| format!(":(top,attr:{attributes})"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command, time::Duration};

    #[test]
    fn the_tree_from_the_index_is_the_tree_of_every_file_read() {
        let own = super::super::OwnTempDir::new("tree").unwrap();
        let repo = own.path();
        let git = |args: &[&str]| {
            let ran = Command::new("git").arg("-C").arg(repo).args(args).output();
            let ran = ran.unwrap();
            assert!(ran.status.success(), "git {args:?}: {ran:?}");
        };
        let write = |name: &str, text: &str| fs::write(repo.join(name), text).unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        let same = |what: &str, fast: bool| {
            let read = rehashed_tree(repo, deadline).unwrap();
            assert_eq!(working_tree(repo, deadline).unwrap(), read, "{what}");
            let direct = snapshot(repo, true, deadline);
            assert_eq!(direct.is_ok(), fast, "{what}: {direct:?}");
            read.1
        };
        git(&["init", "--quiet"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "user.email", "t@example.com"]);
        write("a", "one\n");
        same("no commit", false);
        for name in ["b", "gone", "hidden", "skipped", "ignored", "clash"] {
            write(name, "one\n");
        }
        write("crlf.txt", "a\r\nb\r\n");
        write("auto.md", "a\r\nb\r\n");
        write("big.bin", "stored\n");
        git(&["add", "-A"]);
        git(&["commit", "--quiet", "-m", "one"]);
        let clean = same("clean", true);
        write("a", "two\n");
        assert_ne!(same("an edit of the same size", true), clean);
        write("new", "new\n");
        fs::remove_file(repo.join("gone")).unwrap();
        write(".gitignore", "ignored\nstaged\n");
        write("ignored", "two\n");
        write("staged", "ignored, but staged\n");
        git(&["add", "-f", "staged"]);
        git(&["add", "-N", "new"]);
        write(
            ".gitattributes",
            "*.txt text\n*.md text=auto\n*.bin filter=swap\n",
        );
        git(&["config", "filter.swap.clean", "tr a-z A-Z"]);
        git(&["config", "filter.swap.smudge", "tr A-Z a-z"]);
        git(&["config", "filter.swap.required", "true"]);
        same("new attributes", true);
        write("big.bin", "stored\n");
        git(&["add", "big.bin"]);
        git(&["commit", "--quiet", "-m", "two"]);
        same("a file stored through a filter", true);
        for (flag, file) in [("assume-unchanged", "hidden"), ("skip-worktree", "skipped")] {
            git(&["update-index", &format!("--{flag}"), file]);
            write(file, "two\n");
            same(flag, false);
            git(&["update-index", &format!("--no-{flag}"), file]);
        }
        write("clash", "ours\n");
        git(&["commit", "--quiet", "-m", "ours", "clash"]);
        git(&["checkout", "--quiet", "-b", "side", "HEAD~1"]);
        write("clash", "side\n");
        git(&["commit", "--quiet", "-m", "side", "clash"]);
        let merge = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["merge", "@{-1}"])
            .output();
        assert!(!merge.unwrap().status.success());
        same("a conflict", true);
    }
}
