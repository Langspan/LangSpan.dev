//! `git::line_writer`: finished pieces share one write, a bad one leaves by
//! making the line again, and a killed writer loses none and lands none twice.
#![cfg(unix)]

use crate::support;

use langspan::git::line_writer::{Answer, LineWriter, Piece};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use support::{git, scratch_dir, try_git, wait_until, write_executable};

const LIMIT: Duration = Duration::from_secs(60);
const LINE: &str = "refs/langspan/line";
const MAIN: &str = "refs/heads/main";
const OUT: &str = "refs/langspan/out/";

/// A commit to make: its author, its parent, and its files, one without text
/// deleted.
type Work<'a> = (&'a str, &'a str, Vec<(&'a str, Option<&'a str>)>);

struct Repo {
    base: PathBuf,
    /// Main, the commit that everybody begins on.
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
        let start = git(&base.join("work"), &["rev-parse", MAIN]);
        let start = start.trim().to_owned();
        Self { base, start }
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.work(), args).trim().to_owned()
    }

    fn writer(&self) -> LineWriter {
        LineWriter::open(&self.work(), MAIN, &self.base.join("state")).unwrap()
    }

    /// The commits of `works`, as agents in folders of their own make them.
    fn commits(&self, works: &[Work]) -> Vec<String> {
        let mut stream = Vec::new();
        for (author, parent, files) in works {
            let who = format!("{author} <{author}@example.invalid> 1700000000 +0100");
            let message = format!("work of {author}\n");
            let size = message.len();
            write!(stream, "commit refs/tmp/agents\nmark :1\nauthor {who}\n").unwrap();
            write!(stream, "committer {who}\ndata {size}\n{message}").unwrap();
            writeln!(stream, "from {parent}").unwrap();
            for (path, text) in files {
                match text {
                    Some(text) => {
                        let size = text.len();
                        writeln!(stream, "M 100644 inline {path}\ndata {size}\n{text}").unwrap();
                    }
                    None => writeln!(stream, "D {path}").unwrap(),
                }
            }
            writeln!(stream, "\nget-mark :1").unwrap();
        }
        fs::write(self.base.join("stream"), stream).unwrap();
        let mut import = Command::new("git");
        import.args(["-c", "core.ignorecase=false"]);
        import.args(["fast-import", "--quiet", "--force"]);
        import.stdin(fs::File::open(self.base.join("stream")).unwrap());
        let made = import.current_dir(self.work()).output().unwrap();
        assert!(made.status.success(), "{made:?}");
        let made = String::from_utf8(made.stdout).unwrap();
        made.lines().map(str::to_owned).collect()
    }

    /// Work on main for each of `names`, in a file of that name.
    fn apart<'a>(&'a self, names: &'a [String]) -> Vec<Work<'a>> {
        let own = |name: &'a String| (&**name, &*self.start, vec![(&**name, Some("work\n"))]);
        names.iter().map(own).collect()
    }

    /// `author`'s commit on main.
    fn commit(&self, author: &str, files: &[(&str, Option<&str>)]) -> String {
        self.commits(&[(author, &self.start, files.to_vec())])
            .remove(0)
    }

    fn show(&self, file: &str) -> Option<String> {
        let (found, text) = try_git(&self.work(), &["show", &format!("{LINE}:{file}")]);
        found.then_some(text)
    }

    /// The authors on the line since main, oldest first.
    fn authors(&self) -> Vec<String> {
        let range = format!("{MAIN}..{LINE}");
        let log = self.git(&["log", "--reverse", "--format=%an", &range]);
        log.lines().map(str::to_owned).collect()
    }

    /// The pieces that wait for their authors.
    fn out(&self) -> BTreeSet<String> {
        let refs = self.git(&["for-each-ref", "--format=%(refname:lstrip=3)", OUT]);
        refs.lines().map(str::to_owned).collect()
    }

    /// Whether Git's upkeep runs here, or finds that something else is busy.
    fn upkeep(&self) -> bool {
        let run = "-c maintenance.commit-graph.enabled=true \
                   -c maintenance.commit-graph.auto=-1 \
                   -c maintenance.autoDetach=false maintenance run --auto";
        self.git(&run.split_whitespace().collect::<Vec<_>>());
        let graphs = self.work().join(".git/objects/info/commit-graphs");
        graphs.exists()
    }

    fn whole(&self) {
        let (clean, said) = try_git(&self.work(), &["fsck", "--strict", "--no-dangling"]);
        assert!(clean, "{said}");
        for folder in [".git", ".git/objects"] {
            for left in fs::read_dir(self.work().join(folder)).unwrap() {
                let left = left.unwrap().file_name().into_string().unwrap();
                let ours = ["crash", "gc.pid", "maintenance.lock", "tmp_objdir"];
                assert!(!ours.iter().any(|name| left.contains(name)), "{left}");
            }
        }
    }
}

