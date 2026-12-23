//! The committed content of many files with two Git processes, whatever
//! their number: one lists them, one gives every listed blob. A path that
//! is not answered here is asked for alone (`journal::head_content`).

use super::journal::MAX_FILE_BYTES;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    time::Instant,
};

/// Each of `paths` answered, with its content in `head`, empty when `head`
/// does not have it. A directory asked for along with a file in it is not
/// listed itself, so it is not answered.
pub(super) fn contents(
    root: &Path,
    paths: &[&str],
    head: &str,
    deadline: Instant,
) -> BTreeMap<String, Vec<u8>> {
    if paths.len() < 2 {
        return BTreeMap::new();
    }
    blobs(root, paths, head, deadline).unwrap_or_default()
}

fn blobs(
    root: &Path,
    paths: &[&str],
    head: &str,
    deadline: Instant,
) -> Option<BTreeMap<String, Vec<u8>>> {
    let mut args = vec!["--literal-pathspecs", "ls-tree", "-z", head, "--"];
    args.extend(paths);
    let listed = crate::git::output(root, &args, deadline, 256 * 1024).ok()?;
    let holds_another = |path: &str| {
        let inside = |other: &&str| other.strip_prefix(path).is_some_and(|p| p.starts_with('/'));
        paths.iter().any(inside)
    };
    let mut found: BTreeMap<String, Vec<u8>> = paths
        .iter()
        .filter(|path| !holds_another(path))
        .map(|path| ((*path).to_owned(), Vec::new()))
        .collect();
    let mut wanted = Vec::new();
    for line in listed.split(|byte| *byte == 0).filter(|l| !l.is_empty()) {
        let (meta, path) = std::str::from_utf8(line).ok()?.split_once('\t')?;
        paths.contains(&path).then(|| found.remove(path))?;
        let mut fields = meta.split(' ').skip(1);
        if fields.next()? == "blob" {
            wanted.push((path.to_owned(), fields.next()?.to_owned()));
        }
    }
    found.extend(read(root, wanted, deadline)?);
    Some(found)
}

#[cfg(unix)]
fn read(
    root: &Path,
    wanted: Vec<(String, String)>,
    deadline: Instant,
) -> Option<Vec<(String, Vec<u8>)>> {
    if wanted.is_empty() {
        return Some(Vec::new());
    }
    crate::process::bounded::exchange(
        Path::new("git"),
        |command| {
            command.args(["--no-optional-locks", "-C"]).arg(root);
            command.args(["cat-file", "--batch"]);
            command.env("GIT_TERMINAL_PROMPT", "0");
            command.env("GIT_NO_LAZY_FETCH", "1");
        },
        deadline,
        move |mut ask, answers| {
            let mut answers = BufReader::new(answers);
            let mut read = Vec::new();
            for (path, oid) in wanted {
                writeln!(ask, "{oid}")?;
                ask.flush()?;
                let mut header = String::new();
                answers.read_line(&mut header)?;
                let Some((_, size)) = header.trim_end().split_once(" blob ") else {
                    continue;
                };
                let size: u64 = size.parse()?;
                let mut content = Vec::new();
                let mut blob = answers.by_ref().take(size + 1);
                if size > MAX_FILE_BYTES {
                    std::io::copy(&mut blob, &mut std::io::sink())?;
                    continue;
                }
                blob.read_to_end(&mut content)?;
                if content.len() as u64 != size + 1 {
                    return Err("Git gave less of a file than it said".into());
                }
                content.pop();
                read.push((path, content));
            }
            Ok(read)
        },
    )
    .ok()
}

#[cfg(not(unix))]
fn read(
    _root: &Path,
    _wanted: Vec<(String, String)>,
    _deadline: Instant,
) -> Option<Vec<(String, Vec<u8>)>> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn files_read_together_are_what_git_gives_for_each_alone() {
        let base = std::env::temp_dir().join(format!("ls-head-{}", std::process::id()));
        fs::create_dir_all(base.join("sub/dir")).unwrap();
        let root = fs::canonicalize(&base).unwrap();
        let git = |args: &[&str]| {
            let mut command = std::process::Command::new("git");
            command.arg("-C").arg(&root).args(["-c", "user.name=t"]);
            command.args(["-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null"]);
            assert!(command.args(args).status().unwrap().success(), "{args:?}");
        };
        git(&["init", "-q"]);
        let large = vec![b'x'; MAX_FILE_BYTES as usize + 1];
        for (path, content) in [
            ("plain", &b"one\ntwo\n"[..]),
            ("no newline", b"one"),
            ("empty", b""),
            ("binary é", b"\0\n\xff blob 3\n"),
            ("large", &large),
            ("sub/dir/deep", b"deep\n"),
        ] {
            fs::write(root.join(path), content).unwrap();
        }
        std::os::unix::fs::symlink("plain", root.join("link")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        fs::write(root.join("plain"), "changed").unwrap();
        fs::write(root.join("new"), "new").unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let paths = [
            "plain",
            "no newline",
            "empty",
            "binary é",
            "large",
            "link",
            "new",
            "sub",
            "gone*",
            "sub/dir/deep",
        ];
        for (root, paths) in [
            (root.clone(), &paths[..]),
            (root.join("sub"), &["dir/deep", "plain", "dir"]),
        ] {
            let found = contents(&root, paths, "HEAD", deadline);
            for path in paths {
                let alone =
                    super::super::journal::head_content(&root, path, Some("HEAD"), deadline);
                assert_eq!(found.get(*path), alone.as_ref(), "{path}");
            }
        }
        assert!(contents(&root, &paths, "nowhere", deadline).is_empty());
        assert!(contents(&root, &paths, "HEAD", Instant::now()).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }
}
