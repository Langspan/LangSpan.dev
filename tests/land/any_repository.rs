#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT, number},
    own_folders::{World, said},
    support::{self, git},
};
use std::{fs, path::PathBuf};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";

impl World {
    pub(crate) fn put(&self, files: &[(&str, &str)]) {
        for (file, text) in files {
            let file = self.person().join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
    }

    pub(crate) fn project(&self, files: &[(&str, &str)]) {
        self.put(files);
        let person = self.person();
        git(&person, &["add", "."]);
        git(&person, &["commit", "-q", "--no-verify", "-m", "project"]);
        git(&person, &["push", "-q", "origin", "main"]);
    }

    pub(crate) fn set(&self, settings: &[(&str, &str)]) {
        for (name, value) in settings {
            git(&self.person(), &["config", name, value]);
        }
    }

    pub(crate) fn key(&self, passphrase: &str) -> String {
        let key = self.base.join("key");
        let mut make = self.command("ssh-keygen", &self.base);
        make.args(["-q", "-t", "ed25519", "-N", passphrase, "-f"]);
        let (made, text) = said(make.arg(&key));
        assert!(made, "{text}");
        let public = fs::read_to_string(self.base.join("key.pub")).unwrap();
        fs::write(self.base.join("signers"), format!("* {public}")).unwrap();
        let signers = self.base.join("signers").display().to_string();
        let key = key.display().to_string();
        self.set(&[
            ("gpg.format", "ssh"),
            ("user.signingkey", &key),
            ("gpg.ssh.allowedSignersFile", &signers),
            ("log.showSignature", "true"),
            ("commit.gpgsign", "true"),
        ]);
        key
    }

    fn signatures(&self) -> String {
        let signers = self.base.join("signers");
        let signers = format!("gpg.ssh.allowedSignersFile={}", signers.display());
        let ask = ["-c", &signers, "log", "--format=%s:%G?", "main"];
        git(&self.base.join("hub"), &ask)
    }
}

fn piece(agent: &Agent, name: &str) -> (PathBuf, String) {
    let folder = agent.sent_away();
    fs::write(folder.join(name), "x\n").unwrap();
    let said = agent.commits(&folder, name);
    (folder, said)
}

#[test]
fn what_lands_is_signed_again_with_the_persons_own_key() {
    let world = World::new();
    world.key("");
    let (on, text) = world.switches_on(&[]);
    assert!(on, "{text}");
    let _daemon = world.coordinator();
    for (session, name) in [(ONE, "a.txt"), (TWO, "b.txt")] {
        let (_, said) = piece(&world.agent(session), name);
        assert!(said.contains("is on the line."), "{said}");
    }
    world.lands("both pieces to land", "b.txt");
    let signed = world.signatures();
    assert!(
        signed.contains("a.txt:G") && signed.contains("b.txt:G"),
        "{signed}"
    );
}

#[test]
fn nothing_goes_out_unsigned_unless_the_person_says_so() {
    let world = World::new();
    world.key("a passphrase");
    let (on, text) = world.switches_on(&[]);
    assert!(!on && !world.is_on(), "{text}");
    assert!(
        text.contains("commit.gpgsign") && text.contains("line on unsigned"),
        "{text}"
    );
    assert!(!text.contains("passphrase for"), "it asked: {text}");

    let (on, text) = world.switches_on(&["unsigned"]);
    assert!(on && text.contains("not signed"), "{text}");
    let folder = world.folder("one");
    world.set(&[("commit.gpgsign", "false")]);
    world.piece(&folder, "a.txt");
    world.set(&[("commit.gpgsign", "true")]);
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed, "{text}");
    assert!(world.signatures().contains("a.txt:N"));

    let key = world.base.join("key").display().to_string();
    let mut open = world.command("ssh-keygen", &world.base);
    open.args(["-q", "-p", "-P", "a passphrase", "-N", "", "-f", &key]);
    assert!(said(&mut open).0);
    let (on, text) = world.switches_on(&[]);
    assert!(on, "{text}");
    world.piece(&folder, "b.txt");
    fs::remove_file(&key).unwrap();
    git(
        &world.person(),
        &["pull", "-q", "--ff-only", "origin", "main"],
    );
    fs::write(world.person().join("c.txt"), "c\n").unwrap();
    git(&world.person(), &["add", "c.txt"]);
    git(
        &world.person(),
        &["-c", "commit.gpgsign=false", "commit", "-qm", "c.txt"],
    );
    git(&world.person(), &["push", "-q", "origin", "main"]);
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(!landed && text.contains("sign"), "{text}");
    assert!(!world.on_main().contains(&"b.txt".into()));
}

