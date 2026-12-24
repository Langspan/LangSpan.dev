#![cfg(unix)]

use crate::support;

use langspan::git::line_writer::{Answer, LineWriter, Piece};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant},
};
use support::{git, scratch_dir, try_git, wait_until, write_executable};

const LIMIT: Duration = Duration::from_secs(60);
const LINE: &str = "refs/langspan/line";
const MAIN: &str = "refs/heads/main";
const OUT: &str = "refs/langspan/out/";

type Work<'a> = (&'a str, &'a str, Vec<(&'a str, Option<&'a str>)>);

struct Repo {
    base: PathBuf,
    folder: &'static str,
    start: String,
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
        let base = scratch_dir("ls-line-writer");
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
        let range = format!("{MAIN}..{LINE}");
        let log = self.run(&["log", "--reverse", "--format=%an", &range]);
        log.lines().map(str::to_owned).collect()
    }

    fn out(&self) -> BTreeSet<String> {
        let refs = self.run(&["for-each-ref", "--format=%(refname:lstrip=3)", OUT]);
        refs.lines().map(str::to_owned).collect()
    }

    fn whole(&self) {
        let (clean, said) = try_git(&self.work(), &["fsck", "--strict", "--no-dangling"]);
        assert!(clean, "{said}");
        let bases = self.run(&["for-each-ref", "refs/langspan/base"]);
        assert_eq!(bases.lines().count(), 1, "{bases}");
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

/// Twenty pieces of which the thirteenth stands on the lines of the eighth. The
/// writer stops at the first one until there is a file called `open`.
fn twenty(repo: &Repo) -> Vec<String> {
    let names: Vec<_> = (0..20).map(|n| format!("a{n}")).collect();
    let mut works = repo.apart(&names);
    works[0].2.push(("gate", Some("a0\n")));
    works[7].2 = vec![("shared", Some("one\nbad\ntwo\n"))];
    let seven = repo.commits(&works[7..8]).remove(0);
    works[12] = ("a12", &seven, vec![("shared", Some("one\nbad 12\ntwo\n"))]);
    let base = repo.base.display();
    let wait = format!("until [ -e '{base}/open' ]; do sleep 0.01; done");
    let driver = format!("echo merging %P; touch '{base}/reached'; {wait}");
    repo.run(&["config", "merge.gate.driver", &driver]);
    repo.move_main(&repo.commit("main", &[("gate", Some("main\n"))]));
    repo.commits(&works)
}

const TWENTY: [(&str, &str); 3] = [
    (".gitattributes", "gate merge=gate\n"),
    ("gate", "\n"),
    ("shared", "one\ntwo\n"),
];

fn in_three_groups(repo: &Repo, writer: &LineWriter, commits: &[String]) -> Vec<Answer> {
    let say = |commit: &String| {
        let answer = writer.finish(piece(commit));
        if is_landed(&answer) {
            println!("landed {commit}");
        }
        answer
    };
    let mut answers = vec![say(&commits[7])];
    std::thread::scope(|scope| {
        let first = scope.spawn(|| say(&commits[0]));
        wait_until("the first piece to be merged", LIMIT, || {
            first.is_finished() || repo.base.join("reached").exists()
        });
        let rest = commits
            .iter()
            .enumerate()
            .filter(|(n, _)| ![0, 7].contains(n));
        let rest = rest.map(|(_, commit)| scope.spawn(move || say(commit)));
        let rest: Vec<_> = rest.collect();
        wait_until("everybody to wait", LIMIT, || {
            first.is_finished() || writer.waiting() == 18
        });
        fs::write(repo.base.join("open"), "").unwrap();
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
    std::thread::scope(|scope| {
        let first = scope.spawn(|| writer.finish(piece(&commits[0])));
        let reached = || repo.base.join("reached").exists();
        wait_until("the first piece to be merged", LIMIT, reached);
        let one = &commits[1];
        let twins = [one, one].map(|one| scope.spawn(|| writer.finish(piece(one))));
        wait_until("both to wait", LIMIT, || writer.waiting() == 2);
        fs::write(repo.base.join("open"), "").unwrap();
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
    fs::write(repo.base.join("open"), "").unwrap();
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
    let kept = repo.run(&["rev-parse", &format!("{LINE}~1")]);
    assert_eq!(first, Answer::Landed(kept.clone()));
    let moved = commit("main");
    repo.run(&["update-ref", MAIN, &moved]);
    writer.remake(&[]).unwrap();
    assert_eq!(repo.run(&["rev-parse", &format!("{LINE}~2")]), moved);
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
    assert_eq!(repo.run(&["show", &format!("{OUT}{two}:x/y")]), "inside");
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
    repo.run(&["update-ref", &format!("{OUT}{one}"), &one]);
    assert_eq!(writer.finish(piece(&one)), Answer::Already(at));
    assert_eq!(repo.out(), [].into());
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
    let message = repo.run(&["log", "-1", "--format=%B", LINE]);
    assert_eq!(message, format!("work of one\n\nLangSpan-Piece: {commit}"));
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
        for main in [&repo.start, &repo.commit("main", &[("own", Some("2\n"))])] {
            repo.move_main(main);
            assert_eq!(writer.remake(&commits[..1]).unwrap(), [], "{kind}");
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
    assert!(is_landed(&writer.finish(piece(&commits[0]))));
    fs::remove_file(git.join("packed-refs.lock")).unwrap();

    let held = git.join("refs/langspan/line.lock");
    fs::write(&held, "").unwrap();
    let answer = writer.finish(piece(&commits[1]));
    assert!(
        matches!(&answer, Answer::NotNow(why) if why.contains("line.lock")),
        "{answer:?}"
    );
    fs::remove_file(held).unwrap();

    let other = format!("refs/langspan/base/{}", commits[0]);
    repo.run(&["update-ref", &other, &commits[0]]);
    let answer = writer.finish(piece(&commits[1]));
    assert!(
        matches!(&answer, Answer::NotNow(why) if why.contains("made again")),
        "{answer:?}"
    );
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
    let answer = writer.finish(piece(&signed));
    assert!(matches!(&answer, Answer::Refused(why) if why.contains("signs its commits")));
    assert!(!ran.exists(), "a program of the settings ran");
}

#[test]
fn a_merge_driver_runs_in_the_checkout_and_may_talk() {
    let repo = Repo::new(&[(".gitattributes", "log merge=ours\n"), ("log", "0\n")]);
    write_executable(
        repo.work().join("driver"),
        "#!/bin/sh\necho merging\nread x\ncat $3 >> $2\n",
    );
    repo.run(&["config", "merge.ours.driver", "./driver %O %A %B # joins"]);
    let writer = repo.writer();
    for name in ["one", "two"] {
        repo.land(&writer, &repo.commit(name, &[("log", Some(name))]));
    }
    assert_eq!(repo.show("log").as_deref(), Some("onetwo"));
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
    let found = repo.run(&["log", "-1", "--format=%(trailers:key=Signed-off-by)", LINE]);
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
        let base = scratch_dir("ls-line-writer");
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
        let back = writer.remake(&[two]).unwrap();
        let show = repo.show("f");
        if reachable {
            assert_eq!(
                (back, show),
                (vec![], Some(text.replace('5', "five").trim().into()))
            );
        } else {
            assert!(
                matches!(&back[..], [(id, Answer::NotNow(_))] if *id == one),
                "{back:?}"
            );
            assert_eq!(repo.out().len(), 2);
            assert!(matches!(writer.finish(piece(&one)), Answer::NotNow(_)));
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

/// Runs the writer in a process of its own, with a Git that first does `before`.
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
    let repo = Repo::at(base, tree);
    let writer = repo.writer();
    if let [one] = &commits[..] {
        repo.land(&writer, one);
        return;
    }
    in_three_groups(&repo, &writer, &commits);
    let _ = writer.remake(&commits[7..8]);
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

/// Twenty pieces and a bad one taken out, disturbed by `before`; then a new
/// writer goes on. Nothing may be lost or land twice.
fn disturbed(before: &str, dies: bool) -> Repo {
    let repo = Repo::new(&TWENTY);
    let commits = twenty(&repo);
    fs::write(repo.base.join("commits"), commits.join("\n")).unwrap();
    let ran = daemon(&repo, before, |daemon| {
        if dies {
            daemon.env("LINE_WRITER_DIES", "1");
        }
    });
    fs::write(repo.base.join("open"), "").unwrap();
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
    let line = if there { LINE } else { MAIN };
    let mut kept = repo.run(&["log", "--format=%B", line, "--not", MAIN]);
    for id in repo.out() {
        kept += &repo.run(&["log", "-1", "--format=%H%n%B", &format!("{OUT}{id}")]);
    }
    for line in String::from_utf8(ran.stdout).unwrap().lines() {
        if let Some((_, id)) = line.split_once("landed ") {
            assert!(kept.contains(id), "{id} is lost: {before}");
        }
    }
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

/// The `nth` time that Git moves refs, it dies after the first `refs` of them
/// and leaves the locks of the others.
fn half_moved(nth: usize, refs: usize) {
    let before = format!(
        "case \"$*\" in *update-ref*) n=\"$LINE_WRITER_BASE/moves\"; echo >> \"$n\"; \
         if [ $(wc -l < \"$n\") -eq {nth} ]; then cat > \"$n.all\"; \
         head -n {refs} \"$n.all\" > \"$n.some\"; git \"$@\" < \"$n.some\"; \
         touch \"$LINE_WRITER_BASE/work/.git/refs/langspan/line.lock\"; kill -9 $$; fi;; esac"
    );
    let repo = disturbed(&before, false);
    let asked = fs::read_to_string(repo.base.join("moves.all")).unwrap();
    assert!(asked.lines().count() > refs, "{nth}: {asked}");
}

/// The refs of an undisturbed run, in the order in which they move.
const MOVES: [usize; 6] = [1, 1, 1, 1, 3, 1];

#[test]
fn a_git_that_dies_between_two_refs_loses_nothing() {
    std::thread::scope(|scope| {
        for (nth, refs) in [(1, 0), (2, 0), (5, 0), (5, 1), (5, 2), (6, 0)] {
            scope.spawn(move || half_moved(nth, refs));
        }
    });
    let calls = calls(&disturbed("", false));
    let moves = calls.iter().filter(|call| call.contains("update-ref"));
    assert_eq!(moves.count(), MOVES.len());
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
    let old = &*format!("{LINE}~1000");
    for (from, what) in [(LINE, ""), (old, ", begun 1,000 commits ago")] {
        for _ in 0..9 {
            land(1, from, what);
        }
        for _ in 0..5 {
            repo.move_main(LINE);
            writer.remake(&[]).unwrap();
            let commits = land(100, from, what);
            timed(&format!("one of 100 out{what}"), &|| {
                assert_eq!(writer.remake(&commits[1..2]).unwrap(), []);
            });
        }
    }
    let kept = (0..10_000).map(|n| format!("create {OUT}{n:040x} {}\n", repo.start));
    plain_git(
        &repo.work(),
        &["update-ref", "--stdin"],
        &kept.collect::<String>(),
    );
    for _ in 0..9 {
        land(1, LINE, ", 10,000 kept");
    }
    repo.run(&["gc", "-q"]);
    for _ in 0..9 {
        land(1, LINE, ", 10,000 kept, after git gc");
    }
    repo.whole();
}
