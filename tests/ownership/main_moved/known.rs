use super::*;

pub(super) fn counted(f: &Fixture, root: &Path) -> (String, usize) {
    let log = f.base.join("git.log");
    fs::write(&log, "").unwrap();
    let workspace = if root == f.work() { "work" } else { "tree" };
    let told = f.prompt_in(workspace, root);
    let asked = fs::read_to_string(log).unwrap();
    (told, asked.lines().count())
}

pub(super) fn logging(f: &Fixture, more: &str) {
    let bin = f.base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let log = f.base.join("git.log");
    let script = format!(
        "#!/bin/sh\nPATH=${{PATH#*:}}\necho \"$*\" >> '{}'\n{more}exec git \"$@\"\n",
        log.display()
    );
    support::write_executable(bin.join("git"), script);
}

const GIT_FINDS_A_REFTABLE_CHECKOUT: usize = 1;

fn settled_in(f: &Fixture, root: &Path, rest: usize) {
    let quiet = "a prompt that asks Git nothing more, as nothing moved";
    support::wait_until(quiet, WAIT, || counted(f, root).1 == rest);
}

/// What the prompts say until `all` is told and one had nothing left to ask Git.
pub(super) fn all_told(f: &Fixture, all: &[String]) -> String {
    let mut told = String::new();
    support::wait_for("everything to be told once", WAIT, || {
        let (more, asked) = counted(f, &f.work());
        told += &more;
        let done = asked == 0 && all.iter().all(|what| told.contains(what));
        done.then(|| told.clone()).ok_or_else(|| told.clone())
    })
}

pub(super) fn until_git_was_asked(f: &Fixture, what: &str) -> String {
    let (mut told, log) = (String::new(), f.base.join("git.log"));
    fs::write(&log, "").unwrap();
    support::wait_until(what, WAIT, || {
        told += &f.prompt();
        fs::read_to_string(&log).unwrap().contains(what)
    });
    told
}

fn at_work() -> Fixture {
    let f = Fixture::new();
    logging(&f, "");
    f.write("src/lib.rs", &LIB.replace("a: u32", "a: u64"));
    f
}

fn change_on_main(f: &Fixture) {
    let theirs = LIB.replace("a: u32", "a: i64");
    f.on_main(&[("src/lib.rs", Some(&theirs))], "change State");
}

const TOLD: &str = "`State` changed in `src/lib.rs`";

#[test]
fn a_prompt_after_which_nothing_moved_starts_no_git_process() {
    let f = at_work();
    let root = f.work();
    let (_, first) = counted(&f, &root);
    let (_, second) = counted(&f, &root);
    assert_eq!((first, second), (1, 0), "main has nothing new");

    f.on_main(&[("src/other.rs", None)], "a file nobody else has");
    assert!(counted(&f, &root).1 > 0);
    assert_eq!(counted(&f, &root).1, 0, "main is ahead");

    change_on_main(&f);
    assert!(f.told().contains(TOLD));
    settled_in(&f, &root, 0);

    for mark in fs::read_dir(f.state_dir().join("main-moved")).unwrap() {
        fs::write(mark.unwrap().path(), "{\"refs\":").unwrap();
    }
    assert!(counted(&f, &root).1 > 0, "what was kept cannot be read");
}

#[test]
fn a_move_is_told_at_the_next_prompt_wherever_git_keeps_it() {
    type Move = fn(&Fixture);
    let moves: [(&str, Move, Move); 6] = [
        ("a loose ref", |_| {}, change_on_main),
        (
            "a packed ref",
            |f| {
                git(&f.work(), &["pack-refs", "--all"]);
            },
            |f| {
                change_on_main(f);
                git(&f.work(), &["pack-refs", "--all"]);
            },
        ),
        (
            "a ref packed before",
            |f| {
                git(&f.work(), &["pack-refs", "--all"]);
            },
            change_on_main,
        ),
        (
            "the remote's default branch",
            |f| {
                let root = f.work();
                git(&root, &["update-ref", "refs/remotes/origin/one", "HEAD"]);
                points_to(f, "one");
            },
            |f| {
                change_on_main(f);
                git(
                    &f.work(),
                    &["update-ref", "refs/remotes/origin/two", "main"],
                );
                points_to(f, "two");
            },
        ),
        (
            "the branch that is the remote's default",
            |f| {
                let root = f.work();
                git(&root, &["update-ref", "refs/remotes/origin/one", "HEAD"]);
                points_to(f, "one");
                change_on_main(f);
            },
            |f| {
                git(
                    &f.work(),
                    &["update-ref", "refs/remotes/origin/one", "main"],
                );
            },
        ),
        (
            "the branch checked out",
            |f| {
                change_on_main(f);
                git(&f.work(), &["branch", "old", "feat"]);
                git(&f.work(), &["stash", "--quiet"]);
                git(&f.work(), &["merge", "--quiet", "main"]);
            },
            |f| {
                git(&f.work(), &["checkout", "--quiet", "old"]);
                git(&f.work(), &["stash", "pop", "--quiet"]);
            },
        ),
    ];
    for (name, before, moves) in moves {
        let f = at_work();
        before(&f);
        settled_in(&f, &f.work(), 0);
        moves(&f);
        let told = f.told();
        assert!(told.contains(TOLD), "{name}: {told}");
    }
}

