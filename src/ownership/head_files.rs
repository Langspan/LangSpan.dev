//! The committed content of many files with two Git processes for every
//! `PART` of them: one lists them, one gives every listed blob. A path that
//! is not answered here is asked for alone (`journal::head_content`).

use super::journal::MAX_FILE_BYTES;
use crate::fs::local::private_directories;
use langspan_core::FileState;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    time::Instant,
};

/// As many paths of 512 bytes as one listing and one command line can hold.
const PART: usize = 400;
const PLAIN: &str = "--literal-pathspecs -c core.hooksPath=/dev/null -c core.fileMode=false \
    -c hook.post-index-change.enabled=false -c core.splitIndex=false -c core.fsmonitor=false \
    -c core.safecrlf=false -c core.sparseCheckout=false";

/// Each file's content, `None` when it is over the journal's bound.
type Contents = BTreeMap<String, Option<Vec<u8>>>;

/// Each of `paths` answered, with its content in `head`, empty when `head`
/// does not have it. A file over the bound is not read. A directory asked for
/// along with a file in it is not listed itself, so it is not answered.
pub(super) fn contents(root: &Path, paths: &[&str], head: &str, deadline: Instant) -> Contents {
    let parts = paths.chunks(PART);
    parts
        .filter_map(|part| blobs(root, part, head, deadline))
        .flatten()
        .collect()
}

/// Whether Git finds each of `files`, still as seen, unchanged from `head`.
pub(crate) fn unchanged(
    (state_dir, root): (&Path, &Path),
    files: &[(&str, &FileState)],
    head: Option<&str>,
    deadline: Instant,
) -> Option<BTreeMap<String, bool>> {
    if files.is_empty() {
        return Some(BTreeMap::new());
    }
    let index = state_dir.join(format!("git-index/{}.compare", crate::shell::run_nonce()));
    let by = deadline - deadline.saturating_duration_since(Instant::now()) / 4;
    let git = |args: Vec<&str>| {
        let args: Vec<&str> = PLAIN.split_whitespace().chain(args).collect();
        let env = [("GIT_INDEX_FILE", index.as_os_str())];
        crate::git::output_with_env(root, &args, &env, by, files.len() * 2048).ok()
    };
    let list = || {
        private_directories(index.parent()?).ok()?;
        for part in files.chunks(PART).filter(|_| head.is_some()) {
            let mut ask = vec!["reset", "-q", head?, "--"];
            ask.extend(part.iter().map(|(path, _)| path));
            git(ask)?;
        }
        git(vec!["ls-files", "-ztcmd"])
    };
    let listed = list();
    let _ = std::fs::remove_file(&index);
    let listed: BTreeSet<&[u8]> = listed.as_ref()?.split(|byte| *byte == 0).collect();
    let is = |tag: char, path: &str| listed.contains(format!("{tag} {path}").as_bytes());
    let answer = |(path, seen): &(&str, &FileState)| {
        let as_seen = || crate::shell::version(root, path).as_ref() == Some(*seen);
        let same = match is('H', path) {
            false => **seen == FileState::Missing,
            true => as_seen().then(|| !is('C', path) && !is('R', path))?,
        };
        Some(((*path).to_owned(), same))
    };
    Some(files.iter().filter_map(answer).collect())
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
        .map(|path| ((*path).to_owned(), Some(Vec::new())))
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
    let read = read(root, wanted, MAX_FILE_BYTES, deadline)?;
    found.extend(
        read.into_iter()
            .map(|(path, content)| (path, Some(content))),
    );
    Some(found)
}

pub(crate) fn read(
    root: &Path,
    wanted: Vec<(String, String)>,
    max: u64,
    deadline: Instant,
) -> Option<Vec<(String, Vec<u8>)>> {
    if wanted.is_empty() {
        return Some(Vec::new());
    }
    let agents = crate::git::agents::guarded(root).ok()?;
    crate::process::bounded::exchange(
        Path::new("git"),
        |command| {
            command.args(["--no-optional-locks", "-C"]).arg(root);
            command.args(["cat-file", "--batch"]);
            command.env("GIT_TERMINAL_PROMPT", "0");
            command.env("GIT_NO_LAZY_FETCH", "1");
            command.envs(agents.map(|agents| ("GIT_DIR", agents.git)));
        },
        deadline,
        move |mut ask, answers| {
            let mut answers = BufReader::new(answers);
            let mut read = Vec::new();
            for (path, name) in wanted.into_iter().filter(|(_, name)| !name.contains('\n')) {
                writeln!(ask, "{name}")?;
                ask.flush()?;
                let mut header = String::new();
                answers.read_line(&mut header)?;
                let header = header.strip_suffix('\n').ok_or("cut off")?;
                let (kind, size) = header.rsplit_once(' ').ok_or("no answer")?;
                let Ok(size) = size.parse::<u64>() else {
                    continue;
                };
                if size > max || !kind.ends_with(" blob") {
                    std::io::copy(&mut answers.by_ref().take(size + 1), &mut std::io::sink())?;
                    continue;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn git_is_not_started_to_compare_no_files() {
        let nowhere = Path::new("/nonexistent/langspan");
        let deadline = Instant::now() + Duration::from_secs(20);
        let compared = unchanged((nowhere, nowhere), &[], Some("HEAD"), deadline);
        assert_eq!(compared, Some(BTreeMap::new()));
    }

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
                assert_eq!(found.get(*path).cloned().flatten(), alone, "{path}");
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
        let gone = FileState::Missing;
        let asked: Vec<_> = names.iter().map(|name| (name.as_str(), &gone)).collect();
        let deadline = Instant::now() + Duration::from_secs(20);
        let found =
            unchanged((&base.join("state"), &base), &asked, Some("side"), deadline).unwrap();
        let wrong = (0..5001).filter(|n| found.get(&name(*n)) != Some(&(*n == 5000)));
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
        assert_eq!(found.get("small"), Some(&Some(b"small\n".to_vec())));
        fs::remove_dir_all(&root).unwrap();
    }
}
