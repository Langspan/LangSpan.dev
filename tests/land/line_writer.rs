#![cfg(unix)]

use crate::support;

use langspan::git::line_writer::{Answer, LineWriter, Piece};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};
use support::{git, scratch_dir, try_git, wait_until, write_executable};

const O_NONBLOCK: i32 = rustix::fs::OFlags::NONBLOCK.bits() as i32;
const LIMIT: Duration = Duration::from_secs(60);
const LINE: &str = "refs/langspan/line";
const MAIN: &str = "refs/heads/main";
const TIP: &str = "refs/langspan/line^1";

type Work<'a> = (&'a str, &'a str, Vec<(&'a str, Option<&'a str>)>);

struct Repo {
    base: PathBuf,
    folder: &'static str,
    start: String,
    made_here: bool,
}

const FOLDERS: &str = "ls-line-writer-p";

fn new_folder() -> PathBuf {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let base = scratch_dir(&format!("{FOLDERS}{}", std::process::id()));
    ONCE.call_once(|| {
        for one in fs::read_dir(base.parent().unwrap()).unwrap().flatten() {
            let name = one.file_name().into_string().unwrap_or_default();
            let process = name
                .strip_prefix(FOLDERS)
                .and_then(|name| name.split('-').next());
            let process = process.and_then(|id| rustix::process::Pid::from_raw(id.parse().ok()?));
            if process.is_some_and(|id| rustix::process::test_kill_process(id).is_err()) {
                let _ = fs::remove_dir_all(one.path());
            }
        }
    });
    base
}

impl Drop for Repo {
    fn drop(&mut self) {
        if self.made_here {
            let _ = fs::remove_dir_all(&self.base);
        }
    }
}

fn plain_git(at: &Path, args: &[&str], input: &str) -> String {
    let mut command = Command::new("git");
    command.env("GIT_CONFIG_GLOBAL", "/dev/null");
    command.env("GIT_CONFIG_NOSYSTEM", "1").current_dir(at);
    command.arg("--git-dir=.git").args(args);
    let fed = at.join(".git/fed");
    fs::write(&fed, input).unwrap();
    let ran = command.stdin(fs::File::open(&fed).unwrap()).output();
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{ran:?}");
    String::from_utf8(ran.stdout).unwrap().trim().to_owned()
}

impl Repo {
    fn new(files: &[(&str, &str)]) -> Self {
        Self::with(("work", "sha1"), files)
    }

    fn with((folder, format): (&'static str, &str), files: &[(&str, &str)]) -> Self {
        let base = new_folder();
        let work = base.join(folder);
        let format = format!("--object-format={format}");
        git(&base, &["init", "-q", "-b", "main", &format, folder]);
        git(&work, &["config", "user.name", "Dev"]);
        git(&work, &["config", "user.email", "dev@example.invalid"]);
        git(&work, &["config", "core.logAllRefUpdates", "always"]);
        for (file, text) in files {
            fs::write(work.join(file), text).unwrap();
        }
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "--allow-empty", "-m", "base"]);
        Self::at(base, folder)
    }

    fn at(base: PathBuf, folder: &'static str) -> Self {
        let start = git(&base.join(folder), &["rev-parse", MAIN]);
        let start = start.trim().to_owned();
        Self {
            base,
            folder,
            start,
            made_here: true,
        }
    }

    fn work(&self) -> PathBuf {
        self.base.join(self.folder)
    }

    fn run(&self, args: &[&str]) -> String {
        git(&self.work(), args).trim().to_owned()
    }

    fn writer(&self) -> LineWriter {
        LineWriter::open(&self.work(), MAIN, &self.base.join("state")).unwrap()
    }

    fn commits(&self, works: &[Work]) -> Vec<String> {
        self.import(works, &[])
    }

    fn import(&self, works: &[Work], how: &[&str]) -> Vec<String> {
        let mut stream = Vec::new();
        for (author, parent, files) in works {
            let who = format!("{author} <{author}@example.invalid> now");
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
        let ask = ["-c", "core.ignorecase=false"];
        let import = ["fast-import", "--quiet", "--force", "--date-format=now"];
        let ask = [&ask[..], how, &import].concat();
        let made = plain_git(&self.work(), &ask, str::from_utf8(&stream).unwrap());
        made.lines().map(str::to_owned).collect()
    }

    fn object(&self, text: &str) -> String {
        let ask = [
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--stdin",
            "--literally",
        ];
        plain_git(&self.work(), &ask, text)
    }

    fn move_main(&self, to: &str) {
        self.run(&["update-ref", MAIN, to]);
    }

    fn land(&self, writer: &LineWriter, commit: &str) -> String {
        let Answer::Landed(at) = writer.finish(piece(commit)) else {
            panic!("{commit} did not land");
        };
        at
    }

    fn apart<'a>(&'a self, names: &'a [String]) -> Vec<Work<'a>> {
        let own = |name: &'a String| (&**name, &*self.start, vec![(&**name, Some("work\n"))]);
        names.iter().map(own).collect()
    }

    fn commit(&self, author: &str, files: &[(&str, Option<&str>)]) -> String {
        self.commits(&[(author, &self.start, files.to_vec())])
            .remove(0)
    }

    fn show(&self, file: &str) -> Option<String> {
        let (found, text) = try_git(&self.work(), &["show", &format!("{LINE}:{file}")]);
        found.then_some(text)
    }

    fn authors(&self) -> Vec<String> {
        let range = format!("{MAIN}..{TIP}");
        let log = self.run(&["log", "--reverse", "--format=%an", &range]);
        log.lines().map(str::to_owned).collect()
    }

    fn kept(&self, state: &str) -> BTreeMap<String, (String, String)> {
        let list = format!("{state}^3");
        let (found, list) = try_git(&self.work(), &["log", "-1", "--format=%B", &list]);
        let list = if found { list } else { String::new() };
        let lines = list.lines().filter_map(|line| line.split_once(' '));
        let kept = lines.map(|(id, rest)| {
            let (commit, why) = rest.split_once(' ').unwrap();
            (id.to_owned(), (commit.to_owned(), why.to_owned()))
        });
        kept.collect()
    }

    fn out(&self) -> BTreeSet<String> {
        let kept = self.kept(LINE).into_iter();
        let out = kept.filter(|(_, (_, why))| why != "main has it");
        out.map(|(id, _)| id).collect()
    }

    fn ids(&self, range: &[&str]) -> Vec<String> {
        let format = "--format=%(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
        let ids = self.run(&[&["log", format], range].concat());
        ids.split_whitespace().map(str::to_owned).collect()
    }

    fn whole(&self) {
        let (clean, said) = try_git(&self.work(), &["fsck", "--strict", "--no-dangling"]);
        assert!(clean, "{said}");
        let refs = self.run(&["for-each-ref", "--format=%(refname)", "refs/langspan"]);
        assert_eq!(refs, LINE);
        assert!(!self.work().join(".git/refs/langspan/line.lock").exists());
    }
}

fn piece(commit: &str) -> Piece {
    let commit = commit.to_owned();
    Piece {
        commit,
        ..Piece::default()
    }
}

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

struct Gate {
    path: PathBuf,
    held: fs::File,
}