#[test]
fn a_key_program_that_would_ask_is_told_not_to() {
    let world = World::new();
    let program = world.base.join("gpg");
    support::write_executable(
        program.clone(),
        "#!/bin/sh\necho \"$*\" >> \"$HOME/asked\"\necho 'no pinentry' >&2\nexit 2\n",
    );
    let examined_by_macos = world.command(&program, &world.base).output().unwrap();
    assert_eq!(examined_by_macos.status.code(), Some(2));
    fs::remove_file(world.base.join("asked")).unwrap();
    world.set(&[
        ("gpg.program", program.to_str().unwrap()),
        ("commit.gpgsign", "true"),
    ]);
    let (on, text) = world.switches_on(&[]);
    assert!(!on && text.contains("no pinentry"), "{text}");
    let asked = fs::read_to_string(world.base.join("asked")).unwrap();
    assert!(
        asked.contains("--batch") && asked.contains("--pinentry-mode error"),
        "{asked}"
    );
}

#[test]
fn a_piece_calls_the_lander_again_once_it_is_on_the_line() {
    let world = World::new();
    let program = world.base.join("gpg");
    let lines = world.base.join("state/line");
    let text = format!(
        "#!/bin/sh\ncat >/dev/null\necho x >> \"$HOME/signed\"\nrm -f '{}'/*/waiting\nprintf '\\n[GNUPG:] SIG_CREATED D\\n' >&2\necho signature\n",
        lines.display()
    );
    support::write_executable(program.clone(), &text);
    world.set(&[
        ("gpg.program", program.to_str().unwrap()),
        ("commit.gpgsign", "true"),
    ]);
    world.on();
    let signed = || fs::read_to_string(world.base.join("signed")).unwrap().len();
    let agent = world.agent(ONE);
    let before = signed();
    let (_, said) = piece(&agent, "a.txt");
    assert!(said.contains("is on the line."), "{said}");
    assert!(signed() > before + 2, "the line signs its own copy");
    assert!(world.place().join("waiting").exists());
}

#[test]
fn a_main_that_takes_no_pushes_is_asked_once() {
    let world = World::new();
    let hook = world.base.join("hub/hooks/pre-receive");
    support::write_executable(
        hook.clone(),
        "#!/bin/sh\necho x >> ../asked\necho 'GH006: Protected branch update failed' >&2\nexit 1\n",
    );
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let (folder, said) = piece(&agent, "a.txt");
    assert!(said.contains("is on the line."), "{said}");
    support::wait_until("the lander to say so", LIMIT, || {
        world.lander_said().contains("takes no pushes from here")
    });
    fs::write(folder.join("b.txt"), "b\n").unwrap();
    let said = agent.commits(&folder, "b.txt");
    let plain = "takes no pushes from here";
    assert!(
        said.contains(plain) && said.contains("gh pr create") && said.contains("Tell the person"),
        "{said}"
    );
    let called = world.place().join("waiting");
    support::wait_until("the lander to end", LIMIT, || !called.exists());
    let asked = || fs::read_to_string(world.base.join("asked")).unwrap();
    assert_eq!(asked(), "x\n", "{}", world.lander_said());
    assert_eq!(world.lander_said().matches(plain).count(), 1);

    fs::remove_file(hook).unwrap();
    world.on();
    world.lands("both pieces to land", "b.txt");
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
}

#[test]
fn an_agent_hears_that_nothing_lands_now() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    world.during("[ -e b.txt ] || { echo error: broken; exit 1; }\n");
    let agent = world.agent(ONE);
    let (folder, _) = piece(&agent, "a.txt");
    support::wait_until("the lander to say so", LIMIT, || {
        world.lander_said().contains("itself fails its check")
    });
    fs::write(folder.join("b.txt"), "b\n").unwrap();
    let said = agent.commits(&folder, "b.txt");
    assert!(
        said.contains("nothing lands now: main itself fails its check"),
        "{said}"
    );
    world.lands("both pieces to land", "b.txt");
    fs::write(folder.join("c.txt"), "c\n").unwrap();
    let said = agent.commits(&folder, "c.txt");
    assert!(!said.contains("nothing lands now"), "{said}");
}

