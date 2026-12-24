//! `git::line_writer`: finished pieces share one write, and a killed writer
//! loses none and lands none twice.
#![cfg(unix)]

mod support;

use langspan::git::line_writer::{Answer, Blob, LineWriter, Piece};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use support::{Owned, git, scratch_dir, try_git, wait_until, write_executable};

const LIMIT: Duration = Duration::from_secs(60);
const LINE: &str = "refs/langspan/line";

struct Repo {
    base: PathBuf,
    /// The commit everybody works on.
    start: String,
}

impl Repo {
    fn new(files: &[(&str, &str)]) -> Self {
        Self::with_ids("sha1", files)
    }

    fn with_ids(format: &str, files: &[(&str, &str)]) -> Self {
        let base = scratch_dir("ls-line-writer");
        let work = base.join("work");
        let format = format!("--object-format={format}");
        git(&base, &["init", "-q", "-b", "main", &format, "work"]);
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["config", "core.logAllRefUpdates", "always"]);
        for (file, text) in files {
            fs::write(work.join(file), text).unwrap();
        }
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "base"]);
        Self::at(base)
    }

    fn at(base: PathBuf) -> Self {
        let start = git(&base.join("work"), &["rev-parse", "main"]);
        let start = start.trim().to_owned();
        Self { base, start }
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn writer(&self) -> LineWriter {
        LineWriter::open(&self.work()).unwrap()
    }

    /// `id`'s piece with `files`, a file without text deleted.
    fn piece(&self, id: &str, files: &[(&str, Option<&str>)]) -> Piece {
        let blob = |text: &str| {
            let file = self.base.join(format!("content-{id}"));
            fs::write(&file, text).unwrap();
            let store = ["hash-object", "-w", "--no-filters", file.to_str().unwrap()];
            let (mode, id) = ("100644".into(), git(&self.work(), &store).trim().into());
            Blob { mode, id }
        };
        Piece {
            id: id.into(),
            base: self.start.clone(),
            author: format!("Agent {id} <{id}@example.invalid>"),
            committer: "Dev <dev@example.invalid>".into(),
            date: "1700000000 +0100".into(),
            message: format!("piece {id}"),
            files: files
                .iter()
                .map(|(path, text)| ((*path).to_owned(), text.map(blob)))
                .collect(),
        }
    }

    fn show(&self, file: &str) -> Option<String> {
        let (found, text) = try_git(&self.work(), &["show", &format!("{LINE}:{file}")]);
        found.then_some(text)
    }

    /// The authors on the line since the start, oldest first.
    fn authors(&self) -> Vec<String> {
        let range = format!("{}..{LINE}", self.start);
        let log = ["log", "--reverse", "--format=%an, %cn", &range];
        let log = git(&self.work(), &log);
        let author = |line: &str| line.strip_suffix(", Dev").unwrap().to_owned();
        log.lines().map(author).collect()
    }

    /// Whether Git's upkeep runs here, or finds that something else is busy.
    fn upkeep(&self) -> bool {
        let run = "-c maintenance.commit-graph.enabled=true \
                   -c maintenance.commit-graph.auto=-1 \
                   -c maintenance.autoDetach=false maintenance run --auto";
        let run: Vec<_> = run.split_whitespace().collect();
        git(&self.work(), &run);
        let graphs = self.work().join(".git/objects/info/commit-graphs");
        graphs.exists()
    }

    fn whole(&self) {
        let (clean, said) = try_git(&self.work(), &["fsck", "--strict", "--no-dangling"]);
        assert!(clean, "{said}");
        for left in ["gc.pid", "objects/maintenance.lock"] {
            assert!(!self.work().join(".git").join(left).exists(), "{left}");
        }
    }
}

/// Lands `pieces` all at once, each from its own thread.
fn finish(writer: &LineWriter, pieces: Vec<Piece>) -> Vec<Answer> {
    std::thread::scope(|scope| {
        let calls = pieces
            .into_iter()
            .map(|piece| scope.spawn(move || writer.finish(piece)));
        let calls: Vec<_> = calls.collect();
        calls.into_iter().map(|call| call.join().unwrap()).collect()
    })
}

fn landed(answers: &[Answer]) -> usize {
    let new = |answer: &&Answer| matches!(answer, Answer::Landed(_));
    answers.iter().filter(new).count()
}

fn twenty(repo: &Repo) -> Vec<Piece> {
    let piece = |n| {
        let (own, line) = (format!("p{n}"), format!("{n}\n"));
        repo.piece(&own, &[(&own, Some(&line))])
    };
    (0..20).map(piece).collect()
}