impl Gate {
    fn close(repo: &Repo) {
        let path = repo.base.join("gate");
        repo.run(&["config", "include.path", path.to_str().unwrap()]);
        assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
    }

    fn reached(repo: &Repo) -> Self {
        let path = repo.base.join("gate");
        let mut held = None;
        wait_until("Git to be at the gate", LIMIT, || {
            let mut write = fs::OpenOptions::new();
            write.write(true).custom_flags(O_NONBLOCK);
            held = write.open(&path).ok();
            held.is_some()
        });
        let held = held.unwrap();
        Self { path, held }
    }

    fn open(self) {
        fs::remove_file(self.path).unwrap();
        drop(self.held);
    }
}

fn twenty(repo: &Repo) -> Vec<String> {
    let names: Vec<_> = (0..20).map(|n| format!("a{n}")).collect();
    let mut works = repo.apart(&names);
    works[7].2 = vec![("shared", Some("one\nbad\ntwo\n"))];
    let mut commits = repo.commits(&works);
    let seven = commits[7].clone();
    let twelve = ("a12", &*seven, vec![("shared", Some("one\nbad 12\ntwo\n"))]);
    commits[12] = repo.commits(&[twelve]).remove(0);
    repo.move_main(&repo.commit("main", &[("m", Some("1\n"))]));
    let next = repo.commits(&[("main", MAIN, vec![("m", Some("2\n"))])]);
    repo.run(&["update-ref", "refs/tmp/next", &next[0]]);
    commits
}

const TWENTY: [(&str, &str); 1] = [("shared", "one\ntwo\n")];

fn in_three_groups(repo: &Repo, writer: &LineWriter, commits: &[String]) -> Vec<Answer> {
    let say = |commit: &String| {
        let answer = writer.finish(piece(commit));
        if is_landed(&answer) {
            println!("landed {commit}");
        }
        answer
    };
    let mut answers = vec![say(&commits[7])];
    Gate::close(repo);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| say(&commits[0]));
        let gate = Gate::reached(repo);
        let rest = commits
            .iter()
            .enumerate()
            .filter(|(n, _)| ![0, 7].contains(n));
        let rest = rest.map(|(_, commit)| scope.spawn(move || say(commit)));
        let rest: Vec<_> = rest.collect();
        wait_until("everybody to wait", LIMIT, || writer.waiting() == 18);
        gate.open();
        answers.push(first.join().unwrap());
        answers.extend(rest.into_iter().map(|one| one.join().unwrap()));
    });
    answers
}

#[test]
fn twenty_pieces_move_the_line_three_times_and_nothing_of_the_persons() {
    let repo = Repo::new(&TWENTY);
    let commits = twenty(&repo);
    let work = repo.work();
    fs::write(work.join("shared"), "one\nstaged\n").unwrap();
    repo.run(&["add", "shared"]);
    fs::write(work.join("shared"), "half\n").unwrap();
    let persons = || {
        let of = |file: &str| fs::read(work.join(file)).unwrap();
        let branch = repo.run(&["rev-parse", MAIN]);
        (of(".git/index"), of("shared"), of(".git/HEAD"), branch)
    };
    let before = persons();
    let answers = in_three_groups(&repo, &repo.writer(), &commits);
    assert!(answers.iter().all(is_landed), "{answers:?}");
    let authors: BTreeSet<_> = repo.authors().into_iter().collect();
    assert_eq!((repo.authors().len(), authors.len()), (20, 20));
    let moves = repo.run(&["reflog", "show", "--format=%H", LINE]);
    assert_eq!(moves.lines().count(), 3, "{moves}");
    assert_eq!(persons(), before);
    repo.whole();
}

#[test]
fn the_same_commit_twice_at_once_lands_once() {
    let repo = Repo::new(&TWENTY);
    let (commits, writer) = (twenty(&repo), repo.writer());
    Gate::close(&repo);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| writer.finish(piece(&commits[0])));
        let gate = Gate::reached(&repo);
        let one = &commits[1];
        let twins = [one, one].map(|one| scope.spawn(|| writer.finish(piece(one))));
        wait_until("both to wait", LIMIT, || writer.waiting() == 2);
        gate.open();
        assert!(is_landed(&first.join().unwrap()));
        let mut twins = twins.map(|one| one.join().unwrap());
        twins.sort_by_key(|answer| !is_landed(answer));
        let [Answer::Landed(landed), Answer::Already(already)] = twins else {
            panic!("{twins:?}");
        };
        assert_eq!(landed, already);
    });
    assert_eq!(repo.authors(), ["a0", "a1"]);
}

#[test]
fn a_bad_piece_leaves_the_line_and_comes_back_repaired() {
    let repo = Repo::new(&TWENTY);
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
    assert_eq!(
        back,
        [(twelve.clone(), Answer::Clash(vec!["shared".into()]))]
    );
    assert_eq!(repo.out(), [seven, twelve].map(Clone::clone).into());
    assert_eq!(repo.show("shared").as_deref(), Some("one\ntwo"));
    assert_eq!(repo.authors().len(), 18);

    let repaired = repo.commit("a7", &[("shared", Some("one\ngood\ntwo\n"))]);
    let repair = |commit: &str, old: &String| Piece {
        commit: commit.to_owned(),
        replaces: vec![old.clone()],
        ..Piece::default()
    };
    assert!(is_landed(&writer.finish(repair(&repaired, seven))));
    assert_eq!(repo.out(), [twelve.clone()].into());
    let again = writer.finish(piece(seven));
    assert_eq!(again, Answer::Clash(vec!["shared".into()]));
    let on_seven = [(
        "a12",
        &*repaired,
        vec![("shared", Some("one\ngood 12\ntwo\n"))],
    )];
    let on_seven = repo.commits(&on_seven).remove(0);
    assert!(is_landed(&writer.finish(repair(&on_seven, twelve))));
    assert_eq!(repo.out(), [seven.clone()].into());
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

#[test]
fn the_line_is_made_again_only_from_where_it_changes() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let commit = |name| repo.commit(name, &[(name, Some("work\n"))]);
    let commits = ["one", "two", "three"].map(commit);
    let lands = commits.iter().map(|one| writer.finish(piece(one)));
    let first = lands.collect::<Vec<_>>().remove(0);
    writer.remake(&commits[1..2]).unwrap();
    let kept = repo.run(&["rev-parse", &format!("{TIP}~1")]);
    assert_eq!(first, Answer::Landed(kept.clone()));
    let moved = commit("main");
    repo.run(&["update-ref", MAIN, &moved]);
    writer.remake(&[]).unwrap();
    assert_eq!(repo.run(&["rev-parse", &format!("{TIP}~2")]), moved);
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
    assert_eq!(repo.run(&["show", &format!("{LINE}^3^2:x/y")]), "inside");
    assert_eq!(repo.authors(), ["one"]);
    repo.whole();
}

#[test]
fn a_file_renamed_only_in_its_letters_stays_with_either_kind_of_id() {
    for format in ["sha1", "sha256"] {
        let repo = Repo::with(("work", format), &[("readme", "text\n")]);
        repo.run(&["config", "core.ignorecase", "true"]);
        let renamed = [("readme", None), ("README", Some("text\n"))];
        let answer = repo.writer().finish(piece(&repo.commit("one", &renamed)));
        assert!(is_landed(&answer), "{answer:?}");
        assert_eq!(repo.run(&["ls-tree", "--name-only", LINE]), "README");
    }
}