fn piece(commit: &str) -> Piece {
    let (commit, base) = (commit.to_owned(), None);
    Piece { commit, base }
}

/// Lands `commits` all at once, each from its own thread.
fn finish(writer: &LineWriter, commits: &[String]) -> Vec<Answer> {
    std::thread::scope(|scope| {
        let call = |commit: &String| {
            let piece = piece(commit);
            scope.spawn(move || writer.finish(piece))
        };
        let calls: Vec<_> = commits.iter().map(call).collect();
        calls.into_iter().map(|call| call.join().unwrap()).collect()
    })
}

fn is_landed(answer: &Answer) -> bool {
    matches!(answer, Answer::Landed(_))
}

/// 20 agents' commits: number 12 sits on the lines of number 7, the others on
/// main, each with a file of its own.
fn twenty(repo: &Repo) -> Vec<String> {
    let names: Vec<_> = (0..20).map(|n| format!("a{n}")).collect();
    let mut works = repo.apart(&names);
    works[7].2 = vec![("shared", Some("one\nbad\ntwo\n"))];
    let seven = repo.commits(&works[7..8]).remove(0);
    works[12] = ("a12", &seven, vec![("shared", Some("one\nbad 12\ntwo\n"))]);
    repo.commits(&works)
}

/// Waits until `writer` has begun with a first piece, which Git's upkeep holds
/// up, and `rest` more wait behind it.
fn first_and_rest(repo: &Repo, writer: &LineWriter, first: &[String], rest: &[String]) {
    let store = repo.work().join(".git/objects");
    fs::write(store.join("maintenance.lock"), "").unwrap();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| finish(writer, first));
        wait_until("the first piece to be written", LIMIT, || {
            let mut names = fs::read_dir(&store).unwrap().map(|name| name.unwrap());
            names.any(|name| name.file_name().to_string_lossy().starts_with("tmp_objdir"))
        });
        let rest = scope.spawn(|| finish(writer, rest));
        wait_until("everybody to wait", LIMIT, || writer.waiting() == 19);
        fs::remove_file(store.join("maintenance.lock")).unwrap();
        assert!(first.join().unwrap().iter().all(is_landed));
        assert!(rest.join().unwrap().iter().all(is_landed));
    });
}

#[test]
fn twenty_pieces_move_the_line_twice_and_nothing_of_the_persons() {
    let repo = Repo::new(&[("shared", "one\ntwo\n")]);
    let work = repo.work();
    fs::write(work.join("shared"), "one\nstaged\n").unwrap();
    repo.git(&["add", "shared"]);
    fs::write(work.join("shared"), "half\n").unwrap();
    let persons = || {
        let of = |file: &str| fs::read(work.join(file)).unwrap();
        let branch = repo.git(&["rev-parse", MAIN]);
        (of(".git/index"), of("shared"), of(".git/HEAD"), branch)
    };
    let before = persons();
    let mut commits = twenty(&repo);
    let seven = [commits.remove(7)];
    first_and_rest(&repo, &repo.writer(), &seven, &commits);
    let authors: BTreeSet<_> = repo.authors().into_iter().collect();
    assert_eq!((repo.authors().len(), authors.len()), (20, 20));
    let moves = repo.git(&["reflog", "show", "--format=%H", LINE]);
    assert_eq!(moves.lines().count(), 2, "{moves}");
    assert_eq!(persons(), before);
    repo.whole();
}

