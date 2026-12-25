//! `identity_if_repository` against what Git itself answers for each layout.

use super::{Identity, identity, identity_if_repository};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const CHILD_CWD: &str = "LS_IDENTITY_TEST_CWD";
const HARMLESS: &str = "LANGSPAN_TEST_HARMLESS_GIT_VARIABLE";
const REFUSED: &str = "LS_IDENTITY_TEST_REFUSED";
const EVERY_CHECKOUT_IS_ANOTHER_USERS: (&str, &str) = ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1");

fn clean(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    command
}

fn git(dir: &Path, args: &[&str]) {
    let out = clean("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ls-identity-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        Self(base)
    }

    fn repo(&self, name: &str) -> PathBuf {
        let root = self.0.join(name);
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::write(root.join("src/a.rs"), "pub fn a() {}\n").unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-qm", "init"]);
        root
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Git's own answer, one path at a time; `None` when it refuses either.
fn asked(cwd: &Path) -> Option<Identity> {
    let ask = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(cwd)
            .arg("rev-parse")
            .args(args)
            .output()
            .unwrap();
        out.status.success().then(|| {
            let text = String::from_utf8(out.stdout).unwrap();
            fs::canonicalize(text.strip_suffix('\n').unwrap()).unwrap()
        })
    };
    Some(Identity {
        root: ask(&["--show-toplevel"])?,
        common_dir: ask(&["--path-format=absolute", "--git-common-dir"])?,
    })
}

/// Whether the answer needs no Git process.
fn without_git(cwd: &Path) -> bool {
    let found = super::own_checkout::identity(cwd, Instant::now() + Duration::from_secs(20));
    found.is_some()
}

fn agrees(cwd: &Path) -> Option<Identity> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let expected = asked(cwd);
    let found = identity_if_repository(cwd, deadline).ok().flatten();
    assert_eq!(found, expected, "{}", cwd.display());
    assert_eq!(identity(cwd, deadline).ok(), expected, "{}", cwd.display());
    expected
}

#[test]
fn an_agents_folder_is_placed_by_langspans_notes_and_not_by_its_own_git() {
    let scratch = Scratch::new("agents");
    let main = scratch.repo("main");
    let top = scratch.0.join("state/folders/main/one");
    let made = ["clone", "-q", "--shared", ".", top.to_str().unwrap()];
    git(&main, &made);
    let deadline = Instant::now() + Duration::from_secs(20);
    let common = main.join(".git");
    let head = super::output(&main, &["rev-parse", "HEAD"], deadline, 100).unwrap();
    let head = String::from_utf8(head).unwrap();
    let agents = super::agents::Agents::make(&top, &common, head.trim(), deadline).unwrap();
    fs::write(top.join(".git/config"), "[core]\n\tworktree = /elsewhere\n").unwrap();
    let found = identity(&top.join("src"), deadline).unwrap();
    assert_eq!((found.root, found.common_dir), (top.clone(), common));
    assert!(without_git(&top), "unset GIT_ variables");
    agents.forget().unwrap();
    assert!(identity(&top, deadline).is_err(), "nobody knows this one");
}

