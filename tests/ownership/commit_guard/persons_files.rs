use super::*;

const LEFT: [&str; 3] = ["a.txt", "b.txt", "notes.txt"];

fn looks_first(f: &Fixture, session: &str) {
    f.claude_reads(session, &f.call_id(), "shared.txt");
    support::wait_until("the first look", Duration::from_secs(60), || {
        let kept = fs::read_dir(f.state_dir().join("baseline")).unwrap();
        let kept: Vec<_> = kept.map(|one| one.unwrap().path()).collect();
        !kept.is_empty() && kept.iter().all(|one| one.extension().is_none())
    });
}

fn the_person_left_files() -> Fixture {
    let f = Fixture::new();
    fs::write(f.work().join("a.txt"), "alpha, by the person\n").unwrap();
    fs::write(f.work().join("notes.txt"), "not saved in Git\n").unwrap();
    fs::remove_file(f.work().join("b.txt")).unwrap();
    looks_first(&f, ALICE);
    f.shared(ALICE, "line 2\n", "line 2, by Alice\n");
    f
}

fn is_held(run: &HookRun, named: &[&str]) {
    assert_eq!(run.coverage, "denied_commit", "{run:?}");
    has(&run.reason(), named);
    assert!(!run.reason().contains("shared.txt"), "{run:?}");
}

fn goes_through((run, ran): (HookRun, Option<Output>)) {
    assert!(!run.coverage.starts_with("denied"), "{run:?}");
    let ran = ran.unwrap();
    assert!(ran.status.success(), "{}", said(&ran));
}

#[test]
fn a_commit_that_takes_the_persons_files_is_held_once_and_names_them() {
    for (command, named) in [
        ("git commit -am x", &LEFT[..2]),
        ("git add -A && git commit -m x", &LEFT),
        ("git commit -m x -- a.txt shared.txt", &LEFT[..1]),
    ] {
        let f = the_person_left_files();
        let before = f.status();
        let (held, ran) = f.bash_call(ALICE, "one", command);
        is_held(&held, named);
        assert!(ran.is_none());
        assert_eq!((f.status(), f.subjects()), (before, "start\n".into()));

        goes_through(f.bash_call(ALICE, "two", command));
        assert_eq!(f.subjects(), "x\nstart\n");
        assert!(f.head_files().contains("a.txt"));
    }
}

#[test]
fn files_held_when_they_were_staged_are_not_held_again_by_the_commit() {
    let f = the_person_left_files();
    is_held(&f.bash_call(ALICE, "one", "git add -A").0, &LEFT);
    goes_through(f.bash_call(ALICE, "two", "git add -A"));
    goes_through(f.bash_call(ALICE, "three", "git commit -m x"));
    assert_eq!(f.status(), "");
}

#[test]
fn a_file_the_person_goes_on_with_is_still_held_but_not_after_another_agent_wrote_it() {
    let f = the_person_left_files();
    fs::write(f.work().join("a.txt"), "alpha, and more\n").unwrap();
    f.claude_writes(BOB, "bob-1", "notes.txt", "by Bob\n");
    f.end(BOB);
    let held = f.bash_call(ALICE, "one", "git add -A").0;
    is_held(&held, &LEFT[..2]);
    assert!(!held.reason().contains("notes.txt"), "{held:?}");
}

#[test]
fn a_commit_that_is_the_sessions_very_first_command_is_held_too() {
    let f = Fixture::new();
    fs::write(f.work().join("a.txt"), "alpha, by the person\n").unwrap();
    is_held(&f.bash_call(ALICE, "one", "git commit -am x").0, &["a.txt"]);
    goes_through(f.bash_call(ALICE, "two", "git commit -am x"));
}

#[test]
fn files_the_person_staged_are_held_from_a_plain_commit() {
    let f = the_person_left_files();
    git(&f.work(), &["add", "a.txt"]);
    let command = "git add shared.txt && git commit -m x";
    is_held(&f.bash_call(ALICE, "one", command).0, &["a.txt"]);
}

#[test]
fn many_files_of_the_persons_are_counted_after_the_first_few() {
    let f = Fixture::new();
    for n in 1..=9 {
        fs::write(f.work().join(format!("{n}.txt")), "theirs\n").unwrap();
    }
    looks_first(&f, ALICE);
    let held = f.bash_call(ALICE, "one", "git add -A").0;
    is_held(&held, &["1.txt", "5.txt", "and 4 more"]);
    assert!(!held.reason().contains("6.txt"), "{held:?}");
}