/// Not a test: the process that the next one kills. It lands one piece, and
/// the others once that one is being written.
#[test]
#[ignore = "started by a_writer_killed_before_it_answers_lands_every_piece_once"]
fn stands_in_for_the_daemon() {
    let Some(base) = std::env::var_os("LINE_WRITER_BASE") else {
        return;
    };
    let repo = Repo::at(base.into());
    let writer = repo.writer();
    let mut pieces = twenty(&repo);
    let rest = pieces.split_off(1);
    std::thread::scope(|scope| {
        scope.spawn(|| println!("answered {}", finish(&writer, pieces).len()));
        let held = repo.base.join("held-1");
        wait_until("the first piece to be written", LIMIT, || held.exists());
        scope.spawn(|| println!("answered {}", finish(&writer, rest).len()));
        wait_until("everybody to wait", LIMIT, || writer.waiting() == 19);
        fs::write(repo.base.join("go-1"), "").unwrap();
    });
}

/// A `git` that stops the first write before it begins and the second one
/// after the line has moved.
fn holding_git(base: &Path) -> PathBuf {
    let bin = base.join("bin");
    fs::create_dir(&bin).unwrap();
    let script = format!(
        r#"#!/bin/sh
PATH='{path}'
hold() {{ : > '{base}/held-'$1; n=0; while [ ! -e '{base}/go-'$1 ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n+1)); done; }}
case " $* " in
  *" fast-import "*) [ -e '{base}/held-1' ] || hold 1; exec git "$@";;
  *" update-ref "*) git "$@"; status=$?; echo moved >> '{base}/moves'
    [ "$(wc -l < '{base}/moves')" -lt 2 ] || hold 2; exit $status;;
esac
exec git "$@"
"#,
        path = std::env::var("PATH").unwrap(),
        base = base.display()
    );
    write_executable(bin.join("git"), script);
    bin
}

#[test]
fn a_writer_killed_before_it_answers_lands_every_piece_once() {
    let repo = Repo::new(&[("person", "one\ntwo\n")]);
    let work = repo.work();
    fs::write(work.join("person"), "one\nstaged\n").unwrap();
    git(&work, &["add", "person"]);
    fs::write(work.join("person"), "half\n").unwrap();
    let persons = || {
        let of = |file: &str| fs::read(work.join(file)).unwrap();
        let branch = git(&work, &["rev-parse", "main"]);
        (of(".git/index"), of("person"), of(".git/HEAD"), branch)
    };
    let before = persons();
    let bin = holding_git(&repo.base).into_os_string();
    let path = [bin, std::env::var_os("PATH").unwrap()];
    let mut daemon = Command::new(std::env::current_exe().unwrap());
    daemon
        .args(["--exact", "stands_in_for_the_daemon", "--ignored"])
        .arg("--nocapture")
        .env("LINE_WRITER_BASE", &repo.base)
        .env("PATH", path.join(std::ffi::OsStr::new(":")))
        .stdout(Stdio::piped())
        .process_group(0);
    let daemon = Owned::spawn(&mut daemon);
    let held = repo.base.join("held-2");
    wait_until("the line to move again", LIMIT, || held.exists());
    let group = format!("-{}", daemon.id());
    let _ = Command::new("kill").args(["-KILL", "--", &group]).output();
    let said = daemon.wait_with_output();
    let said = String::from_utf8_lossy(&said.stdout).into_owned();
    assert_eq!(said.matches("answered").count(), 1, "{said}");

    assert!(!repo.upkeep(), "the killed writer's lock is still there");
    let writer = repo.writer();
    assert!(repo.upkeep(), "Git's upkeep stays switched off");
    let answers = finish(&writer, twenty(&repo));
    let already = |answer: &Answer| matches!(answer, Answer::Already(_));
    assert!(answers.iter().all(already), "{answers:?}");
    let authors: BTreeSet<_> = repo.authors().into_iter().collect();
    assert_eq!((repo.authors().len(), authors.len()), (20, 20));
    let moves = git(&work, &["reflog", "show", "--format=%H", LINE]);
    assert_eq!(moves.lines().count(), 2, "{moves}");
    assert_eq!(persons(), before);
    repo.whole();
}

#[test]
fn a_file_where_another_adds_a_folder_is_a_clash_and_stays() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let first = writer.finish(repo.piece("one", &[("x", Some("file\n"))]));
    assert!(matches!(first, Answer::Landed(_)), "{first:?}");
    let second = writer.finish(repo.piece("two", &[("x/y", Some("inside\n"))]));
    let Answer::Clash { files, kept } = second else {
        panic!("{second:?}");
    };
    assert_eq!(files, ["x"]);
    assert_eq!(repo.show("x").as_deref().map(str::trim), Some("file"));
    let inside = git(&repo.work(), &["show", &format!("{kept}:x/y")]);
    assert_eq!(inside.trim(), "inside");
    assert_eq!(repo.authors(), ["Agent one"]);
    repo.whole();
}

#[test]
fn a_file_renamed_only_in_its_letters_stays_with_either_kind_of_id() {
    for format in ["sha1", "sha256"] {
        let repo = Repo::with_ids(format, &[("readme", "text\n")]);
        git(&repo.work(), &["config", "core.ignorecase", "true"]);
        let renamed = [("README", Some("text\n")), ("readme", None)];
        let answer = repo.writer().finish(repo.piece("one", &renamed));
        assert!(matches!(answer, Answer::Landed(_)), "{answer:?}");
        let files = git(&repo.work(), &["ls-tree", "--name-only", LINE]);
        assert_eq!(files.trim(), "README");
    }
}