/// Number 7 is bad and number 12 sits on its lines.
#[test]
fn a_bad_piece_leaves_the_line_and_comes_back_repaired() {
    let repo = Repo::new(&[("shared", "one\ntwo\n")]);
    let (writer, commits) = (repo.writer(), twenty(&repo));
    let (seven, twelve) = (&commits[7], &commits[12]);
    assert!(is_landed(&writer.finish(piece(seven))));
    let others: Vec<_> = commits
        .iter()
        .filter(|one| *one != seven)
        .cloned()
        .collect();
    assert!(finish(&writer, &others).iter().all(is_landed));

    let back = writer.remake(std::slice::from_ref(seven)).unwrap();
    assert_eq!(back, [(twelve.clone(), vec!["shared".to_owned()])]);
    assert_eq!(repo.out(), [seven, twelve].map(Clone::clone).into());
    assert_eq!(repo.show("shared").as_deref(), Some("one\ntwo"));
    assert_eq!(repo.authors().len(), 18);

    let repaired = repo.commit("a7", &[("shared", Some("one\ngood\ntwo\n"))]);
    assert!(is_landed(&writer.finish(piece(&repaired))));
    let again = writer.finish(piece(seven));
    assert_eq!(again, Answer::Clash(vec!["shared".into()]));
    let on_seven = [(
        "a12",
        &*repaired,
        vec![("shared", Some("one\ngood 12\ntwo\n"))],
    )];
    assert!(
        finish(&writer, &repo.commits(&on_seven))
            .iter()
            .all(is_landed)
    );
    assert_eq!(repo.show("shared").as_deref(), Some("one\ngood 12\ntwo"));
    let authors: BTreeSet<_> = repo.authors().into_iter().collect();
    assert_eq!((repo.authors().len(), authors.len()), (20, 20));
    repo.whole();
}

#[test]
fn a_piece_taken_out_can_come_back_as_it_was() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("file\n"))]);
    let two = repo.commit("two", &[("y", Some("file\n"))]);
    assert!(finish(&writer, &[one.clone(), two]).iter().all(is_landed));
    assert_eq!(writer.remake(std::slice::from_ref(&one)).unwrap(), []);
    assert_eq!((repo.show("x"), repo.out()), (None, [one.clone()].into()));
    assert!(is_landed(&writer.finish(piece(&one))));
    assert_eq!(
        (repo.authors(), repo.out()),
        (vec!["two".into(), "one".into()], [].into())
    );
}

/// Pieces before the bad one keep their commits, so what was checked stays
/// checked. When somebody else has moved main, all are made again on it.
#[test]
fn the_line_is_made_again_only_from_where_it_changes() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let commit = |name| repo.commit(name, &[(name, Some("work\n"))]);
    let commits = ["one", "two", "three"].map(commit);
    let lands = commits.iter().map(|one| writer.finish(piece(one)));
    let first = lands.collect::<Vec<_>>().remove(0);
    writer.remake(&commits[1..2]).unwrap();
    let kept = repo.git(&["rev-parse", &format!("{LINE}~1")]);
    assert_eq!(first, Answer::Landed(kept.clone()));
    let moved = commit("main");
    repo.git(&["update-ref", MAIN, &moved]);
    writer.remake(&[]).unwrap();
    assert_eq!(repo.git(&["rev-parse", &format!("{LINE}~2")]), moved);
    assert_eq!(repo.authors(), ["one", "three"]);
    repo.whole();
}

#[test]
fn a_file_where_another_adds_a_folder_is_a_clash_and_stays() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("file\n"))]);
    let two = repo.commit("two", &[("x/y", Some("inside\n"))]);
    assert!(is_landed(&writer.finish(piece(&one))));
    assert_eq!(writer.finish(piece(&two)), Answer::Clash(vec!["x".into()]));
    assert_eq!(repo.show("x").as_deref(), Some("file"));
    assert_eq!(repo.git(&["show", &format!("{OUT}{two}:x/y")]), "inside");
    assert_eq!(repo.authors(), ["one"]);
    repo.whole();
}

