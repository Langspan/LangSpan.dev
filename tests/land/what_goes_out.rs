#![cfg(unix)]

use crate::{own_folders::World, support, support::git};
use std::fs;

impl World {
    fn in_hub(&self, args: &[&str]) -> String {
        git(&self.base.join("hub"), args)
    }
}

#[test]
fn a_push_sends_nothing_that_the_yes_does_not_name() {
    let world = World::new();
    let person = world.person();
    git(&world.base, &["init", "-q", "--bare", "-b", "main", "lib"]);
    git(&world.base, &["clone", "-q", "lib", "made"]);
    let made = world.base.join("made");
    fs::write(made.join("lib.txt"), "x\n").unwrap();
    world.commit(&made, "lib.txt", "first");
    git(&made, &["push", "-q", "origin", "HEAD:main"]);
    let file = ["-c", "protocol.file.allow=always"];
    let add = ["submodule", "--quiet", "add", "../lib", "lib"];
    git(&person, &[&file[..], &add].concat());
    let lib = person.join("lib");
    fs::write(lib.join("lib.txt"), "unfinished\n").unwrap();
    world.commit(&lib, "lib.txt", "unfinished");
    world.commit(&person, "lib", "moves lib");
    git(&person, &["tag", "-a", "v1", "-m", "not yet", "HEAD^"]);
    let options = "#!/bin/sh\necho \"$GIT_PUSH_OPTION_COUNT\" > options\n";
    support::write_executable(world.base.join("hub/hooks/pre-receive"), options);
    world.in_hub(&["config", "receive.advertisePushOptions", "true"]);
    for (name, value) in [
        ("push.followTags", "true"),
        ("push.recurseSubmodules", "on-demand"),
        ("push.pushOption", "ci.skip"),
    ] {
        git(&person, &["config", name, value]);
    }
    let (done, said) = world.land(&["HEAD"]);
    assert!(done, "{said}");
    assert_eq!(world.on_main(), ["moves lib", "base"]);
    assert_eq!(
        world
            .in_hub(&["for-each-ref", "--format=%(refname)"])
            .trim(),
        "refs/heads/main"
    );
    let lib = git(&world.base.join("lib"), &["log", "--format=%s", "main"]);
    assert_eq!(lib.trim(), "first");
    let options = fs::read_to_string(world.base.join("hub/options")).unwrap();
    assert!(["", "0"].contains(&options.trim()), "{options}");
}

#[test]
fn a_commit_taken_off_main_during_the_check_does_not_come_back() {
    let world = World::new();
    let person = world.person();
    world.made("secret.txt", "x\n");
    git(&person, &["push", "-q", "origin", "main"]);
    let mine = world.made("mine.txt", "x\n");
    world.during("rm \"$HOME/during\"; git -C \"$HOME/hub\" update-ref refs/heads/main main^\n");
    let (done, said) = world.land(&[&mine]);
    assert!(done && said.contains("moved during the check"), "{said}");
    assert_eq!(world.on_main(), ["mine.txt", "base"]);
}

#[test]
fn a_main_deleted_during_the_check_is_not_made_again() {
    let world = World::new();
    let mine = world.made("mine.txt", "x\n");
    world.during("git -C \"$HOME/hub\" update-ref -d refs/heads/main\n");
    let (done, said) = world.land(&[&mine]);
    assert!(!done, "{said}");
    assert_eq!(world.in_hub(&["for-each-ref"]), "");
}

#[test]
fn a_fetch_that_meets_a_landing_tries_again() {
    let world = World::new();
    let person = world.person();
    let base = git(&person, &["rev-parse", "HEAD"]);
    world.made("new.txt", "x\n");
    git(&person, &["push", "-q", "origin", "main"]);
    let seen = "refs/langspan/land/origin/main";
    git(&person, &["update-ref", seen, "HEAD"]);
    let meets = format!(
        "#!/bin/sh\ngit-upload-pack \"$@\"; end=$?\n[ -e \"$HOME/met\" ] || git -C \"$HOME/person\" update-ref {seen} {}\ntouch \"$HOME/met\"; exit $end\n",
        base.trim()
    );
    let program = world.base.join("meets");
    support::write_executable(&program, meets);
    let clone = world.base.join("other");
    git(&world.base, &["clone", "-q", "hub", "other"]);
    fs::write(clone.join("theirs.txt"), "x\n").unwrap();
    world.commit(&clone, "theirs.txt", "theirs");
    git(&clone, &["push", "-q", "origin", "main"]);
    let program = program.to_str().unwrap();
    git(&person, &["config", "remote.origin.uploadpack", program]);
    let (done, said) = world.land(&[&world.made("mine.txt", "x\n")]);
    assert!(world.base.join("met").exists());
    assert!(done, "{said}");
    assert_eq!(world.on_main(), ["mine.txt", "theirs", "new.txt", "base"]);
}

#[test]
fn a_piece_that_passes_the_second_time_follows_the_one_before_it() {
    let world = World::new();
    world.on();
    world
        .during("[ ! -e b.txt ] || [ -e \"$HOME/again\" ] || { touch \"$HOME/again\"; exit 1; }\n");
    let folder = world.folder("one");
    world.piece(&folder, "a.txt");
    world.piece(&folder, "b.txt");
    let (done, said) = world.line(&world.person(), &["land"]);
    assert!(done && !said.contains("moved during"), "{said}");
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
}

fn a_check_leaves_a_link_to(place: &str) {
    let world = World::new();
    world.on();
    world.during(&format!(
        "[ -p \"$HOME/pipe\" ] || mkfifo \"$HOME/pipe\"; ln -s {place} left\n"
    ));
    let folder = world.folder("one");
    for file in ["a.txt", "b.txt"] {
        world.piece(&folder, file);
        let (done, said) = world.line(&world.person(), &["land"]);
        assert!(done && said.contains("does not hold: \"left\""), "{said}");
    }
    assert_eq!(world.on_main(), ["b.txt", "a.txt", "base"]);
}

#[test]
fn a_link_to_a_pipe_that_a_check_leaves_is_not_followed() {
    a_check_leaves_a_link_to("\"$HOME/pipe\"");
}

#[test]
fn a_link_to_a_file_without_end_that_a_check_leaves_is_not_followed() {
    a_check_leaves_a_link_to("/dev/zero");
}