#[test]
fn a_bad_piece_among_fifty_comes_back_alone() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let names: Vec<_> = (0..50).map(|n| format!("p{n}")).collect();
    let mut commits = repo.commits(&repo.apart(&names));
    let tree = format!("{}^{{tree}}", commits[30]);
    let two = ["commit-tree", &tree, "-p", &commits[1], "-p", &commits[2]];
    commits[20] = repo.run(&[&two[..], &["-m", "merge"]].concat());
    let blob = repo.run(&["rev-parse", &format!("{}:p30", commits[30])]);
    let other = repo.commit("p30", &[("p30", Some("lost\n"))]);
    let lost = repo.run(&["rev-parse", &format!("{other}:p30")]);
    assert_ne!(blob, lost);
    commits[30] = other;
    repo.run(&["update-ref", "-d", "refs/tmp/agents"]);
    fs::remove_file(
        repo.work()
            .join(".git/objects")
            .join(&lost[..2])
            .join(&lost[2..]),
    )
    .unwrap();

    let text = repo.run(&["cat-file", "commit", &commits[40]]);
    let odd = text.replacen(
        "author p40 <p40@example.invalid>",
        "author No space left",
        1,
    );
    commits[40] = repo.object(&odd);
    commits[10] = commits[10].to_uppercase();

    let answers = finish(&writer, &commits);
    let landed = answers.iter().filter(|one| is_landed(one)).count();
    assert_eq!(landed, 46, "{answers:?}");
    for (bad, reason) in [
        (10, "there is no commit"),
        (20, "not a merge"),
        (30, &*lost),
        (40, "No space"),
    ] {
        let Answer::Refused(why) = &answers[bad] else {
            panic!("{answers:?}");
        };
        assert!(why.contains(reason), "{why}");
    }
    assert_eq!(repo.authors().len(), 46);
}

#[test]
fn a_piece_that_landed_and_was_deleted_since_does_not_return() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("file\n"))]);
    let at = repo.land(&writer, &one);
    let two = repo.commits(&[("two", &at, vec![("x", None)])]).remove(0);
    assert!(is_landed(&writer.finish(piece(&two))));
    assert_eq!(writer.finish(piece(&one)), Answer::Already(at));
    assert_eq!(
        (repo.show("x"), repo.authors()),
        (None, vec!["one".into(), "two".into()])
    );
}

#[test]
fn an_amended_commit_adds_only_the_difference() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let at = repo.land(&writer, &repo.commit("one", &[("x", Some("1\n"))]));
    let tree = repo.commit("one", &[("x", Some("1\n2\n"))]) + "^{tree}";
    let message = repo.run(&["log", "-1", "--format=%B", &at]);
    let commit = repo.run(&["commit-tree", &tree, "-p", &repo.start, "-m", &message]);
    let base = Some(at);
    assert!(is_landed(&writer.finish(Piece {
        commit: commit.clone(),
        base,
        ..Piece::default()
    })));
    assert_eq!(repo.show("x").as_deref(), Some("1\n2"));
    let message = repo.run(&["log", "-1", "--format=%B", TIP]);
    assert_eq!(message, format!("work of one\n\nLangSpan-Piece: {commit}"));
}

fn on(commit: &str, base: Option<&str>, replaces: &[&String]) -> Piece {
    Piece {
        commit: commit.to_owned(),
        base: base.map(str::to_owned),
        replaces: replaces.iter().map(|one| (*one).clone()).collect(),
    }
}

fn amended(repo: &Repo, at: &str, files: &[(&str, Option<&str>)]) -> String {
    let tree = repo.commits(&[("one", at, files.to_vec())]).remove(0) + "^{tree}";
    let message = repo.run(&["log", "-1", "--format=%B", at]);
    let parent = format!("{at}^");
    repo.run(&["commit-tree", &tree, "-p", &parent, "-m", &message])
}

#[test]
fn a_repair_of_what_was_taken_out_lands_as_a_whole() {
    let more = [("z", Some("1\n"))];
    for (amends, given) in [(true, true), (false, true), (false, false)] {
        let repo = Repo::new(&[("a", "a\n")]);
        let writer = repo.writer();
        let one = repo.commit("one", &[("x", Some("1\n"))]);
        let at = repo.land(&writer, &one);
        writer.remake(std::slice::from_ref(&one)).unwrap();
        let repair = if amends {
            amended(&repo, &at, &more)
        } else {
            repo.commits(&[("one", &at, more.to_vec())]).remove(0)
        };
        let answer = writer.finish(on(&repair, given.then_some(&*at), &[&one]));
        assert!(is_landed(&answer), "{answer:?}");
        let there = ["x", "z"].map(|file| repo.show(file));
        assert_eq!(there, [Some("1".into()), Some("1".into())]);
        assert_eq!(repo.out(), [].into());
        repo.whole();
    }
}

#[test]
fn work_on_top_of_what_was_taken_out_waits_for_its_folder() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    let at = repo.land(&writer, &one);
    writer.remake(std::slice::from_ref(&one)).unwrap();
    let before = repo.run(&["rev-parse", LINE]);
    let other = [("other", &*at, vec![("z", Some("1\n"))])];
    let other = repo.commits(&other).remove(0);
    for base in [Some(&*at), None] {
        let answer = writer.finish(on(&other, base, &[]));
        let Answer::NotNow(why) = &answer else {
            panic!("{answer:?}");
        };
        assert!(why.contains(&at) && why.contains(&one), "{why}");
        assert_eq!(repo.run(&["rev-parse", LINE]), before);
    }
    let tip = repo.run(&["rev-parse", TIP]);
    let moved = [("other", &*tip, vec![("z", Some("1\n"))])];
    let moved = repo.commits(&moved).remove(0);
    assert!(is_landed(&writer.finish(on(&moved, Some(&tip), &[]))));
    assert_eq!((repo.show("x"), repo.out()), (None, [one].into()));
    assert_eq!(repo.authors(), ["other"]);
    repo.whole();
}

#[test]
fn work_on_top_of_what_main_gave_up_waits_for_its_folder() {
    let repo = Repo::new(&[("a", "a\n")]);
    let own = repo.commit("main", &[("own", Some("1\n"))]);
    repo.move_main(&own);
    let writer = repo.writer();
    let at = repo.land(&writer, &repo.commit("one", &[("x", Some("1\n"))]));
    let work = |on: &str| {
        let work = [("two", on, vec![("y", Some("1\n"))])];
        repo.commits(&work).remove(0)
    };
    let commits = [work(&at), work(&own)];
    repo.move_main(&repo.start);
    let early = writer.finish(on(&commits[0], Some(&at), &[]));
    assert!(
        matches!(&early, Answer::NotNow(why) if why.contains("made again")),
        "{early:?}"
    );
    assert_eq!(writer.remake(&[]).unwrap(), []);
    for (commit, base) in [(&commits[0], &at), (&commits[1], &own)] {
        let answer = writer.finish(on(commit, Some(base), &[]));
        let named = |why: &str| why.contains(&own) && why.contains("move the folder");
        assert!(
            matches!(&answer, Answer::NotNow(why) if named(why)),
            "{answer:?}"
        );
    }
    assert_eq!(
        (repo.show("own"), repo.authors()),
        (None, vec!["one".into()])
    );
}