#[test]
fn a_file_renamed_only_in_its_letters_stays_with_either_kind_of_id() {
    for format in ["sha1", "sha256"] {
        let repo = Repo::with_ids(format, &[("readme", "text\n")]);
        repo.git(&["config", "core.ignorecase", "true"]);
        let renamed = [("readme", None), ("README", Some("text\n"))];
        let answer = repo.writer().finish(piece(&repo.commit("one", &renamed)));
        assert!(is_landed(&answer), "{answer:?}");
        assert_eq!(repo.git(&["ls-tree", "--name-only", LINE]), "README");
    }
}

/// One is a merge, which is seen at once. The other lacks a file's content,
/// which only Git finds, in the middle of the group.
#[test]
fn a_bad_piece_among_fifty_comes_back_alone() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let names: Vec<_> = (0..50).map(|n| format!("p{n}")).collect();
    let mut commits = repo.commits(&repo.apart(&names));
    let tree = format!("{}^{{tree}}", commits[30]);
    let two = ["commit-tree", &tree, "-p", &commits[1], "-p", &commits[2]];
    commits[20] = repo.git(&[&two[..], &["-m", "merge"]].concat());
    let blob = repo.git(&["rev-parse", &format!("{}:p30", commits[30])]);
    let other = repo.commit("p30", &[("p30", Some("lost\n"))]);
    let lost = repo.git(&["rev-parse", &format!("{other}:p30")]);
    assert_ne!(blob, lost);
    commits[30] = other;
    repo.git(&["update-ref", "-d", "refs/tmp/agents"]);
    fs::remove_file(
        repo.work()
            .join(".git/objects")
            .join(&lost[..2])
            .join(&lost[2..]),
    )
    .unwrap();

    let answers = finish(&writer, &commits);
    assert_eq!(
        answers.iter().filter(|one| is_landed(one)).count(),
        48,
        "{answers:?}"
    );
    for (bad, reason) in [(20, "not a merge"), (30, &*lost)] {
        let Answer::Refused(why) = &answers[bad] else {
            panic!("{answers:?}");
        };
        assert!(why.contains(reason), "{why}");
    }
    assert_eq!(repo.authors().len(), 48);
}

#[test]
fn a_piece_that_landed_and_was_deleted_since_does_not_return() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("file\n"))]);
    let Answer::Landed(at) = writer.finish(piece(&one)) else {
        panic!("not landed");
    };
    let two = repo.commits(&[("two", &at, vec![("x", None)])]).remove(0);
    assert!(is_landed(&writer.finish(piece(&two))));
    assert_eq!(writer.finish(piece(&one)), Answer::Already(at));
    assert_eq!(
        (repo.show("x"), repo.authors()),
        (None, vec!["one".into(), "two".into()])
    );
}

/// After `git commit --amend` in a folder that stands on the line.
#[test]
fn an_amended_commit_adds_only_the_difference() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let Answer::Landed(at) = writer.finish(piece(&repo.commit("one", &[("x", Some("1\n"))])))
    else {
        panic!("not landed");
    };
    let tree = repo.commit("one", &[("x", Some("1\n2\n"))]) + "^{tree}";
    let message = repo.git(&["log", "-1", "--format=%B", &at]);
    let commit = repo.git(&["commit-tree", &tree, "-p", &repo.start, "-m", &message]);
    let base = Some(at);
    assert!(is_landed(&writer.finish(Piece {
        commit: commit.clone(),
        base
    })));
    assert_eq!(repo.show("x").as_deref(), Some("1\n2"));
    let message = repo.git(&["log", "-1", "--format=%B", LINE]);
    assert_eq!(message, format!("work of one\n\nLangSpan-Piece: {commit}"));
}

/// The lock is Git's own: empty, and never ours to remove.
#[test]
fn a_piece_waits_for_gits_upkeep_but_not_for_ever() {
    let repo = Repo::new(&[("a", "a\n")]);
    let lock = repo.work().join(".git/objects/maintenance.lock");
    fs::write(&lock, "").unwrap();
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("file\n"))]);
    let answer = writer.finish(piece(&one));
    assert!(matches!(&answer, Answer::NotNow(why) if why.contains("Git is busy")));
    assert!(lock.exists() && repo.show("x").is_none());
    fs::remove_file(&lock).unwrap();
    assert!(is_landed(&writer.finish(piece(&one))));
    repo.whole();
}