#[test]
fn a_commit_right_after_the_push_does_not_hear_that_nothing_lands() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    world.during("echo error: broken; exit 1\n");
    let (folder, _) = piece(&world.agent(ONE), "a.txt");
    support::wait_until("the lander to say so", LIMIT, || {
        world.lander_said().contains("itself fails its check")
    });
    let called = world.place().join("waiting");
    support::wait_until("the lander to rest", LIMIT, || !called.exists());
    let while_the_lander_still_pushes = format!(
        "#!/bin/sh\n[ ! -e \"$HOME/told\" ] || exit 0\nunset $(git rev-parse --local-env-vars)\ncd '{}' && echo b > b.txt && git add b.txt && git commit -m b.txt > \"$HOME/told\" 2>&1\n",
        folder.display()
    );
    world.script("hub/hooks/post-receive", &while_the_lander_still_pushes);
    fs::remove_file(world.base.join("during")).unwrap();
    world.line(&world.person(), &["land"]);
    world.lands("both pieces to land", "b.txt");
    let told = fs::read_to_string(world.base.join("told")).unwrap();
    assert!(told.contains("is on the line."), "{told}");
    assert!(!told.contains("nothing lands now"), "{told}");
}

#[test]
fn a_lander_and_its_check_end_when_the_project_is_deleted() {
    for (check, says) in [
        ("sleep 300\n", ""),
        ("sleep 1\nexit 1\n", "itself fails its check"),
    ] {
        let world = World::new();
        world.on();
        let _daemon = world.coordinator();
        let who = "echo $PPID > \"$HOME/lander\"\necho $$ > \"$HOME/check\"\n";
        world.during(&(who.to_owned() + check));
        piece(&world.agent(ONE), "a.txt");
        let [lander, check] = ["lander", "check"].map(|file| number(&world.base.join(file)));
        support::wait_until("the lander to say so", LIMIT, || {
            world.lander_said().contains(says)
        });
        fs::remove_dir_all(world.person()).unwrap();
        support::process_gone(lander);
        support::process_gone(check);
    }
}

const NO_TWO: &str = "#!/bin/sh\ngit diff --cached | grep -q '^+two' && { echo 'project check: no two' >&2; exit 1; }\nexit 0\n";

impl World {
    pub(crate) fn script(&self, file: &str, text: &str) -> PathBuf {
        let file = self.base.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        support::write_executable(file.clone(), text);
        file
    }

    fn first_on_path(&mut self) {
        let mut path = std::ffi::OsString::from(self.base.join("bin"));
        path.push(":");
        path.push(&self.path);
        self.path = path;
    }

    fn git_that_runs_no_hook_of_the_settings(&mut self) {
        let text =
            "#!/bin/sh\nPATH=${PATH#*:} exec git -c hook.langspan-line.enabled=false \"$@\"\n";
        self.script("bin/git", text);
        self.first_on_path();
    }
}

#[test]
fn a_hook_of_the_persons_own_stays_and_runs_beside_ours() {
    for old in [false, true] {
        let mut world = World::new();
        if old {
            world.git_that_runs_no_hook_of_the_settings();
        }
        let theirs = "#!/bin/sh\nbasename \"$PWD\" >> \"$HOME/ran\"\n";
        let hook = world.script("person/.git/hooks/post-commit", theirs);
        let before = fs::read(&hook).unwrap();
        world.on();
        let _daemon = world.coordinator();
        let agent = world.agent(ONE);
        let (folder, said) = piece(&agent, "a.txt");
        assert_eq!(said.matches("is on the line.").count(), 1, "{old}: {said}");
        fs::write(folder.join("b.txt"), "b\n").unwrap();
        let said = agent.commits(&folder, "b.txt");
        assert_eq!(said.matches("is on the line.").count(), 1, "{old}: {said}");
        world.lands("both pieces to land", "b.txt");
        assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
        assert_eq!(fs::read(&hook).unwrap(), before);
        let settings = world.person().join(".git/config");
        let entry = || {
            fs::read_to_string(&settings)
                .unwrap()
                .contains("langspan-line")
        };
        assert!(entry());
        let (off, text) = world.line(&world.person(), &["off"]);
        assert!(off, "{text}");
        let (gone, text) = world.uninstall(false);
        assert!(gone && !entry(), "{text}");
        assert_eq!(fs::read(&hook).unwrap(), before);
        let ran = fs::read_to_string(world.base.join("ran")).unwrap();
        assert_eq!(ran.lines().count(), 2, "{ran}");
    }
}