#[test]
fn work_on_top_of_a_line_that_was_made_again_adds_only_the_difference() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let at = repo.land(&writer, &repo.commit("one", &[("x", Some("1\n"))]));
    let next = [("two", &*at, vec![("x", Some("1\n2\n"))])];
    let next = repo.commits(&next).remove(0);
    repo.move_main(&repo.commit("main", &[("m", Some("1\n"))]));
    assert_eq!(writer.remake(&[]).unwrap(), []);
    assert!(is_landed(&writer.finish(on(&next, Some(&at), &[]))));
    assert_eq!(repo.show("x").as_deref(), Some("1\n2"));
    assert_eq!(repo.authors(), ["one", "two"]);
    repo.whole();
}

#[test]
fn commits_that_were_never_finished_come_with_the_next_one() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let at = repo.land(&writer, &repo.commit("one", &[("x", Some("1\n"))]));
    let first = amended(&repo, &at, &[("y", Some("1\n"))]);
    let next = [("one", &*first, vec![("z", Some("1\n"))])];
    let next = repo.commits(&next).remove(0);
    assert!(is_landed(&writer.finish(piece(&next))));
    let there = ["x", "y", "z"].map(|file| repo.show(file).is_some());
    assert_eq!(there, [true; 3]);
    repo.whole();
}

#[test]
fn a_piece_that_main_had_for_a_moment_is_given_back() {
    for merged in [true, false] {
        let repo = Repo::new(&[("a", "a\n")]);
        let writer = repo.writer();
        let one = repo.commit("one", &[("x", Some("1\n"))]);
        let at = repo.land(&writer, &one);
        repo.land(&writer, &repo.commit("two", &[("y", Some("1\n"))]));
        let mut main = at;
        if merged {
            let other = repo.commit("main", &[("m", Some("1\n"))]);
            let tree = format!("{one}^{{tree}}");
            main = repo.run(&["commit-tree", &tree, "-p", &other, "-p", &one, "-m", "m"]);
        }
        repo.move_main(&main);
        assert_eq!(writer.remake(&[]).unwrap(), []);
        assert!(matches!(writer.finish(piece(&one)), Answer::Already(_)));
        assert_eq!(repo.out(), [].into());
        repo.move_main(&repo.start);
        let early = writer.finish(piece(&one));
        assert!(matches!(early, Answer::NotNow(_)), "{early:?}");
        assert_eq!(
            writer.remake(&[]).unwrap(),
            [(one.clone(), Answer::MainGaveUp)]
        );
        assert_eq!(
            (repo.out(), repo.authors()),
            ([one.clone()].into(), vec!["two".into()])
        );
        assert_eq!(writer.remake(&[]).unwrap(), []);
        assert!(is_landed(&writer.finish(piece(&one))));
        assert_eq!(repo.out(), [].into());
        repo.whole();
    }
}

#[test]
fn a_piece_without_a_common_past_does_not_hold_back_the_others() {
    let repo = Repo::new(&[("a", "a\n")]);
    let tree = repo.run(&["rev-parse", "HEAD^{tree}"]);
    let root = repo.run(&["commit-tree", &tree, "-m", "root"]);
    let mut commits = repo.commits(&repo.apart(&["one", "two", "three"].map(str::to_owned)));
    let odd = repo.commits(&[("odd", &root, vec![("o", Some("1\n"))])]);
    commits.extend(odd);
    let writer = repo.writer();
    Gate::close(&repo);
    let answers = std::thread::scope(|scope| {
        let first = scope.spawn(|| writer.finish(piece(&commits[0])));
        let gate = Gate::reached(&repo);
        let rest = scope.spawn(|| finish(&writer, &commits[1..]));
        wait_until("the others to wait", LIMIT, || writer.waiting() == 3);
        gate.open();
        [vec![first.join().unwrap()], rest.join().unwrap()].concat()
    });
    assert!(answers[..3].iter().all(is_landed), "{answers:?}");
    assert!(
        matches!(&answers[3], Answer::Refused(why) if why.contains("in common")),
        "{answers:?}"
    );
}

#[test]
fn a_piece_is_known_again_whatever_the_encoding_of_the_log_is() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    repo.run(&["config", "i18n.logOutputEncoding", "UTF-16"]);
    assert!(is_landed(&writer.finish(piece(&one))));
    repo.move_main(TIP);
    assert!(matches!(writer.finish(piece(&one)), Answer::Already(_)));
}

#[test]
fn many_small_groups_leave_no_packs() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let names: Vec<_> = (0..20).map(|n| format!("p{n}")).collect();
    let loose = ["-c", "fastimport.unpackLimit=1000000"];
    let commits = repo.import(&repo.apart(&names), &loose);
    for two in commits.chunks(2) {
        assert!(finish(&writer, two).iter().all(is_landed));
    }
    let packs = fs::read_dir(repo.work().join(".git/objects/pack")).unwrap();
    assert_eq!(packs.count(), 0);
}

#[test]
fn a_clash_is_only_kept_with_all_its_objects() {
    let repo = Repo::new(&[("x", "0\n")]);
    let writer = repo.writer();
    repo.land(&writer, &repo.commit("one", &[("x", Some("1\n"))]));
    let two = repo.commit("two", &[("x", Some("2\n")), ("y", Some("lost\n"))]);
    let lost = repo.run(&["rev-parse", &format!("{two}:y")]);
    let file = repo
        .work()
        .join(".git/objects")
        .join(&lost[..2])
        .join(&lost[2..]);
    fs::rename(&file, repo.base.join("lost")).unwrap();
    let answer = writer.finish(piece(&two));
    assert!(
        matches!(&answer, Answer::Refused(why) if why.contains(&lost)),
        "{answer:?}"
    );
    assert_eq!(repo.out(), [].into());
    fs::rename(repo.base.join("lost"), &file).unwrap();
    assert_eq!(writer.finish(piece(&two)), Answer::Clash(vec!["x".into()]));
    assert_eq!(repo.out(), [two].into());
}

#[test]
fn gits_own_tidying_beside_the_writer_loses_nothing() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let names: Vec<_> = (0..60).map(|n| format!("p{n}")).collect();
    let commits = repo.commits(&repo.apart(&names));
    repo.run(&["config", "gc.autoDetach", "false"]);
    let (landed, tidied) = std::thread::scope(|scope| {
        let land = scope.spawn(|| {
            let groups = commits.chunks(6).map(|some| finish(&writer, some));
            groups.flatten().collect::<Vec<_>>()
        });
        let mut tidied = 0;
        while !land.is_finished() {
            let how = [
                &["gc", "-q"][..],
                &["-c", "gc.auto=1", "gc", "-q", "--auto"],
            ];
            assert!(try_git(&repo.work(), how[tidied % 2]).0);
            tidied += 1;
        }
        (land.join().unwrap(), tidied)
    });
    assert!(tidied > 1, "Git tidied {tidied} times");
    assert!(landed.iter().all(is_landed), "{landed:?}");
    assert_eq!(repo.authors().len(), 60);
    repo.whole();
}