#[test]
fn every_checkout_layout_is_placed_as_git_places_it() {
    let scratch = Scratch::new("layouts");
    let main = scratch.repo("main");
    for dir in [&main, &main.join("src"), &main.join("src/deep")] {
        assert_eq!(agrees(dir).unwrap().root, main);
        assert!(without_git(dir), "unset GIT_ variables");
    }

    let linked = scratch.0.join("linked");
    git(&main, &["worktree", "add", "-q", linked.to_str().unwrap()]);
    let placed = agrees(&linked.join("src")).unwrap();
    assert_eq!(placed.root, linked);
    assert_eq!(placed.common_dir, main.join(".git"));
    let detached = scratch.0.join("detached");
    git(
        &main,
        &["config", "branch.main.vscode-merge-base", "origin/main"],
    );
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            detached.to_str().unwrap(),
        ],
    );
    for dir in [&main, &linked, &detached, &detached.join("src")] {
        agrees(dir).unwrap();
        assert!(without_git(dir), "unset GIT_ variables");
    }
    let link = scratch.0.join("by-link");
    git(&main, &["worktree", "add", "-q", link.to_str().unwrap()]);
    let pointer = fs::read_to_string(link.join(".git")).unwrap();
    let own = PathBuf::from(pointer.trim_end().strip_prefix("gitdir: ").unwrap());
    for (file, text) in [
        (own.join("HEAD"), "nothing\n"),
        (own.join("commondir"), "../../../../outer/.git\n"),
        (own.join("config.worktree"), "[core]\n\tbare = true\n"),
        (link.join(".git"), "gitdir: elsewhere\n"),
    ] {
        let before = fs::read(&file).ok();
        fs::write(&file, text).unwrap();
        agrees(&link);
        assert!(!without_git(&link), "{}", file.display());
        match before {
            Some(before) => fs::write(&file, before).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
    }
    fs::remove_dir_all(&own).unwrap();
    assert_eq!(agrees(&link), None);

    let outer = scratch.repo("outer");
    git(
        &outer,
        &["submodule", "--quiet", "add", main.to_str().unwrap(), "sub"],
    );
    assert_eq!(
        agrees(&outer.join("sub/src")).unwrap().root,
        outer.join("sub")
    );

    let nested = outer.join("src/nested");
    fs::create_dir(&nested).unwrap();
    git(&nested, &["init", "-q"]);
    assert_eq!(agrees(&nested).unwrap().root, nested);

    let moved = scratch.repo("moved");
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    git(
        &moved,
        &["config", "core.worktree", elsewhere.to_str().unwrap()],
    );
    agrees(&moved);
    agrees(&elsewhere);
    for dir in [&outer.join("sub"), &moved, &elsewhere] {
        assert!(!without_git(dir), "{}", dir.display());
    }
}