#[test]
fn commit_checks_in_a_tracked_hooks_path_run_and_reach_the_agent() {
    let mut world = World::new();
    world.git_that_runs_no_hook_of_the_settings();
    world.script("person/.githooks/pre-commit", NO_TWO);
    world.project(&[]);
    world.set(&[("core.hooksPath", ".githooks")]);
    world.on();
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let (folder, told) = piece(&agent, "a.txt");
    assert!(told.contains("is on the line."), "{told}");
    fs::write(folder.join("b.txt"), "two\n").unwrap();
    git(&folder, &["add", "b.txt"]);
    let mut commit = world.command("git", &folder);
    let (made, text) = said(commit.args(["commit", "-m", "b.txt"]));
    assert!(!made && text.contains("project check: no two"), "{text}");
}

const STAND_IN_FOR_LFS: &str = r#"#!/bin/sh
store=$(git rev-parse --path-format=absolute --git-common-dir)/lfs/objects
mkdir -p "$store" "$HOME/lfs-hub"
case $1 in
clean) cat > "$store/new.$$"; id=$(git hash-object --no-filters "$store/new.$$"); mv "$store/new.$$" "$store/$id"; echo "oid $id";;
smudge) read -r _ id; [ -f "$store/$id" ] || cp "$HOME/lfs-hub/$id" "$store/$id" || exit 2; cat "$store/$id";;
pre-push) cat > /dev/null; cp "$store"/* "$HOME/lfs-hub/";;
esac
"#;

#[test]
fn large_files_go_with_their_pieces() {
    let mut world = World::new();
    world.script("bin/git-lfs", STAND_IN_FOR_LFS);
    world.first_on_path();
    for hook in ["post-checkout", "post-commit", "post-merge", "pre-push"] {
        let text = format!("#!/bin/sh\ngit lfs {hook} \"$@\"\n");
        world.script(&format!("person/.git/hooks/{hook}"), &text);
    }
    world.set(&[
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.required", "true"),
    ]);
    world.put(&[
        (".gitattributes", "*.bin filter=lfs -text\n"),
        ("big.bin", "big\n"),
    ]);
    let person = world.person();
    for words in [
        vec!["add", "."],
        vec!["commit", "-qm", "project"],
        vec!["push", "-q", "origin", "main"],
    ] {
        let (done, text) = said(world.command("git", &person).args(words));
        assert!(done, "{text}");
    }
    let check = "[ \"$(cat big.bin)\" = big ] || { echo 'error: only the pointer'; exit 1; }\n";
    world.during(check);
    world.on();
    let _daemon = world.coordinator();
    let (folder, said) = piece(&world.agent(ONE), "new.bin");
    assert!(said.contains("is on the line."), "{said}");
    assert_eq!(fs::read_to_string(folder.join("big.bin")).unwrap(), "big\n");
    world.lands("the piece to land", "new.bin");
    let pointer = git(&world.base.join("hub"), &["show", "main:new.bin"]);
    let id = pointer.trim().strip_prefix("oid ").expect("a pointer");
    let sent = fs::read_to_string(world.base.join("lfs-hub").join(id));
    assert_eq!(sent.unwrap(), "x\n");
}

#[test]
fn files_that_worktreeinclude_names_go_along_and_nothing_else_does() {
    let world = World::new();
    world.set(&[("core.hooksPath", ".husky/_")]);
    let _ = fs::remove_file(world.person().join(".git/hooks/pre-commit"));
    world.project(&[
        (".gitignore", ".env\nsecret\ndeps/\nlocal/\nlink\n"),
        (".husky/pre-commit", NO_TWO),
        (
            "check.sh",
            "[ \"$(cat .env)\" = key-of-the-person ] || { echo 'error: no .env'; exit 1; }\n",
        ),
    ]);
    world.put(&[
        (".env", "key-of-the-person\n"),
        ("secret", "s\n"),
        ("deps/one/.env", "d\n"),
        ("local/settings.json", "{}\n"),
        ("mine.env", "not ignored\n"),
        (".husky/_/.gitignore", "*\n"),
    ]);
    support::write_new_executable(
        world.person().join(".husky/_/pre-commit"),
        "#!/bin/sh\nexec sh .husky/pre-commit\n",
    );
    std::os::unix::fs::symlink("/etc/hosts", world.person().join("link")).unwrap();
    let (on, text) = world.switches_on(&[]);
    assert!(
        on && text.contains(".husky/_") && text.contains(".worktreeinclude"),
        "{text}"
    );

    world.put(&[(
        ".worktreeinclude",
        ".env\nmine.env\nlink\nlocal/\n.husky/_/\n",
    )]);
    let (on, text) = world.switches_on(&[]);
    assert!(on && !text.contains(".worktreeinclude"), "{text}");
    let _daemon = world.coordinator();
    let agent = world.agent(ONE);
    let (folder, told) = piece(&agent, "a.txt");
    assert!(told.contains("is on the line."), "{told}");
    for there in [".env", "local/settings.json", ".husky/_/pre-commit"] {
        assert!(folder.join(there).exists(), "{there}");
    }
    for not_there in ["secret", "deps", "mine.env", "link"] {
        assert!(
            folder.join(not_there).symlink_metadata().is_err(),
            "{not_there}"
        );
    }
    assert_eq!(git(&folder, &["status", "--porcelain"]), "");
    world.lands("the piece to land", "a.txt");
    let files = git(
        &world.base.join("hub"),
        &["ls-tree", "-r", "--name-only", "main"],
    );
    assert!(
        !files.contains(".env") && !files.contains("local"),
        "{files}"
    );

    fs::write(folder.join("b.txt"), "two\n").unwrap();
    git(&folder, &["add", "b.txt"]);
    let mut commit = world.command("git", &folder);
    let (made, text) = said(commit.args(["commit", "-m", "b.txt"]));
    assert!(!made && text.contains("project check: no two"), "{text}");
    git(&folder, &["rm", "-qf", "b.txt"]);
    let other = world.agent(TWO);
    let changed = other.sent_away();
    fs::write(changed.join(".env"), "an agent's own\n").unwrap();
    other.event("SessionEnd", &world.person(), "", &serde_json::json!({}));
    agent.event("SessionEnd", &world.person(), "", &serde_json::json!({}));
    support::wait_until("the folder to go", LIMIT, || !folder.exists());
    assert!(changed.join(".env").exists());
    let env = fs::read_to_string(world.person().join(".env")).unwrap();
    assert_eq!(env, "key-of-the-person\n");
    let kept = std::process::Command::new("grep")
        .args([
            "-rl",
            "key-of-the-person",
            "--include=*.log",
            "--include=*.stderr",
        ])
        .arg(&world.base)
        .output();
    assert_eq!(String::from_utf8(kept.unwrap().stdout).unwrap(), "");
}

#[test]
fn a_project_with_submodules_is_told_so() {
    let world = World::new();
    let lib = world.base.join("lib");
    git(&world.base, &["clone", "-q", "hub", "lib"]);
    let add = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
    git(
        &world.person(),
        &[add.as_slice(), &[lib.to_str().unwrap(), "lib"]].concat(),
    );
    world.project(&[]);
    let (on, text) = world.switches_on(&[]);
    assert!(
        !on && !world.is_on() && text.contains("submodules"),
        "{text}"
    );
}

impl World {
    pub(crate) fn without_settings(&self, files: &[(&str, &str)]) {
        git(&self.person(), &["rm", "-rq", ".langspan"]);
        self.project(files);
        self.never_asked();
    }
}

#[test]
fn without_a_check_pieces_wait_until_the_person_says_which_one() {
    let mut world = World::new();
    let program = "#!/bin/sh\necho \"$*\" >> \"$HOME/npm-ran\"\ncase $1 in\nci) mkdir -p node_modules && echo installed > node_modules/.package-lock.json;;\ntest) [ -f node_modules/.package-lock.json ] && [ ! -f broken.txt ];;\nesac\n";
    world.script("bin/npm", program);
    world.first_on_path();
    world.without_settings(&[
        (".gitignore", "node_modules/\n"),
        ("package.json", r#"{"scripts":{"test":"node test.js"}}"#),
        ("package-lock.json", "{}"),
        ("Makefile", "all:\n\ntest: all\n\ttrue\n"),
    ]);
    world.on();
    let folder = world.folder("one");
    let land = || {
        let (landed, text) = world.line(&world.person(), &["land"]);
        assert!(landed, "{text}");
        text
    };
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    let said_first = world.commit(&folder, "a.txt", "a.txt");
    for part in [
        "Ask the person once",
        "`npm test`",
        "package.json",
        "`make test`",
        ".langspan/land.json",
    ] {
        assert!(said_first.contains(part), "{part}: {said_first}");
    }
    land();
    fs::write(folder.join("b.txt"), "x\n").unwrap();
    let said_again = world.commit(&folder, "b.txt", "b.txt");
    assert!(!said_again.contains("Ask the person"), "{said_again}");
    land();
    assert_eq!(world.on_main(), ["project", "base"]);
    assert!(!world.base.join("npm-ran").exists(), "a check nobody chose");

    let file = said_first
        .lines()
        .find(|line| line.starts_with('{'))
        .unwrap();
    fs::create_dir(folder.join(".langspan")).unwrap();
    fs::write(folder.join(".langspan/land.json"), file).unwrap();
    world.commit(&folder, ".langspan/land.json", "check");
    let asked = land();
    assert!(asked.contains("has not agreed yet"), "{asked}");
    assert!(!world.base.join("npm-ran").exists(), "nobody agreed");
    world.on();
    land();
    let ran = || {
        let ran = fs::read_to_string(world.base.join("npm-ran")).unwrap();
        fs::remove_file(world.base.join("npm-ran")).unwrap();
        ran
    };
    assert_eq!(
        world.on_main(),
        ["check", "b.txt", "a.txt", "project", "base"]
    );
    assert_eq!(ran(), "ci\ntest\n");
    world.piece(&folder, "c.txt");
    land();
    assert_eq!(ran(), "ci\ntest\n", "not what the person agreed to");
    world.piece(&folder, "broken.txt");
    assert!(land().contains("is taken out"));
    assert_eq!(ran(), "ci\ntest\n".repeat(3));
}

#[test]
fn the_first_check_judges_every_piece_that_waited_for_it() {
    let world = World::new();
    world.without_settings(&[]);
    let (on, text) = world.switches_on(&[]);
    assert!(on, "{text}");
    let text = text.replace('\\', "");
    for part in [".langspan/land.json", r#""onto":"main""#, r#""gate":["#] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let folder = world.folder("one");
    fs::write(folder.join("bad.txt"), "BROKEN\n").unwrap();
    world.commit(&folder, "bad.txt", "bad.txt");
    world.piece(&folder, "good.txt");
    let config = r#"{"version":1,"onto":"main","gate":["sh","check.sh"]}"#;
    fs::create_dir(folder.join(".langspan")).unwrap();
    fs::write(folder.join(".langspan/land.json"), config).unwrap();
    world.commit(&folder, ".langspan/land.json", "check");
    world.on();
    let (_, text) = world.line(&world.person(), &["land"]);
    assert!(text.contains("is taken out"), "{text}");
    assert_eq!(world.on_main(), ["check", "good.txt", "project", "base"]);
}

#[test]
fn a_signing_program_that_hangs_holds_nobody_up() {
    let world = World::new();
    world.key("");
    let program = world.base.join("sign");
    let hangs = "#!/bin/sh\necho $$ > \"$HOME/signs\"\nexec sleep 300\n";
    support::write_prewarmed_executable(&program, hangs);
    world.set(&[("gpg.ssh.program", program.to_str().unwrap())]);
    fs::write(world.base.join("state/landing-agreed"), "").unwrap();
    let mut on = world.command(support::langspan_executable(), &world.person());
    on.env("LANGSPAN_TEST_SIGN_LIMIT_MS", "2000");
    let (on, text) = support::terminal::answered(on.args(["line", "on"]), "");
    assert!(!on && !world.is_on(), "{text}");
    assert!(
        text.contains("could not sign one without asking you"),
        "{text}"
    );
    if let Ok(started) = fs::read_to_string(world.base.join("signs")) {
        support::process_gone(started.trim().parse().unwrap());
    }
}

#[test]
fn a_persons_push_hook_runs_also_when_it_calls_langspans() {
    let world = World::new();
    let _daemon = world.coordinator();
    let hooks = world.person().join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let ran = world.base.join("ran");
    let hook = format!(
        "#!/bin/sh\n'{}' git-hook run pre-push \"$@\" </dev/null\ntouch '{}'\n",
        support::langspan_executable().display(),
        ran.display()
    );
    let file = hooks.join("pre-push");
    support::write_executable(file, &hook);
    world.on();
    let agent = world.agent("0d0d0d0d-4444-4444-8444-000000000004");
    let folder = agent.sent_away();
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    agent.commits(&folder, "a.txt");
    world.lands("the piece to land", "a.txt");
    assert!(ran.exists(), "the person's hook did not run");
}