#[test]
fn an_agents_own_file_is_not_held_nor_what_another_agent_left_nor_a_later_change() {
    let f = Fixture::new();
    f.claude_edits(BOB, "bob-1", "b.txt", "beta", "beta, by Bob");
    f.end(BOB);
    fs::write(f.work().join("a.txt"), "alpha, by the person\n").unwrap();
    looks_first(&f, ALICE);
    f.claude_reads(ALICE, "alice-0", "a.txt");
    f.claude_edits(ALICE, "alice-1", "a.txt", "alpha", "ALPHA");
    fs::write(f.work().join("later.txt"), "later\n").unwrap();
    goes_through(f.bash_call(ALICE, "one", "git add -A && git commit -m x"));
}

#[test]
fn after_a_hold_for_another_agents_lines_the_persons_files_are_still_named() {
    let f = the_person_left_files();
    f.claude_writes(BOB, "bob-1", "bob.txt", "by Bob\n");
    let command = "git add -A && git commit -m x";
    is_held(&f.bash_call(ALICE, "one", command).0, &["bob.txt"]);
    is_held(&f.bash_call(ALICE, "two", command).0, &LEFT);
    goes_through(f.bash_call(ALICE, "three", command));
}

fn bobs_file_is_changed_after(seconds: u64) -> Fixture {
    let f = Fixture::new();
    f.claude_edits(BOB, "bob-1", "a.txt", "alpha", "alpha,  by Bob");
    let moved = rewrite_json(
        &f.state_dir().join("journal"),
        &|entry| entry["path"] == "a.txt",
        &|entry| entry["at_ms"] = (entry["at_ms"].as_u64().unwrap() - seconds * 1000).into(),
    );
    assert!(moved > 0);
    fs::write(f.work().join("a.txt"), "alpha, by Bob\n").unwrap();
    f.end(BOB);
    looks_first(&f, ALICE);
    f
}

#[test]
fn a_file_a_formatter_rewrote_after_an_agents_edit_is_not_the_persons() {
    let f = bobs_file_is_changed_after(0);
    goes_through(f.bash_call(ALICE, "one", "git commit -am x"));
}

#[test]
fn a_file_changed_long_after_an_agents_edit_is_the_persons_unless_the_work_was_taken_over() {
    let f = bobs_file_is_changed_after(60);
    is_held(&f.bash_call(ALICE, "one", "git commit -am x").0, &["a.txt"]);

    let f = bobs_file_is_changed_after(60);
    let adopt = f.command(&format!("adopt -- claude-code.{BOB}"));
    goes_through(f.bash_call(ALICE, "adopt", &adopt));
    goes_through(f.bash_call(ALICE, "one", "git commit -am x"));
}

#[test]
fn a_commit_in_a_checkout_inside_this_one_is_not_compared_with_this_ones_files() {
    let f = the_person_left_files();
    f.claude_writes(BOB, "bob-1", "shared.txt", "by Bob\n");
    git(
        &f.work(),
        &["worktree", "add", "--quiet", "-b", "w", "trees/w"],
    );
    for file in ["a.txt", "shared.txt"] {
        fs::write(f.work().join("trees/w").join(file), "in the inner one\n").unwrap();
    }
    goes_through(f.bash_call(ALICE, "one", "cd trees/w && git commit -am x"));
}

#[test]
fn nothing_is_held_in_an_agents_own_folder() {
    let f = the_person_left_files();
    let note = f.work().join(".git/langspan-session");
    fs::write(note, format!("claude-code.{ALICE}")).unwrap();
    goes_through(f.bash_call(ALICE, "one", "git commit -am x"));
}

#[test]
fn commit_mine_takes_a_file_of_the_persons_only_when_it_is_named_a_second_time() {
    let f = the_person_left_files();
    let command = f.command("commit --mine -m x a.txt shared.txt");
    let held = f.bash_call(ALICE, "one", &command).1.unwrap();
    assert!(!held.status.success(), "{}", said(&held));
    has(&said(&held), &["a.txt", "run the same command again"]);
    assert_eq!(f.subjects(), "start\n");
    goes_through(f.bash_call(ALICE, "two", &command));
    assert_eq!(f.subjects(), "x\nstart\n");
}

#[test]
fn a_codex_commit_of_the_persons_file_is_held_once() {
    let f = Fixture::new();
    fs::write(f.work().join("a.txt"), "alpha, by the person\n").unwrap();
    f.codex_patch("codex-1", "line 18", "line 18, by Codex");
    let bash = |call: &str| {
        let event = json!({
            "session_id": CODEX, "turn_id": "turn-1", "transcript_path": null,
            "cwd": f.work(), "hook_event_name": "PreToolUse",
            "model": "example-model", "permission_mode": "default",
            "tool_name": "Bash", "tool_use_id": call,
            "tool_input": {"command": "git commit -am x"},
        });
        f.hook("codex", &event)
    };
    is_held(&bash("codex-2"), &["a.txt"]);
    assert!(!bash("codex-3").coverage.starts_with("denied"));
}
