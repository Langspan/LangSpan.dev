#![cfg(unix)]

use crate::{
    line_by_itself::Agent,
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