#[test]
fn hooks_are_not_asked_and_a_signature_is_not_left_out() {
    let repo = Repo::new(&[("a", "a\n")]);
    let (work, writer) = (repo.work(), repo.writer());
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    let text = repo.git(&["cat-file", "commit", &one]);
    let signed = text.replacen("\n\n", "\ngpgsig a signature\n\n", 1);
    fs::write(work.join("signed"), signed).unwrap();
    let signed = repo.git(&["hash-object", "-t", "commit", "-w", "signed"]);
    let hook = work.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_executable(hook, "#!/bin/sh\nexit 1\n");
    repo.git(&["config", "hook.no.command", "false"]);
    repo.git(&["config", "hook.no.event", "reference-transaction"]);
    assert!(is_landed(&writer.finish(piece(&one))));
    let answer = writer.finish(piece(&signed));
    assert!(matches!(&answer, Answer::Refused(why) if why.contains("signs its commits")));
}

/// Not a test: the process that dies in the next ones. It lands number 7, then
/// the others, and takes number 7 out.
#[test]
#[ignore = "started by the tests that kill the writer"]
fn stands_in_for_the_daemon() {
    let Some(base) = std::env::var_os("LINE_WRITER_BASE").map(PathBuf::from) else {
        return;
    };
    let commits = fs::read_to_string(base.join("commits")).unwrap();
    let mut commits: Vec<_> = commits.lines().map(str::to_owned).collect();
    let writer = Repo::at(base).writer();
    let seven = [commits.remove(7)];
    for group in [&seven[..], &commits] {
        for (commit, answer) in group.iter().zip(finish(&writer, group)) {
            assert!(is_landed(&answer), "{answer:?}");
            println!("landed {commit}");
        }
    }
    writer.remake(&seven).unwrap();
}

/// How the writer dies at one of its calls of Git: before it, while Git goes on
/// alone, after it, or a moment into what comes next.
const DEATHS: [&str; 4] = [
    "kill -9 $PPID; exit 1",
    "kill -9 $PPID; exec git \"$@\"",
    "git \"$@\"; s=$?; kill -9 $PPID; exit $s",
    "(sleep 0.012; kill -9 $PPID) < /dev/null > /dev/null 2>&1 & exec git \"$@\"",
];

/// The writer dies at its call `nth`, and everybody calls again. Returns how
/// often it called Git.
fn killed(nth: usize, death: &str) -> usize {
    let repo = Repo::new(&[("shared", "one\ntwo\n")]);
    let commits = twenty(&repo);
    fs::write(repo.base.join("commits"), commits.join("\n")).unwrap();
    let bin = repo.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    let calls = repo.base.join("calls");
    let script = format!(
        "#!/bin/sh\nPATH='{path}'\necho >> '{0}'\n[ $(wc -l < '{0}') -eq {nth} ] && {{ {death}; }}\nexec git \"$@\"\n",
        calls.display()
    );
    write_executable(bin.join("git"), script);
    let mut daemon = Command::new(std::env::current_exe().unwrap());
    let name = "line_writer::stands_in_for_the_daemon";
    daemon.args(["--exact", name, "--ignored", "--nocapture"]);
    daemon.env("LINE_WRITER_BASE", &repo.base);
    daemon.env("PATH", format!("{}:{path}", bin.display()));
    let died = daemon.output().unwrap();
    let calls = fs::read_to_string(calls).unwrap().lines().count();
    assert_eq!(died.status.success(), nth > calls, "{died:?}");

    let writer = repo.writer();
    repo.whole();
    let ids = || -> Vec<String> {
        let log = repo.git(&[
            "log",
            "--format=%B",
            "--all",
            "--not",
            MAIN,
            "refs/tmp/agents",
        ]);
        let ids = log
            .lines()
            .filter_map(|line| line.strip_prefix("LangSpan-Piece: "));
        ids.map(str::to_owned).collect()
    };
    let known: BTreeSet<_> = ids().into_iter().chain(repo.out()).collect();
    for line in String::from_utf8(died.stdout).unwrap().lines() {
        if let Some((_, id)) = line.split_once("landed ") {
            assert!(
                known.contains(id),
                "{id} is lost, killed at call {nth}: {death}"
            );
        }
    }
    let (seven, twelve) = (&commits[7], &commits[12]);
    writer.finish(piece(seven));
    finish(&writer, &commits);
    writer.remake(std::slice::from_ref(seven)).unwrap();
    let mut authors = repo.authors();
    authors.sort();
    let all = (0..20).filter(|n| ![7, 12].contains(n));
    let mut all: Vec<_> = all.map(|n| format!("a{n}")).collect();
    all.sort();
    assert_eq!(authors, all, "killed at call {nth}: {death}");
    assert_eq!(repo.out(), [seven, twelve].map(Clone::clone).into());
    assert!(repo.upkeep(), "Git's upkeep stays switched off");
    repo.whole();
    calls
}