fn points_to(f: &Fixture, branch: &str) {
    let to = format!("refs/remotes/origin/{branch}");
    git(
        &f.work(),
        &["symbolic-ref", "refs/remotes/origin/HEAD", &to],
    );
}

#[test]
fn a_move_is_told_in_a_linked_worktree() {
    let f = Fixture::new();
    logging(&f, "");
    let tree = f.base.join("tree");
    let at = tree.to_str().unwrap();
    git(
        &f.work(),
        &["worktree", "add", "--quiet", "-b", "there", at],
    );
    let mine = LIB.replace("a: u32", "a: u64");
    fs::write(tree.join("src/lib.rs"), mine).unwrap();
    git(&tree, &["commit", "--quiet", "-am", "mine"]);
    settled_in(&f, &tree, 0);
    change_on_main(&f);
    support::wait_until(TOLD, WAIT, || counted(&f, &tree).0.contains(TOLD));
    settled_in(&f, &tree, 0);
    let bob = ALICE.replace("0a", "0b");
    support::wait_for("Bob to be told too", WAIT, || {
        let told = f.told_at("SessionStart", &bob, "tree", &tree);
        told.contains(TOLD).then_some(()).ok_or(told)
    });
}

#[test]
fn that_a_checkout_has_all_of_main_is_asked_once_for_every_session_in_it() {
    let f = Fixture::new();
    logging(&f, "");
    let tree = f.base.join("tree");
    let at = tree.to_str().unwrap();
    let mine = ["worktree", "add", "--quiet", "-b", "there", at];
    git(&f.work(), &mine);
    fs::write(tree.join("src/lib.rs"), LIB.replace("a: u32", "a: u64")).unwrap();
    git(&tree, &["commit", "--quiet", "-am", "mine"]);
    change_on_main(&f);
    git(&f.work(), &["merge", "--quiet", "main"]);
    let log = f.base.join("git.log");
    let starts = |session: &str, workspace: &str, root: &Path| {
        fs::write(&log, "").unwrap();
        let told = f.told_at("SessionStart", session, workspace, root);
        let asked = fs::read_to_string(&log).unwrap();
        (told, asked.contains("refs/heads/main"))
    };
    let (_, asked) = starts(ALICE, "work", &f.work());
    assert!(asked, "nobody was here before");
    let bob = ALICE.replace("0a", "0b");
    let (_, asked) = starts(&bob, "work", &f.work());
    assert!(!asked, "Alice's hook asked Git, and nothing moved");
    let (told, _) = starts(&bob, "tree", &tree);
    assert!(told.contains(TOLD), "the other checkout lacks it: {told}");
    git(&f.work(), &["reset", "--quiet", "--hard", "HEAD~1"]);
    let (_, asked) = starts(&ALICE.replace("0a", "0c"), "work", &f.work());
    assert!(asked, "HEAD moved");
}

#[test]
fn a_move_in_a_reftable_is_told() {
    let f = at_work();
    let root = f.work();
    let mine = f.base.join("main-tree");
    git(
        &root,
        &["worktree", "remove", "--force", mine.to_str().unwrap()],
    );
    git(&root, &["refs", "migrate", "--ref-format=reftable"]);
    settled_in(&f, &root, GIT_FINDS_A_REFTABLE_CHECKOUT);
    let blob = f.base.join("theirs.rs");
    fs::write(&blob, LIB.replace("a: u32", "a: i64")).unwrap();
    let blob = git(&root, &["hash-object", "-w", blob.to_str().unwrap()]);
    let entry = format!("100644,{},src/lib.rs", blob.trim());
    git(&root, &["update-index", "--cacheinfo", &entry]);
    let tree = git(&root, &["write-tree"]);
    git(&root, &["reset", "--quiet"]);
    let commit = [
        "commit-tree",
        tree.trim(),
        "-p",
        "main",
        "-m",
        "change State",
    ];
    let commit = git(&root, &commit);
    git(&root, &["update-ref", "refs/heads/main", commit.trim()]);
    assert!(f.told().contains(TOLD));
}

