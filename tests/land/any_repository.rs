#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT},
    own_folders::{World, said},
    support::{self, git},
};
use std::{fs, path::PathBuf};

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";

impl World {
    fn put(&self, files: &[(&str, &str)]) {
        for (file, text) in files {
            let file = self.person().join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
    }

    fn project(&self, files: &[(&str, &str)]) {
        self.put(files);
        let person = self.person();
        git(&person, &["add", "."]);
        git(&person, &["commit", "-q", "--no-verify", "-m", "project"]);
        git(&person, &["push", "-q", "origin", "main"]);
    }

    fn set(&self, settings: &[(&str, &str)]) {
        for (name, value) in settings {
            git(&self.person(), &["config", name, value]);
        }
    }

    fn key(&self, passphrase: &str) -> String {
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
        let person = self.person();
        git(&person, &["fetch", "-q", "origin"]);
        let ask = ["-c", "log.showSignature=false", "log", "--format=%s:%G?"];
        git(&person, &[ask.as_slice(), &["origin/main"]].concat())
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
    let (on, text) = world.line(&world.person(), &["on"]);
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
    let (on, text) = world.line(&world.person(), &["on"]);
    assert!(!on && !world.is_on(), "{text}");
    assert!(
        text.contains("commit.gpgsign") && text.contains("line on unsigned"),
        "{text}"
    );
    assert!(!text.contains("passphrase for"), "it asked: {text}");

    let (on, text) = world.line(&world.person(), &["on", "unsigned"]);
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
    let (on, text) = world.line(&world.person(), &["on"]);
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
    world.set(&[
        ("gpg.program", program.to_str().unwrap()),
        ("commit.gpgsign", "true"),
    ]);
    let (on, text) = world.line(&world.person(), &["on"]);
    assert!(!on && text.contains("no pinentry"), "{text}");
    let asked = fs::read_to_string(world.base.join("asked")).unwrap();
    assert!(
        asked.contains("--batch") && asked.contains("--pinentry-mode error"),
        "{asked}"
    );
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
        said.contains(plain) && said.contains("Tell the person"),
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
    world.during("echo error: broken; exit 1\n");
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
    fs::remove_file(world.base.join("during")).unwrap();
    world.lands("both pieces to land", "b.txt");
    fs::write(folder.join("c.txt"), "c\n").unwrap();
    let said = agent.commits(&folder, "c.txt");
    assert!(!said.contains("nothing lands now"), "{said}");
}

const NO_TWO: &str = "#!/bin/sh\ngit diff --cached | grep -q '^+two' && { echo 'project check: no two' >&2; exit 1; }\nexit 0\n";

impl World {
    fn script(&self, file: &str, text: &str) -> PathBuf {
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