/// The moments that matter most: the line has moved and nobody has heard.
#[test]
fn a_killed_writer_loses_nothing_and_lands_nothing_twice() {
    let calls = killed(9_999, "true");
    std::thread::scope(|scope| {
        for death in DEATHS {
            scope.spawn(move || killed(calls, death));
        }
        scope.spawn(|| killed(calls * 2 / 3, DEATHS[2]));
    });
}

/// 200 kills, at every call and in every way.
#[test]
#[ignore = "takes minutes"]
fn a_writer_killed_at_every_step_loses_nothing() {
    let calls = killed(9_999, "true");
    std::thread::scope(|scope| {
        for (way, death) in DEATHS.into_iter().enumerate() {
            scope.spawn(move || {
                for run in 0..50 {
                    killed(1 + (run + way) % calls, death);
                }
                eprintln!("50 kills, {calls} calls: {death}");
            });
        }
    });
}

/// Not a test: how long the writer takes.
#[test]
#[ignore = "a measurement"]
fn pieces_at_one_instant() {
    let files: Vec<_> = (0..5_000).map(|n| format!("f{n}")).collect();
    let files: Vec<_> = files.iter().map(|file| (&**file, "text\n")).collect();
    let timed = |what: &str, call: &dyn Fn()| {
        let begin = Instant::now();
        call();
        eprintln!("{what}: {} ms", begin.elapsed().as_millis());
    };
    let repo = Repo::new(&files);
    let writer = repo.writer();
    let land = |kind: &str, count: usize| {
        let names: Vec<_> = (0..count).map(|n| format!("{kind}n{n}")).collect();
        let tip = repo.git(&["for-each-ref", "--format=%(objectname)", LINE, MAIN]);
        let tip = tip.lines().last().unwrap();
        let mut works = repo.apart(&names);
        works.iter_mut().for_each(|work| work.1 = tip);
        let commits = repo.commits(&works);
        timed(&format!("{kind} {count}"), &|| {
            assert!(finish(&writer, &commits).iter().all(is_landed));
        });
        commits
    };
    for run in 0..5 {
        for count in [1, 20, 100, 1_000] {
            writer.finish(piece(&repo.commit("first", &[("first", Some("1\n"))])));
            let commits = land(&format!("r{run}c{count}"), count);
            if count == 100 {
                timed("one of 100 out", &|| {
                    assert_eq!(writer.remake(&commits[1..2]).unwrap(), []);
                });
            }
            repo.git(&["update-ref", MAIN, LINE]);
        }
    }
    (0..10).for_each(|n| drop(land(&format!("kept{n}"), 1_000)));
    let commits = repo.git(&["rev-list", "--max-count=10000", LINE]);
    let kept = commits
        .lines()
        .map(|one| format!("create {OUT}{one} {one}\n"));
    fs::write(repo.base.join("refs"), kept.collect::<String>()).unwrap();
    let mut refs = Command::new("git");
    refs.args(["update-ref", "--stdin"])
        .current_dir(repo.work());
    refs.stdin(fs::File::open(repo.base.join("refs")).unwrap());
    assert!(refs.status().unwrap().success());
    (0..5).for_each(|n| drop(land(&format!("beside 10,000 kept, run {n}, "), 1)));
    repo.whole();
}