/// One is refused on arrival, the other only by Git, in the middle of the
/// group.
#[test]
fn a_bad_piece_among_fifty_comes_back_alone() {
    for late in [false, true] {
        let repo = Repo::new(&[("a", "a\n")]);
        let piece = |n: usize| {
            let own = format!("p{n}");
            let path = if n == 30 && !late { "a/../b" } else { &own };
            let mut piece = repo.piece(&own, &[(path, Some("text\n"))]);
            if n == 30 && late {
                piece.base = "1".repeat(piece.base.len());
            }
            piece
        };
        let answers = finish(&repo.writer(), (0..50).map(piece).collect());
        assert_eq!(landed(&answers), 49, "{answers:?}");
        let Some(Answer::Refused(why)) = answers.get(30) else {
            panic!("{answers:?}");
        };
        let reason = if late { "1111" } else { "a/../b" };
        assert!(why.contains(reason), "{why}");
        assert_eq!(repo.authors().len(), 49);
        repo.whole();
    }
}

#[test]
fn a_piece_that_landed_and_was_deleted_since_does_not_return() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let mut first = repo.piece("one", &[("x", Some("file\n"))]);
    first.message = "add x\n\nCo-Authored-By: Somebody <s@example.invalid>\n".into();
    let Answer::Landed(at) = writer.finish(first.clone()) else {
        panic!("not landed");
    };
    let mut second = repo.piece("two", &[("x", None)]);
    second.base.clone_from(&at);
    assert!(matches!(writer.finish(second), Answer::Landed(_)));
    assert_eq!(writer.finish(first), Answer::Already(at));
    assert_eq!(repo.show("x"), None);
    assert_eq!(repo.authors(), ["Agent one", "Agent two"]);
}

/// The lock is Git's own: empty, and never ours to remove.
#[test]
fn a_piece_waits_for_gits_upkeep_but_not_for_ever() {
    let repo = Repo::new(&[("a", "a\n")]);
    let lock = repo.work().join(".git/objects/maintenance.lock");
    fs::write(&lock, "").unwrap();
    let writer = repo.writer();
    let piece = || repo.piece("one", &[("x", Some("file\n"))]);
    let answer = writer.finish(piece());
    assert!(matches!(&answer, Answer::NotNow(why) if why.contains("Git is busy")));
    assert!(lock.exists() && repo.show("x").is_none());
    fs::remove_file(&lock).unwrap();
    assert!(matches!(writer.finish(piece()), Answer::Landed(_)));
    repo.whole();
}

#[test]
fn hooks_are_not_asked_and_a_signature_is_not_left_out() {
    let repo = Repo::new(&[("a", "a\n")]);
    let work = repo.work();
    let hook = work.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_executable(&hook, "#!/bin/sh\nexit 1\n");
    let writer = repo.writer();
    let first = repo.piece("one", &[("x", Some("1\n"))]);
    let second = repo.piece("two", &[("y", Some("2\n"))]);
    git(&work, &["config", "hook.no.command", "false"]);
    git(&work, &["config", "hook.no.event", "reference-transaction"]);
    assert!(matches!(writer.finish(first), Answer::Landed(_)));
    fs::remove_file(hook).unwrap();
    git(&work, &["config", "commit.gpgSign", "true"]);
    let answer = writer.finish(second);
    assert!(matches!(&answer, Answer::Refused(why) if why.contains("signs its commits")));
}

#[test]
fn a_blob_that_git_removed_is_asked_for_again() {
    let repo = Repo::new(&[("a", "a\n")]);
    let piece = || repo.piece("one", &[("x", Some("file\n"))]);
    let lost = piece();
    git(&repo.work(), &["prune", "--expire=now"]);
    let answer = repo.writer().finish(lost);
    assert!(matches!(answer, Answer::WriteAgain(_)), "{answer:?}");
    assert!(matches!(repo.writer().finish(piece()), Answer::Landed(_)));
    repo.whole();
}

/// Not a test: how long 1 to 1,000 pieces at one instant take.
#[test]
#[ignore = "a measurement"]
fn pieces_at_one_instant() {
    let files: Vec<_> = (0..5_000).map(|n| format!("f{n}")).collect();
    let files: Vec<_> = files.iter().map(|file| (&**file, "text\n")).collect();
    for count in [1, 20, 100, 1_000] {
        let repo = Repo::new(&files);
        let writer = repo.writer();
        for run in 0..5 {
            let piece = |n| {
                let (id, file) = (format!("r{run}n{n}"), format!("f{}", run * 1_000 + n));
                repo.piece(&id, &[(&file, Some(&id))])
            };
            let pieces: Vec<_> = (0..count).map(piece).collect();
            let begin = std::time::Instant::now();
            let answers = finish(&writer, pieces);
            eprintln!("{count} pieces: {:?}", begin.elapsed());
            assert_eq!(landed(&answers), count);
        }
        repo.whole();
    }
}