#[test]
fn a_directory_git_gives_no_checkout_for_gets_none() {
    let scratch = Scratch::new("none");
    let main = scratch.repo("main");
    let bare = scratch.0.join("bare.git");
    fs::create_dir(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare"]);
    let plain = scratch.0.join("plain");
    fs::create_dir(&plain).unwrap();
    for dir in [&bare, &bare.join("refs"), &main.join(".git/refs"), &plain] {
        assert_eq!(agrees(dir), None);
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    assert_eq!(identity_if_repository(&plain, deadline), Ok(None));
    assert!(identity_if_repository(&bare, deadline).is_err());

    git(&main, &["config", "core.bare", "true"]);
    assert_eq!(agrees(&main.join("src")), None);
}

#[test]
fn a_repository_git_cannot_read_gets_no_answer() {
    let scratch = Scratch::new("broken");
    let break_config =
        |text: &'static str| move |root: &Path| fs::write(root.join(".git/config"), text).unwrap();
    type Damage = Box<dyn Fn(&Path)>;
    let broken: [(&str, Damage); 6] = [
        ("syntax", Box::new(break_config("[core\nbare = false\n"))),
        (
            "version",
            Box::new(break_config("[core]\n\trepositoryformatversion = 99\n")),
        ),
        (
            "value",
            Box::new(break_config("[core]\n\tfilemode = perhaps\n")),
        ),
        (
            "head",
            Box::new(|root| fs::write(root.join(".git/HEAD"), "nothing\n").unwrap()),
        ),
        (
            "objects",
            Box::new(|root| fs::remove_dir_all(root.join(".git/objects")).unwrap()),
        ),
        (
            "refs",
            Box::new(|root| fs::remove_dir_all(root.join(".git/refs")).unwrap()),
        ),
    ];
    for (name, damage) in broken {
        let root = scratch.repo(name);
        assert!(without_git(&root), "unset GIT_ variables");
        damage(&root);
        agrees(&root);
        assert!(!without_git(&root), "{name}");
    }
}

#[test]
fn a_path_through_a_link_or_with_a_newline_is_placed_as_git_places_it() {
    let scratch = Scratch::new("links");
    let main = scratch.repo("main");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&main, &link).unwrap();
    assert_eq!(agrees(&link.join("src")).unwrap().root, main);
    assert!(without_git(&link.join("src")), "unset GIT_ variables");

    let inner = main.join("inner");
    std::os::unix::fs::symlink(scratch.repo("target").join("src"), &inner).unwrap();
    assert_eq!(agrees(&inner).unwrap().root, scratch.0.join("target"));

    let separate = scratch.0.join("separate");
    fs::create_dir(&separate).unwrap();
    std::os::unix::fs::symlink(main.join(".git"), separate.join(".git")).unwrap();
    agrees(&separate);

    let odd = scratch.repo("two\nlines");
    assert_eq!(agrees(&odd.join("src")).unwrap().root, odd);
    assert!(without_git(&odd.join("src")), "unset GIT_ variables");
}

/// Run by `git_variables_in_the_environment_are_followed` in a process of
/// its own, since a test cannot set this process's environment.
#[test]
fn answers_as_git_does_in_this_environment() {
    if let Some(cwd) = std::env::var_os(CHILD_CWD) {
        let placed = agrees(Path::new(&cwd));
        if std::env::var_os(REFUSED).is_some() {
            assert_eq!(placed, None);
        }
        let harmless = std::env::var_os(HARMLESS).is_some();
        assert_eq!(without_git(Path::new(&cwd)), harmless);
    }
}

#[test]
fn git_variables_in_the_environment_are_followed() {
    let scratch = Scratch::new("environment");
    let main = scratch.repo("main");
    let other = scratch.repo("other");
    let base = scratch.0.to_str().unwrap();
    let main_git = main.join(".git");
    let main_git = main_git.to_str().unwrap();
    let tree = main.to_str().unwrap();
    let explicit = "[safe]\n\tdirectory =\n\tbareRepository = explicit\n";
    let trusts_none = scratch.0.join("trusts-none");
    fs::write(&trusts_none, explicit).unwrap();
    let trusts_none = trusts_none.to_str().unwrap();
    let bare = scratch.0.join("bare");
    let clone = ["clone", "-q", "--bare", ".", bare.to_str().unwrap()];
    git(&main, &clone);
    let settings = scratch.0.join("settings");
    fs::write(
        &settings,
        "[core]\n\tbare = true\n\tworktree = /elsewhere\n",
    )
    .unwrap();
    let settings = settings.to_str().unwrap();
    let trusting = scratch.0.join("trusting");
    fs::write(&trusting, "[safe]\n\tdirectory = *\n").unwrap();
    let trusting = trusting.to_str().unwrap();
    let cases: [(&Path, &[(&str, &str)]); 34] = [
        (&other, &[("GIT_DIR", main_git)]),
        (&other, &[("GIT_DIR", main_git), ("GIT_WORK_TREE", tree)]),
        (&other, &[("GIT_WORK_TREE", tree)]),
        (&main.join("src"), &[("GIT_CEILING_DIRECTORIES", tree)]),
        (
            &main,
            &[
                (REFUSED, "1"),
                EVERY_CHECKOUT_IS_ANOTHER_USERS,
                ("GIT_CONFIG_SYSTEM", "/dev/null"),
            ],
        ),
        (
            &main,
            &[
                (REFUSED, "1"),
                EVERY_CHECKOUT_IS_ANOTHER_USERS,
                ("GIT_CONFIG_SYSTEM", "/dev/null"),
                ("GIT_CONFIG_GLOBAL", settings),
            ],
        ),
        (
            &main,
            &[
                (REFUSED, "1"),
                EVERY_CHECKOUT_IS_ANOTHER_USERS,
                ("GIT_CONFIG_NOSYSTEM", "1"),
            ],
        ),
        (
            &main,
            &[
                EVERY_CHECKOUT_IS_ANOTHER_USERS,
                ("GIT_CONFIG_GLOBAL", trusting),
            ],
        ),
        (&main, &[(HARMLESS, "1"), ("GIT_CONFIG_GLOBAL", trusting)]),
        (&main, &[(HARMLESS, "1"), ("GIT_EDITOR", "true")]),
        (&main, &[(HARMLESS, "1"), ("GIT_PAGER", "cat")]),
        (&main, &[(HARMLESS, "1"), ("GIT_TERMINAL_PROMPT", "0")]),
        (
            &main,
            &[(HARMLESS, "1"), ("GIT_ASKPASS", "/vscode/askpass.sh")],
        ),
        (&main, &[(HARMLESS, "1"), ("GIT_EXEC_PATH", "/usr/bin")]),
        (
            &main,
            &[(HARMLESS, "1"), ("GIT_TRACE2_PARENT_NAME", "commit")],
        ),
        (&main, &[(HARMLESS, "1"), ("GIT_TRACE2_PARENT_SID", "a")]),
        (&main, &[(HARMLESS, "1"), ("GIT_AUTHOR_NAME", "a")]),
        (&main, &[(HARMLESS, "1"), ("GIT_AUTHOR_EMAIL", "a@b.c")]),
        (&main, &[(HARMLESS, "1"), ("GIT_AUTHOR_DATE", "1 +0000")]),
        (&main, &[(HARMLESS, "1"), ("GIT_COMMITTER_NAME", "a")]),
        (&main, &[(HARMLESS, "1"), ("GIT_COMMITTER_EMAIL", "a@b.c")]),
        (&main, &[(HARMLESS, "1"), ("GIT_COMMITTER_DATE", "1 +0000")]),
        (&main, &[(HARMLESS, "1"), ("GIT_CONFIG_NOSYSTEM", "1")]),
        (&main, &[(HARMLESS, "1"), ("GIT_CONFIG_GLOBAL", settings)]),
        (&main, &[(HARMLESS, "1"), ("GIT_CONFIG_SYSTEM", settings)]),
        (
            &main,
            &[
                ("GIT_CONFIG_COUNT", "1"),
                ("GIT_CONFIG_KEY_0", "core.worktree"),
                ("GIT_CONFIG_VALUE_0", base),
            ],
        ),
        (
            &main,
            &[(HARMLESS, "1"), ("GIT_CONFIG_GLOBAL", trusts_none)],
        ),
        (&main.join(".git"), &[("GIT_CONFIG_GLOBAL", trusts_none)]),
        (&bare, &[("GIT_CONFIG_GLOBAL", trusts_none)]),
        (&main, &[("GIT_CONFIG_COUNT", "0")]),
        (&main, &[("GIT_CONFIG_PARAMETERS", "'core.bare=false'")]),
        (&main, &[("GIT_INDEX_FILE", "other-index")]),
        (&main, &[("GIT_COMMON_DIR", main_git)]),
        (&main, &[("GIT_OBJECT_DIRECTORY", "other-objects")]),
    ];
    for (cwd, variables) in cases {
        let out = clean(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "git::identity_tests::answers_as_git_does_in_this_environment",
            ])
            .env(CHILD_CWD, cwd)
            .env("HOME", base)
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{variables:?}: {said}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn another_users_checkout_is_left_to_git() {
    let scratch = Scratch::new("owner");
    let main = scratch.repo("main");
    let linked = scratch.0.join("linked");
    git(&main, &["worktree", "add", "-q", linked.to_str().unwrap()]);
    let me = rustix::process::geteuid();
    let another = rustix::process::Uid::from_raw(me.as_raw() + 1);
    for dir in [&main, &main.join("src"), &linked] {
        assert!(super::own_checkout::placed(dir, me).is_some());
        assert!(super::own_checkout::placed(dir, another).is_none());
    }
}