#[test]
fn a_folder_with_a_colon_and_a_shared_repository_work() {
    let repo = Repo::with(("a:b", "sha1"), &[("a", "a\n")]);
    repo.run(&["config", "core.sharedRepository", "group"]);
    let store = repo.work().join(".git/objects");
    let folders = || {
        let all = fs::read_dir(&store).unwrap().map(|one| one.unwrap());
        all.map(|one| {
            (
                one.file_name(),
                one.metadata().unwrap().permissions().mode(),
            )
        })
        .collect::<BTreeSet<_>>()
    };
    let one = [("x", Some("1\n")), ("y/z", Some("2\n"))];
    let commits = [
        repo.commit("one", &one),
        repo.commit("two", &[("y/a", Some("3\n"))]),
    ];
    let before = folders();
    let writer = repo.writer();
    assert!(
        commits
            .iter()
            .all(|one| is_landed(&writer.finish(piece(one))))
    );
    let new: Vec<_> = folders().difference(&before).cloned().collect();
    assert!(
        !new.is_empty() && new.iter().all(|(_, mode)| mode & 0o020 != 0),
        "{new:?}"
    );
}

#[test]
fn commits_that_main_gave_up_do_not_come_back() {
    let parents = |repo: &Repo| {
        [
            repo.start.clone(),
            repo.commit("side", &[("s", Some("1\n"))]),
        ]
    };
    for (kind, last) in [
        ("plain", ""),
        ("signed", ""),
        ("merge", ""),
        ("copied", "copied"),
    ] {
        let repo = Repo::new(&[("a", "a\n")]);
        let own = repo.commit("main", &[("own", Some("1\n"))]);
        let text = repo.run(&["cat-file", "commit", &own]) + "\n";
        let own = match kind {
            "signed" => repo.object(&text.replacen("\n\n", "\ngpgsig a signature\n\n", 1)),
            "merge" => {
                let [one, two] = parents(&repo);
                let two = format!("parent {one}\nparent {two}");
                repo.object(&text.replacen(&format!("parent {one}"), &two, 1))
            }
            _ => repo.object(&(text + &format!("\nLangSpan-Piece: {last}{own}\n"))),
        };
        repo.move_main(&own);
        let writer = repo.writer();
        let commits = ["one", "two"].map(|name| repo.commit(name, &[(name, Some("1\n"))]));
        assert!(finish(&writer, &commits).iter().all(is_landed));
        let mut named = repo.ids(&["-1", &own]);
        named.retain(|id| id.len() == 40);
        for main in [&repo.start, &repo.commit("main", &[("own", Some("2\n"))])] {
            repo.move_main(main);
            let back = std::mem::take(&mut named).into_iter();
            let back: Vec<_> = back.map(|id| (id, Answer::MainGaveUp)).collect();
            assert_eq!(writer.remake(&commits[..1]).unwrap(), back, "{kind}");
            assert_eq!(repo.authors(), ["two"], "{kind}");
            repo.whole();
        }
        assert_eq!(repo.show("own").as_deref(), Some("2"));
    }
}

#[test]
fn a_piece_that_main_has_does_not_land_again() {
    for copied in [false, true] {
        let repo = Repo::new(&[("a", "a\n")]);
        let writer = repo.writer();
        let one = repo.commit("one", &[("x", Some("1\n"))]);
        let on_line = repo.land(&writer, &one);
        repo.land(&writer, &repo.commit("two", &[("y", Some("1\n"))]));
        let main = repo.commit("main", &[("m", Some("1\n"))]);
        let merged = if copied {
            let text = repo.run(&["cat-file", "commit", &on_line]) + "\n";
            repo.object(&(text.replace(&repo.start, &main) + "(cherry picked from commit 1)\n"))
        } else {
            let tree = format!("{one}^{{tree}}");
            repo.run(&["commit-tree", &tree, "-p", &main, "-p", &one, "-m", "merge"])
        };
        let gone = repo
            .commits(&[("main", &merged, vec![("x", None)])])
            .remove(0);
        repo.move_main(&gone);
        let only_main = writer.finish(piece(&main));
        assert_eq!(only_main, Answer::Already(main));
        let Answer::Already(_) = writer.finish(piece(&one)) else {
            panic!("landed twice");
        };
        assert_eq!(writer.remake(&[]).unwrap(), []);
        assert_eq!((repo.authors(), repo.show("x")), (vec!["two".into()], None));
        assert_eq!(
            writer.finish(piece(&one)),
            Answer::Already(if copied { merged } else { one })
        );
    }
}