#[test]
fn an_edit_of_mine_where_main_changed_before_is_told() {
    let f = Fixture::new();
    logging(&f, "");
    change_on_main(&f);
    settled_in(&f, &f.work(), 0);
    f.write("src/lib.rs", &LIB.replace("    1\n", "    2\n"));
    settled_in(&f, &f.work(), 0);
    let both = LIB
        .replace("    1\n", "    2\n")
        .replace("a: u32", "a: u64");
    f.claude_writes(ALICE, "write-2", "src/lib.rs", &both);
    assert!(f.told().contains(TOLD));
}

#[test]
fn a_move_while_git_answers_is_told_at_the_next_prompt() {
    let f = at_work();
    let tree = f.base.join("main-tree");
    let main = git(&tree, &["rev-parse", "main"]);
    change_on_main(&f);
    let next = git(&tree, &["rev-parse", "main"]);
    git(&f.work(), &["update-ref", "refs/heads/main", main.trim()]);
    let once = format!(
        "case \"$*\" in *refs/heads/main*) git \"$@\"; [ -e '{flag}' ] || {{ : > '{flag}'; \
         git -C '{tree}' update-ref refs/heads/main {next}; }}; exit 0;; esac\n",
        flag = f.base.join("moved").display(),
        tree = tree.display(),
        next = next.trim(),
    );
    logging(&f, &once);
    assert!(!f.prompt().contains(TOLD));
    assert!(f.told().contains(TOLD));
}

#[test]
fn what_did_not_fit_or_could_not_be_read_is_told_at_a_later_prompt() {
    let f = Fixture::new();
    let broken = f.base.join("broken");
    let fails = "case \"$*\" in *--name-status*) exit 1;; esac";
    logging(
        &f,
        &format!("if [ -e '{}' ]; then {fails}; fi\n", broken.display()),
    );
    let file = |n: usize| format!("src/part_{n}.rs");
    let one = |n, body: &str| format!("pub fn part_{n}() -> u32 {{\n    {body}\n}}\n");
    for n in 0..10 {
        fs::write(f.work().join(file(n)), one(n, "1")).unwrap();
    }
    git(&f.work(), &["add", "src"]);
    git(&f.work(), &["commit", "--quiet", "-m", "mine"]);
    let theirs: Vec<_> = (0..10).map(|n| (file(n), one(n, "2"))).collect();
    let theirs: Vec<_> = (theirs.iter())
        .map(|(file, body)| (file.as_str(), Some(body.as_str())))
        .collect();
    f.on_main(&theirs, "theirs");
    fs::write(&broken, "").unwrap();
    let told = until_git_was_asked(&f, "--name-status");
    assert!(!told.contains("part_0.rs"), "{told}");
    fs::remove_file(broken).unwrap();
    let all = Vec::from_iter((0..10).map(|n| format!("part_{n}.rs")));
    let told = all_told(&f, &all);
    for part in all {
        assert_eq!(told.matches(&part).count(), 1, "{told}");
    }
}

#[test]
fn files_not_compared_are_counted_when_git_is_too_slow_to_find_main() {
    let f = at_work();
    change_on_main(&f);
    logging(&f, "sleep 0.2\n");
    let mut said = String::new();
    support::wait_until("a word about main", WAIT, || {
        said = f.told_within("1500");
        !said.is_empty()
    });
    assert!(
        said.contains("Not compared: 1 file(s) you edited"),
        "{said}"
    );
    assert_eq!(f.told_within("1500"), "", "said once");
    logging(&f, "");
    assert!(f.told().contains(TOLD), "not remembered as nothing new");
}

#[test]
fn a_change_whose_text_could_not_be_read_is_told_at_a_later_prompt() {
    let f = at_work();
    change_on_main(&f);
    logging(&f, "case \"$*\" in *cat-file*) exit 1;; esac\n");
    let told = until_git_was_asked(&f, "cat-file");
    assert!(!told.contains(TOLD), "{told}");
    logging(&f, "");
    assert!(f.told().contains(TOLD));
}
