#![cfg(unix)]

use super::own_folders::World;
use crate::support::git;
use std::fs;

#[test]
fn head_is_handed_in_once_however_often_it_is_said() {
    let world = World::new();
    world.on();
    world.during("echo run >> \"$HOME/runs\"\n");
    world.made("one.txt", "1\n");
    for time in 1..=2 {
        let (landed, said) = world.land(&["HEAD"]);
        assert!(landed && said.contains("is on main"), "{time}: {said}");
    }
    assert_eq!(world.on_main(), ["one.txt", "base"]);
    let runs = fs::read_to_string(world.base.join("runs")).unwrap();
    assert_eq!(runs.lines().count(), 1, "checked again: {runs}");
}

#[test]
fn head_is_the_commit_it_was_when_the_command_was_given() {
    let world = World::new();
    let one = world.made("one.txt", "1\n");
    let other = world.another_landing();
    let landing = world.lands_after_the_other("HEAD");
    let two = world.made("two.txt", "2\n");
    assert_ne!(git(&world.person(), &["rev-parse", "HEAD"]).trim(), one);
    drop(other);
    let (landed, said) = landing.ends();
    assert!(landed, "{said}");
    assert_eq!(world.on_main(), ["one.txt", "base"], "{two}: {said}");
}
