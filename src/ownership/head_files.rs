//! The committed content of many files with two Git processes for every
//! `PART` of them: one lists them, one gives every listed blob. A path that
//! is not answered here is asked for alone (`journal::head_content`).

use super::journal::MAX_FILE_BYTES;
use crate::fs::file_state::version_of;
use langspan_core::FileState;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    time::Instant,
};

/// As many paths of 512 bytes as one listing and one command line can hold.
const PART: usize = 400;

/// Each file's content, `None` when it is over the journal's bound, and in
/// it `None` when the commit does not have the file.
type Contents = BTreeMap<String, Option<Option<Vec<u8>>>>;

/// Each of `paths` answered, with its content in `head`. A file over the
/// bound is known by its listed size, and not read. A directory asked for
/// along with a file in it is not listed itself, so it is not answered.
pub(super) fn contents(root: &Path, paths: &[&str], head: &str, deadline: Instant) -> Contents {
    let parts = paths.chunks(PART);
    parts
        .filter_map(|part| blobs(root, part, head, deadline))
        .flatten()
        .collect()
}

/// The version in `head` of each of `paths` that is answered.
pub(crate) fn states(
    root: &Path,
    paths: &[&str],
    head: Option<&str>,
    deadline: Instant,
) -> BTreeMap<String, FileState> {
    let Some(head) = head else {
        let missing = |path: &&str| ((*path).to_owned(), FileState::Missing);
        return paths.iter().map(missing).collect();
    };
    let files = contents(root, paths, head, deadline).into_iter();
    files
        .filter_map(|(path, file)| Some((path, version_of(file?.as_deref()))))
        .collect()
}

fn blobs(root: &Path, paths: &[&str], head: &str, deadline: Instant) -> Option<Contents> {
    let mut args = vec!["--literal-pathspecs", "ls-tree", "-z", "-l", head, "--"];
    args.extend(paths);
    let listed = crate::git::output(root, &args, deadline, 256 * 1024).ok()?;
    let asked: BTreeSet<&str> = paths.iter().copied().collect();
    let holds_another = |path: &str| {
        let inside = format!("{path}/");
        let next = asked.range(inside.as_str()..).next();
        next.is_some_and(|other| other.starts_with(&inside))
    };
    let mut found: Contents = paths
        .iter()
        .filter(|path| !holds_another(path))
        .map(|path| ((*path).to_owned(), Some(None)))
        .collect();
    let mut wanted = Vec::new();
    for line in listed.split(|byte| *byte == 0).filter(|l| !l.is_empty()) {
        let (meta, path) = std::str::from_utf8(line).ok()?.split_once('\t')?;
        asked.contains(path).then(|| found.remove(path))?;
        let mut fields = meta.split_ascii_whitespace().skip(1);
        let (kind, oid, size) = (fields.next()?, fields.next()?, fields.next()?);
        if kind != "blob" {
            continue;
        }
        match size.parse::<u64>() {
            Ok(size) if size > MAX_FILE_BYTES => {
                found.insert(path.to_owned(), None);
            }
            Ok(_) => wanted.push((path.to_owned(), oid.to_owned())),
            Err(_) => {}
        }
    }
    let read = read(root, wanted, deadline)?;
    found.extend(
        read.into_iter()
            .map(|(path, content)| (path, Some(Some(content)))),
    );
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
                if size > MAX_FILE_BYTES {
                    return Err("Git gave a file of another size than it listed".into());
                }
                let mut content = Vec::new();
                answers.by_ref().take(size + 1).read_to_end(&mut content)?;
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
        let limit = &large[1..];
        for (path, content) in [
            ("plain", &b"one\ntwo\n"[..]),
            ("no newline", b"one"),
            ("empty", b""),
            ("binary é", b"\0\n\xff blob 3\n"),
            ("large", &large),
            ("at the limit", limit),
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
            "at the limit",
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
                assert_eq!(
                    found
                        .get(*path)
                        .cloned()
                        .flatten()
                        .map(Option::unwrap_or_default),
                    alone,
                    "{path}"
                );
            }
        }
        assert!(contents(&root, &paths, "nowhere", deadline).is_empty());
        assert!(contents(&root, &paths, "HEAD", Instant::now()).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn five_thousand_files_of_another_branch_are_all_answered() {
        let base = std::env::temp_dir().join(format!("ls-head-many-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let git = |args: &[&str], input: &str| {
            let mut command = std::process::Command::new("git");
            command.arg("-C").arg(&base).args(args);
            let mut child = command.stdin(std::process::Stdio::piped()).spawn().unwrap();
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(input.as_bytes()).unwrap();
            drop(stdin);
            assert!(child.wait().unwrap().success(), "{args:?}");
        };
        git(&["init", "-q"], "");
        let name = |n: usize| format!("many/file-{n:04}.txt");
        let mut stream =
            String::from("commit refs/heads/side\ncommitter t <t@t> 0 +0000\ndata 0\n");
        for n in 0..5000 {
            stream += &format!("M 644 inline {}\ndata 4\n{n:04}\n", name(n));
        }
        git(&["fast-import", "--quiet"], &stream);
        let names: Vec<String> = (0..5001).map(name).collect();
        let asked: Vec<&str> = names.iter().map(String::as_str).collect();
        let deadline = Instant::now() + Duration::from_secs(20);
        let found = states(&base, &asked, Some("side"), deadline);
        let wrong = (0..5001).filter(|n| {
            let content = (*n < 5000).then(|| format!("{n:04}"));
            let state = version_of(content.as_ref().map(String::as_bytes));
            found.get(&name(*n)) != Some(&state)
        });
        assert_eq!(wrong.count(), 0);
        fs::remove_dir_all(&base).unwrap();
    }

    /// Only the start of the large file's object is left: its size can still
    /// be listed, and reading it would fail the whole run.
    #[test]
    fn a_file_over_the_bound_is_never_read() {
        let base = std::env::temp_dir().join(format!("ls-head-large-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let root = fs::canonicalize(&base).unwrap();
        let git = |args: &[&str]| {
            let mut command = std::process::Command::new("git");
            command.arg("-C").arg(&root).args(["-c", "user.name=t"]);
            command.args(["-c", "user.email=t@t", "-c", "core.hooksPath=/dev/null"]);
            let output = command.args(args).output().unwrap();
            assert!(output.status.success(), "{args:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"]);
        let large: String = (0..MAX_FILE_BYTES / 4).map(|n| format!("{n}\n")).collect();
        fs::write(root.join("large"), large).unwrap();
        fs::write(root.join("small"), "small\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        let oid = git(&["rev-parse", "HEAD:large"]);
        let object = root.join(".git/objects").join(&oid[..2]).join(&oid[2..]);
        let start = fs::read(&object).unwrap()[..4096].to_vec();
        fs::remove_file(&object).unwrap();
        fs::write(&object, start).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let found = contents(&root, &["large", "small"], "HEAD", deadline);
        assert_eq!(found.get("large"), Some(&None));
        assert_eq!(found.get("small"), Some(&Some(Some(b"small\n".to_vec()))));
        fs::remove_dir_all(&root).unwrap();
    }
}