#[test]
fn what_is_not_the_pieces_fault_is_said_with_the_file() {
    let repo = Repo::new(&[("a", "a\n")]);
    let writer = repo.writer();
    let commits = ["one", "two"].map(|name| repo.commit(name, &[(name, Some("1\n"))]));
    let git = repo.work().join(".git");
    fs::write(git.join("packed-refs.lock"), "").unwrap();
    repo.land(&writer, &commits[0]);
    writer.remake(&commits[..1]).unwrap();
    assert_eq!(repo.out(), [commits[0].clone()].into());
    repo.land(&writer, &commits[0]);
    assert_eq!(repo.out(), [].into());
    repo.move_main(&repo.commit("main", &[("m", Some("1\n"))]));
    assert_eq!(writer.remake(&[]).unwrap(), []);

    let store = git.join("objects");
    let folders = [
        vec![store.clone()],
        fs::read_dir(&store)
            .unwrap()
            .map(|one| one.unwrap().path())
            .collect(),
    ]
    .concat();
    let allow = |mode| {
        for folder in &folders {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    allow(0o555);
    let answers = finish(&writer, &commits);
    allow(0o755);
    let full = |answer: &Answer| matches!(answer, Answer::NotNow(why) if why.contains("objects"));
    assert!(full(&answers[1]), "{answers:?}");
    assert!(is_landed(&writer.finish(piece(&commits[1]))));
    fs::remove_file(git.join("packed-refs.lock")).unwrap();
    repo.whole();
}

#[test]
fn hooks_and_gpg_do_not_run_and_a_signature_is_not_left_out() {
    let repo = Repo::new(&[("a", "a\n")]);
    let (work, writer) = (repo.work(), repo.writer());
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    let main = repo.commit("main", &[("m", Some("1\n"))]);
    let text = repo.run(&["cat-file", "commit", &main]) + "\n";
    let signature = "gpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n -----END PGP SIGNATURE-----";
    let signed = repo.object(&text.replacen("\n\n", &format!("\n{signature}\n\n"), 1));
    repo.move_main(&signed);
    let other = repo.commit("two", &[("y", Some("1\n"))]);
    let ran = repo.base.join("ran");
    let program = format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ran.display());
    let hook = work.join(".git/hooks/reference-transaction");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_executable(hook, &program);
    write_executable(repo.base.join("gpg"), &program);
    let gpg = repo.base.join("gpg").display().to_string();
    for (name, value) in [
        ("hook.no.command", &*gpg),
        ("hook.no.event", "reference-transaction"),
        ("hook.a=b.command", &gpg),
        ("hook.a=b.event", "reference-transaction"),
        ("gpg.program", &gpg),
        ("log.showSignature", "true"),
    ] {
        repo.run(&["config", name, value]);
    }
    let _ = fs::remove_file(&ran);
    assert!(is_landed(&writer.finish(piece(&one))));
    let text = repo.run(&["cat-file", "commit", &other]) + "\n";
    let signed = repo.object(&text.replacen("\n\n", &format!("\n{signature}\n\n"), 1));
    assert!(!ran.exists(), "a program of the settings ran");
    let answer = writer.finish(piece(&signed));
    assert!(matches!(&answer, Answer::NotNow(why) if why.contains("could not be signed")));
}

#[test]
fn a_merge_driver_is_left_to_the_author_and_touches_no_unsaved_work() {
    let repo = Repo::new(&[(".gitattributes", "log merge=ours\n"), ("log", "0\n")]);
    let driver = repo.base.join("driver");
    write_executable(&driver, "#!/bin/sh\ncat $3 >> $4\ncat $3 >> $2\n");
    let runs = format!("{} %O %A %B %P", driver.display());
    repo.run(&["config", "merge.ours.driver", &runs]);
    let log = repo.work().join("log");
    fs::write(&log, "not saved\n").unwrap();
    let status = repo.run(&["status", "--short"]);
    let writer = repo.writer();
    let commits = ["one", "two"].map(|name| repo.commit(name, &[("log", Some(name))]));
    repo.land(&writer, &commits[0]);
    let answer = writer.finish(piece(&commits[1]));
    let why = ["log", "log: needs the merge driver ours"].map(str::to_owned);
    assert_eq!(answer, Answer::Clash(why.into()));
    assert_eq!(fs::read_to_string(log).unwrap(), "not saved\n");
    assert_eq!(repo.run(&["status", "--short"]), status);
    assert_eq!(repo.out(), [commits[1].clone()].into());
    assert!(LineWriter::open(&repo.work(), MAIN, &repo.work().join(".git/state")).is_err());
}

#[test]
fn pieces_of_one_group_see_the_attributes_of_those_before() {
    let repo = Repo::new(&[("log", "")]);
    let writer = repo.writer();
    let union = [(".gitattributes", Some("log merge=union\n"))];
    repo.land(&writer, &repo.commit("attributes", &union));
    for name in ["one", "two"] {
        repo.land(
            &writer,
            &repo.commit(name, &[("log", Some(&format!("{name}\n")))]),
        );
    }
    repo.move_main(&repo.commit("main", &[("log", Some("main\n"))]));
    assert_eq!(writer.remake(&[]).unwrap(), []);
    assert_eq!(repo.show("log").as_deref(), Some("main\none\ntwo"));
    assert_eq!(repo.authors(), ["attributes", "one", "two"]);
}

#[test]
fn the_trailers_of_a_message_stay_trailers() {
    let repo = Repo::new(&[("a", "a\n")]);
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    let text = repo.run(&["cat-file", "commit", &one]);
    let last = format!("Signed-off-by: A <a@x>\n(cherry picked from commit {one})\n");
    let picked = repo.object(&format!("{text}\n\n{last}"));
    repo.land(&repo.writer(), &picked);
    let found = repo.run(&["log", "-1", "--format=%(trailers:key=Signed-off-by)", TIP]);
    assert_eq!(found, "Signed-off-by: A <a@x>");
}

#[test]
fn a_submodule_moved_forward_twice_is_not_a_clash() {
    let lib = Repo::new(&[("a", "a\n")]);
    let two = lib.commit("lib", &[("a", Some("b\n"))]);
    let three = lib
        .commits(&[("lib", &two, vec![("a", Some("c\n"))])])
        .remove(0);
    lib.move_main(&three);
    let repo = Repo::new(&[("a", "a\n")]);
    let from = lib.work().display().to_string();
    let add = [
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        &from,
        "lib",
    ];
    repo.run(&add);
    repo.run(&["-C", "lib", "checkout", "-q", &lib.start]);
    repo.run(&["add", "lib"]);
    repo.run(&["commit", "-q", "-m", "lib"]);
    let start = repo.run(&["rev-parse", "HEAD"]);
    let writer = repo.writer();
    for to in [two, three] {
        repo.run(&["update-index", "--cacheinfo", &format!("160000,{to},lib")]);
        let tree = repo.run(&["write-tree"]);
        repo.land(
            &writer,
            &repo.run(&["commit-tree", &tree, "-p", &start, "-m", &to]),
        );
        assert_eq!(repo.run(&["rev-parse", &format!("{LINE}:lib")]), to);
    }
}

#[test]
fn a_clone_without_all_files_gets_what_it_needs() {
    let far = Repo::new(&[("f", "1\n2\n3\n4\n5\n")]);
    far.run(&["config", "uploadpack.allowFilter", "true"]);
    far.run(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
    for reachable in [true, false] {
        let base = new_folder();
        let from = format!("file://{}", far.work().display());
        git(&base, &["clone", "-q", "--filter=blob:none", &from, "work"]);
        let repo = Repo::at(base, "work");
        let one = repo.commit("one", &[("f", Some("1\n2\n3\n4\nfive\n"))]);
        let two = repo.commit("two", &[("x", Some("1\n"))]);
        let writer = repo.writer();
        assert!(
            finish(&writer, &[two.clone(), one.clone()])
                .iter()
                .all(is_landed)
        );
        let text = format!("one of {reachable}\n2\n3\n4\n5\n");
        let main = far.commit("main", &[("f", Some(&text))]);
        far.run(&["update-ref", "refs/heads/next", &main]);
        repo.run(&["fetch", "-q", "origin", "next"]);
        repo.move_main(&main);
        if !reachable {
            repo.run(&["config", "remote.origin.url", "/nowhere"]);
        }
        let before = repo.run(&["rev-parse", LINE]);
        let back = writer.remake(&[two]);
        let show = repo.show("f");
        if reachable {
            assert_eq!(
                (back, show),
                (Ok(vec![]), Some(text.replace('5', "five").trim().into()))
            );
        } else {
            assert!(matches!(&back, Err(Answer::NotNow(_))), "{back:?}");
            assert_eq!(repo.run(&["rev-parse", LINE]), before);
        }
    }
}

#[test]
fn a_bare_repository_with_worktrees_works_and_an_old_git_is_named() {
    let repo = Repo::new(&[("a", "a\n")]);
    repo.run(&["clone", "-q", "--bare", ".", "../bare.git"]);
    let bare = repo.base.join("bare.git");
    git(
        &bare,
        &["worktree", "add", "-q", "--detach", "../tree", MAIN],
    );
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    let url = repo.work().display().to_string();
    git(
        &bare,
        &[
            "-c",
            "uploadpack.allowAnySHA1InWant=true",
            "fetch",
            "-q",
            &url,
            "refs/tmp/agents",
        ],
    );
    fs::write(repo.base.join("commits"), one).unwrap();
    let explicit = |daemon: &mut Command| {
        daemon.env("LINE_WRITER_FOLDER", "tree");
        daemon
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "safe.bareRepository");
        daemon.env("GIT_CONFIG_VALUE_0", "explicit");
    };
    let ran = daemon(&repo, "", explicit);
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(git(&bare, &["show", &format!("{LINE}:x")]).trim(), "1");
    let old = "[ \"$*\" = \"${*%version}\" ] || { echo git version 2.44.9; exit; }";
    let ran = daemon(&repo, old, |_| {});
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(
        said.contains("needs Git 2.45 or later, not git version 2.44.9"),
        "{said}"
    );
}

fn daemon(repo: &Repo, before: &str, how: impl FnOnce(&mut Command)) -> Output {
    let bin = repo.base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    let calls = repo.base.join("calls").display().to_string();
    let script =
        format!("#!/bin/sh\nPATH='{path}'\necho \"$*\" >> '{calls}'\n{before}\nexec git \"$@\"\n");
    write_executable(bin.join("git"), script);
    let mut daemon = Command::new(std::env::current_exe().unwrap());
    let name = "line_writer::stands_in_for_the_daemon";
    daemon.args(["--exact", name, "--ignored", "--nocapture"]);
    daemon.env("LINE_WRITER_BASE", &repo.base);
    daemon
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    daemon.env("PATH", format!("{}:{path}", bin.display()));
    how(&mut daemon);
    daemon.output().unwrap()
}

#[test]
#[ignore = "started by the tests that kill the writer"]
fn stands_in_for_the_daemon() {
    let Some(base) = std::env::var_os("LINE_WRITER_BASE").map(PathBuf::from) else {
        return;
    };
    let commits = fs::read_to_string(base.join("commits")).unwrap();
    let commits: Vec<_> = commits.lines().map(str::to_owned).collect();
    let tree = std::env::var_os("LINE_WRITER_FOLDER").map_or("work", |_| "tree");
    let mut repo = Repo::at(base, tree);
    repo.made_here = false;
    let writer = repo.writer();
    if let [one] = &commits[..] {
        repo.land(&writer, one);
        return;
    }
    in_three_groups(&repo, &writer, &commits);
    repo.run(&["update-ref", MAIN, "refs/tmp/next"]);
    writer.remake(&commits[7..8]).unwrap();
    if std::env::var_os("LINE_WRITER_DIES").is_some() {
        wait_until("the end of this process", LIMIT, || false);
    }
}

const LATE: &str =
    "sleep 0.1; kill -9 $PPID; sleep 0.3; git \"$@\"; touch \"$LINE_WRITER_BASE/late\"; exit 1";
const DEATHS: [&str; 4] = [
    "kill -9 $PPID; exit 1",
    "kill -9 $PPID; exec git \"$@\"",
    "git \"$@\"; s=$?; kill -9 $PPID; exit $s",
    "(sleep 0.012; kill -9 $PPID) < /dev/null > /dev/null 2>&1 & exec git \"$@\"",
];

fn calls(repo: &Repo) -> Vec<String> {
    let calls = fs::read_to_string(repo.base.join("calls")).unwrap();
    calls.lines().map(str::to_owned).collect()
}

fn states_agree(repo: &Repo) -> BTreeSet<String> {
    let mut known = BTreeSet::new();
    let (there, states) = try_git(&repo.work(), &["reflog", "show", "--format=%H", LINE]);
    let states: Vec<_> = states.lines().filter(|_| there).collect();
    for state in states.into_iter().rev() {
        let [tip, base] = [1, 2].map(|n| format!("{state}^{n}"));
        repo.run(&["merge-base", "--is-ancestor", &base, &tip]);
        let range = ["--first-parent", &tip, "--not", &base];
        let line = repo.ids(&range);
        let commits = repo.run(&[&["log", "--format=%H"], &range[..]].concat());
        assert_eq!(line.len(), commits.lines().count());
        let kept = repo.kept(state);
        for (id, (commit, why)) in &kept {
            assert!(!why.is_empty() && !line.contains(id), "{id} {commit} {why}");
        }
        let mut all: BTreeSet<_> = kept.into_keys().collect();
        all.extend(line.iter().cloned());
        assert!(all.is_superset(&known), "{state} forgets a piece");
        known = all;
    }
    known
}

fn disturbed(before: &str, dies: bool) -> Repo {
    let repo = Repo::new(&TWENTY);
    let commits = twenty(&repo);
    fs::write(repo.base.join("commits"), commits.join("\n")).unwrap();
    let ran = daemon(&repo, before, |daemon| {
        if dies {
            daemon.env("LINE_WRITER_DIES", "1");
        }
    });
    let gate = repo.base.join("gate");
    let open = fs::File::options().read(true).write(true).open(&gate);
    if let Ok(held) = open {
        Gate { path: gate, held }.open();
    }
    let hit = ran.status.signal() == Some(9);
    assert_eq!(
        (hit, ran.status.success()),
        (dies, !dies),
        "{before}: {ran:?}"
    );

    let writer = repo.writer();
    let ended = repo.base.join("late").exists();
    assert_eq!(
        ended,
        before.contains(LATE),
        "a killed writer's Git still works"
    );
    let there = !repo.run(&["for-each-ref", LINE]).is_empty();
    let known = states_agree(&repo);
    let said = String::from_utf8(ran.stdout).unwrap();
    let landed = said.lines().filter_map(|line| line.split_once("landed "));
    let landed: Vec<_> = landed.map(|(_, id)| id).collect();
    for id in &landed {
        assert!(known.contains(*id), "{id} is lost: {before}");
    }
    assert!(dies || landed.len() == 20, "{before}: {landed:?}");
    let (seven, twelve) = (&commits[7], &commits[12]);
    if !there {
        writer.finish(piece(seven));
    }
    writer.remake(&[]).unwrap();
    writer.finish(piece(seven));
    finish(&writer, &commits);
    writer.remake(std::slice::from_ref(seven)).unwrap();
    let mut authors = repo.authors();
    authors.sort();
    let all = (0..20).filter(|n| ![7, 12].contains(n));
    let mut all: Vec<_> = all.map(|n| format!("a{n}")).collect();
    all.sort();
    assert_eq!(authors, all, "{before}");
    assert_eq!(
        repo.out(),
        [seven, twelve].map(Clone::clone).into(),
        "{before}"
    );
    repo.whole();
    repo
}

fn killed(nth: usize, death: &str) {
    let count = "$(wc -l < \"$LINE_WRITER_BASE/calls\")";
    disturbed(&format!("[ {count} -eq {nth} ] && {{ {death}; }}"), true);
}

#[test]
fn a_killed_writer_loses_nothing_and_lands_nothing_twice() {
    let calls = calls(&disturbed("", false));
    let merge = calls.iter().position(|call| call.contains("merge-tree"));
    let (merge, last) = (merge.unwrap() + 1, calls.len());
    std::thread::scope(|scope| {
        for death in DEATHS {
            scope.spawn(move || killed(last, death));
        }
        scope.spawn(|| killed(last * 2 / 3, DEATHS[2]));
        scope.spawn(|| killed(merge, LATE));
    });
}

#[test]
fn a_git_that_dies_at_the_line_holds_up_nobody() {
    let calls = calls(&disturbed("", false));
    let moves = calls
        .iter()
        .filter(|call| call.contains("update-ref refs/langspan"));
    assert_eq!(moves.count(), 4);
    std::thread::scope(|scope| {
        for nth in 1..=4 {
            scope.spawn(move || {
                disturbed(
                    &format!(
                        "case \"$*\" in *update-ref\\ refs/langspan*) \
                         n=\"$LINE_WRITER_BASE/moves\"; echo >> \"$n\"; \
                         if [ $(wc -l < \"$n\") -eq {nth} ]; then \
                         touch \"$LINE_WRITER_BASE/work/.git/refs/langspan/line.lock\"; \
                         kill -9 $$; fi;; esac"
                    ),
                    false,
                )
            });
        }
    });
}

fn lands_alone(repo: &Repo, before: &str, how: impl FnOnce(&mut Command)) {
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    fs::write(repo.base.join("commits"), one).unwrap();
    let ran = daemon(repo, before, how);
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(repo.show("x").as_deref(), Some("1"));
}

#[test]
fn a_merge_that_fails_once_is_tried_again() {
    let once = "case \"$*\" in *merge-tree*) [ -e \"$LINE_WRITER_BASE/once\" ] || \
                { touch \"$LINE_WRITER_BASE/once\"; exit 128; };; esac";
    let repo = Repo::new(&[("a", "a\n")]);
    lands_alone(&repo, once, |_| {});
    assert!(repo.base.join("once").exists());
}

#[test]
fn a_line_that_somebody_else_moved_stays_where_it_is() {
    let repo = Repo::new(&[("a", "a\n")]);
    let one = repo.commit("one", &[("x", Some("1\n"))]);
    fs::write(repo.base.join("commits"), one).unwrap();
    let other = format!(
        "case \"$*\" in *update-ref*) \
         git --git-dir=\"$LINE_WRITER_BASE/work/.git\" update-ref {LINE} {MAIN};; esac"
    );
    let ran = daemon(&repo, &other, |_| {});
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(said.contains("did not land"), "{ran:?}");
    assert_eq!(repo.run(&["rev-parse", LINE]), repo.start);
}

#[test]
fn git_flushes_what_it_writes_before_the_line_moves() {
    let repo = Repo::new(&[("a", "a\n")]);
    let trace = repo.base.join("trace");
    lands_alone(&repo, "", |daemon| {
        daemon.env("GIT_TRACE2_EVENT", &trace);
    });
    let trace = fs::read_to_string(trace).unwrap();
    let events = trace
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
    let (mut names, mut flushed) = (BTreeMap::new(), Vec::new());
    for event in events {
        let sid = event["sid"].as_str().unwrap().to_owned();
        if let Some(argv) = event["argv"]
            .as_array()
            .filter(|_| event["event"] == "start")
        {
            names.insert(
                sid,
                argv.iter()
                    .map(|one| one.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        } else if event["event"] == "counter" && event["category"] == "fsync" {
            let count = event["count"].as_u64().unwrap();
            flushed.push((
                names[&sid].clone(),
                event["name"].as_str().unwrap().to_owned(),
                count,
            ));
        }
    }
    let at = |what: &str, how: &[&str]| {
        flushed.iter().position(|(argv, name, count)| {
            argv.contains(what) && how.contains(&&**name) && *count > 0
        })
    };
    let either = ["writeout-only", "hardware-flush"];
    let objects = at("unpack-objects", &either);
    let line = at("update-ref refs/langspan", &["hardware-flush"]);
    assert!(
        objects.is_some() && line.is_some() && objects < line,
        "{flushed:?}"
    );
}

#[test]
#[ignore = "takes minutes"]
fn a_writer_killed_at_every_step_loses_nothing() {
    let calls = calls(&disturbed("", false)).len();
    std::thread::scope(|scope| {
        for (way, death) in DEATHS.into_iter().enumerate() {
            scope.spawn(move || {
                for run in 0..50 {
                    killed(1 + (run * 4 + way) % calls, death);
                }
                eprintln!("50 kills hit, {calls} calls: {death}");
            });
        }
    });
}

#[test]
#[ignore = "a measurement"]
fn pieces_at_one_instant() {
    let repo = Repo::new(&[]);
    let paths: Vec<_> = (0..50_000)
        .map(|n| format!("d{}/f{n}", n % 5_000))
        .collect();
    let all = paths.iter().map(|path| (&**path, Some(&**path))).collect();
    repo.move_main(&repo.commits(&[("all", &repo.start, all)]).remove(0));
    let writer = repo.writer();
    let timed = |what: &str, call: &dyn Fn()| {
        let begin = Instant::now();
        call();
        eprintln!("{what}: {} ms", begin.elapsed().as_millis());
    };
    let unused = std::cell::RefCell::new(paths.iter());
    let land = |count: usize, from: &str, what: &str| {
        let from = repo.run(&["rev-parse", from]);
        let mut unused = unused.borrow_mut();
        let files: Vec<_> = unused.by_ref().take(count * 3).collect();
        let texts: Vec<_> = files
            .iter()
            .map(|path| format!("{path}\n").repeat(200))
            .collect();
        let files: Vec<_> = files.iter().zip(&texts).collect();
        let works = files.chunks(3).map(|three| {
            let three = three
                .iter()
                .map(|(path, text)| (path.as_str(), Some(text.as_str())));
            ("a", &*from, three.collect())
        });
        let loose = ["-c", "fastimport.unpackLimit=1000000"];
        let commits = repo.import(&works.collect::<Vec<Work>>(), &loose);
        timed(&format!("{count} at once{what}"), &|| {
            assert!(finish(&writer, &commits).iter().all(is_landed));
        });
        commits
    };
    land(1_000, MAIN, " (first)");
    let old = &*format!("{TIP}~1000");
    for (from, what) in [(TIP, ""), (old, ", begun 1,000 commits ago")] {
        for _ in 0..9 {
            land(1, from, what);
        }
        for _ in 0..5 {
            repo.move_main(TIP);
            writer.remake(&[]).unwrap();
            let commits = land(100, from, what);
            timed(&format!("one of 100 out{what}"), &|| {
                assert_eq!(writer.remake(&commits[1..2]).unwrap(), []);
            });
        }
    }
    let names: Vec<_> = (0..10_000).map(|n| format!("k{n}")).collect();
    let kept = repo.commits(&repo.apart(&names));
    let who = "committer LangSpan <> 1700000000 +0000";
    let list: String = kept
        .iter()
        .map(|id| format!("{id} {id} taken out\n"))
        .collect();
    let merges: String = kept[1..].iter().map(|id| format!("merge {id}\n")).collect();
    let [tip, base] = [1, 2].map(|n| repo.run(&["rev-parse", &format!("{LINE}^{n}")]));
    let state = format!(
        "commit refs/tmp/list\nmark :1\n{who}\ndata {}\n{list}from {}\n{merges}deleteall\n\n\
         commit {LINE}\n{who}\ndata 5\nline\nfrom {tip}\nmerge {base}\nmerge :1\n",
        list.len(),
        kept[0]
    );
    plain_git(&repo.work(), &["fast-import", "--quiet", "--force"], &state);
    assert_eq!(repo.out().len(), 10_000);
    for _ in 0..9 {
        land(1, TIP, ", 10,000 kept");
    }
    repo.run(&["gc", "-q"]);
    for _ in 0..9 {
        land(1, TIP, ", 10,000 kept, after git gc");
    }
    repo.whole();
}
