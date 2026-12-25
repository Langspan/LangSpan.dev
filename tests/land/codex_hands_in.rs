#![cfg(unix)]

use super::own_folders::World;
use crate::support::{self, git};
use serde_json::json;
use std::fs;

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const HAND_IN: &str = "`langspan land HEAD`";

impl World {
    fn codex_is_told(&self) -> String {
        let person = self.person();
        let mut hook = self.command(support::langspan_executable(), &person);
        hook.args(["hook", "codex", "--budget-ms", "4000"]);
        let trace = self.base.join("codex-start");
        hook.env("GIT_TRACE2_EVENT", &trace);
        let start = json!({
            "session_id": ONE, "transcript_path": null, "cwd": person,
            "hook_event_name": "SessionStart", "model": "example-model",
            "permission_mode": "default", "source": "startup",
        });
        let output = support::hook_output(&mut hook, &start);
        let trace = fs::read_to_string(trace).unwrap();
        assert!(!trace.contains("ls-remote"), "asked the remote: {trace}");
        let start: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        let told = start["hookSpecificOutput"]["additionalContext"].as_str();
        told.unwrap_or_default().to_owned()
    }
}

#[test]
fn a_codex_session_hears_how_to_hand_in_its_work_only_where_it_would_land() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.on();
    let told = world.codex_is_told();
    assert!(told.contains(HAND_IN), "{told}");
    let agent = world.agent(ONE);
    assert!(!agent.told.contains(HAND_IN), "{}", agent.told);

    assert!(world.line(&world.person(), &["off"]).0);
    let told = world.codex_is_told();
    assert!(!told.contains(HAND_IN), "off: {told}");
    world.on();
    world.never_asked();
    let told = world.codex_is_told();
    assert!(told.contains(HAND_IN), "not agreed: {told}");
    assert!(told.contains("what to ask the person"), "{told}");
    fs::write(world.own_place().join("declined"), "").unwrap();
    let told = world.codex_is_told();
    assert!(!told.contains(HAND_IN), "declined: {told}");
    fs::remove_file(world.own_place().join("declined")).unwrap();
    fs::remove_file(world.base.join("state/landing-agreed")).unwrap();
    let told = world.codex_is_told();
    assert!(!told.contains(HAND_IN), "never set up: {told}");

    fs::write(world.base.join("state/landing-agreed"), "").unwrap();
    git(&world.person(), &["rm", "-q", ".langspan/land.json"]);
    git(&world.person(), &["commit", "-qm", "no check"]);
    let told = world.codex_is_told();
    assert!(told.contains("what to ask the person"), "no check: {told}");
    git(&world.person(), &["remote", "remove", "origin"]);
    let told = world.codex_is_told();
    assert!(!told.contains(HAND_IN), "no remote: {told}");
}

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
