use super::*;

fn two_sessions() -> Fixture {
    let f = Fixture::new();
    f.lifecycle(ALICE, "UserPromptSubmit", Some(TASK));
    f.lifecycle(BOB, "UserPromptSubmit", Some("Lead the release"));
    f
}

fn reads(f: &Fixture, session: &str, file: &str) {
    f.hook(json!({
        "session_id": session, "cwd": f.work(), "hook_event_name": "PostToolUse",
        "tool_name": "Read", "tool_use_id": format!("{session}-reads-{file}"),
        "tool_input": {"file_path": f.work().join(file)},
        "tool_response": {"type": "text"},
    }));
}

fn alice_tells(f: &Fixture, lead: &str) -> String {
    let handed = f.langspan(
        ALICE,
        "alice-hands-off",
        &format!("commit --mine -m work --handoff {} --json", id(lead)),
    );
    let report: Value =
        serde_json::from_slice(&handed.stdout).unwrap_or_else(|_| panic!("{}", said(&handed)));
    assert!(report["commit"].is_null(), "{report}");
    assert_eq!(
        report["handoff"],
        format!("Handed off to {}.", id(lead)),
        "{report}"
    );
    let events = f.cli(&["events", "--json"]);
    let events = String::from_utf8_lossy(&events.stdout);
    let start = events
        .find("Done; this commit took nothing")
        .unwrap_or_else(|| panic!("no handoff message: {events}"));
    let text = events[start..].split('"').next().unwrap();
    assert!(text.len() <= langspan_core::MESSAGE_BYTES, "{text}");
    text.to_owned()
}

fn assert_says(text: &str, why: &str) {
    let start = format!("Done; this commit took nothing: {why}. ");
    assert!(text.starts_with(&start), "{text}\nlacks\n{start}");
}

#[test]
fn a_handoff_says_when_nothing_was_changed() {
    let f = two_sessions();
    assert_eq!(
        alice_tells(&f, BOB),
        "Done; this commit took nothing: no file here has an uncommitted change. Nothing of mine is left uncommitted."
    );
}

#[test]
fn a_handoff_says_when_no_session_wrote_the_files_and_its_command_takes_them() {
    let f = two_sessions();
    fs::write(f.work().join("gen.json"), "{}\n").unwrap();
    assert_says(
        &alice_tells(&f, BOB),
        "no session is known to have written 1 file(s). `langspan commit --mine -m MESSAGE gen.json` takes them",
    );
    let taken = f.langspan(BOB, "bob-takes", "commit --mine -m work gen.json");
    assert!(taken.status.success(), "{}", said(&taken));
    assert_eq!(f.status(), "");
}

#[test]
fn a_handoff_says_when_the_files_are_another_sessions_and_its_command_takes_them() {
    let f = two_sessions();
    f.lifecycle(CAROL, "UserPromptSubmit", Some("Write the docs"));
    f.edit(CAROL, "carol-1", "a.txt", "alpha", "alpha, by Carol");
    f.edit(CAROL, "carol-2", "b.txt", "beta", "beta, by Carol");
    assert_says(
        &alice_tells(&f, BOB),
        &format!(
            "2 file(s) hold other sessions' changes. Once that session ends, `langspan adopt -- {}` takes over its lines in 2 of them",
            id(CAROL)
        ),
    );
    f.lifecycle(CAROL, "SessionEnd", None);
    let adopted = f.langspan(BOB, "bob-adopts", &format!("adopt -- {}", id(CAROL)));
    assert!(adopted.status.success(), "{}", said(&adopted));
}

#[test]
fn a_handoff_tells_the_lead_when_the_files_are_its_own() {
    let f = two_sessions();
    f.edit(BOB, "bob-1", "a.txt", "alpha", "alpha, by Bob");
    assert_says(
        &alice_tells(&f, BOB),
        "1 file(s) hold other sessions' changes. `langspan commit --mine -m MESSAGE` takes yours, in 1 of them",
    );
}

#[test]
fn a_handoff_says_when_changes_cannot_be_set_apart_and_its_command_takes_them() {
    let f = two_sessions();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    reads(&f, BOB, "a.txt");
    f.edit(BOB, "bob-1", "a.txt", "by Alice", "by Alice and Bob");
    let text = alice_tells(&f, BOB);
    assert_says(
        &text,
        "1 file(s) hold another session's changes that LangSpan could not set apart. Once no other session is working on these files, `langspan commit --shared -m MESSAGE a.txt` takes them whole",
    );
    assert!(
        text.contains("1 file(s) of mine left uncommitted"),
        "{text}"
    );
    let taken = f.langspan(BOB, "bob-takes", "commit --shared -m work a.txt");
    assert!(taken.status.success(), "{}", said(&taken));
    assert_eq!(f.status(), "");
}

#[test]
fn a_handoff_says_when_nobody_can_tell_whose_changes_they_are() {
    let f = two_sessions();
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    let mixed = "generated\nalpha, by Alice\n";
    fs::write(f.work().join("a.txt"), mixed).unwrap();
    assert_says(
        &alice_tells(&f, BOB),
        "LangSpan could not tell whose changes 1 file(s) hold. Once no other session is working on these files, `langspan commit --shared -m MESSAGE a.txt` takes them whole",
    );
    let taken = f.langspan(BOB, "bob-takes", "commit --shared -m work a.txt");
    assert!(taken.status.success(), "{}", said(&taken));
    assert_eq!(f.status(), "");
}

#[test]
fn a_handoff_waits_for_a_third_writer_on_the_same_line() {
    let f = two_sessions();
    f.lifecycle(CAROL, "UserPromptSubmit", Some("Write the docs"));
    f.edit(ALICE, "alice-1", "a.txt", "alpha", "alpha, by Alice");
    reads(&f, CAROL, "a.txt");
    f.edit(CAROL, "carol-1", "a.txt", "by Alice", "by Alice and Carol");
    assert_says(
        &alice_tells(&f, BOB),
        "1 file(s) hold another session's changes that LangSpan could not set apart. Once no other session is working on these files, `langspan commit --shared -m MESSAGE a.txt` takes them whole",
    );
}

#[test]
fn a_handoff_names_a_separate_writer_beside_an_unclear_hunk() {
    let f = two_sessions();
    f.lifecycle(CAROL, "UserPromptSubmit", Some("Write the docs"));
    f.edit(ALICE, "alice-1", "shared.txt", "line 2\n", "Alice\n");
    let path = f.work().join("shared.txt");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(path, text.replace("line 3\n", "by hand\n")).unwrap();
    reads(&f, CAROL, "shared.txt");
    f.edit(CAROL, "carol-1", "shared.txt", "line 18\n", "Carol\n");
    assert_says(
        &alice_tells(&f, BOB),
        &format!(
            "1 file(s) hold other sessions' changes. Once that session ends, `langspan adopt -- {}` takes over its lines in 1 of them",
            id(CAROL)
        ),
    );
}

#[test]
fn a_handoff_says_when_a_subagent_may_still_be_changing_the_files() {
    let f = two_sessions();
    f.edit_as(
        ALICE,
        Some("worker-1"),
        "sub-1",
        "b.txt",
        "beta",
        "beta, half done",
    );
    assert_says(
        &alice_tells(&f, BOB),
        "a subagent that may still run changed 1 file(s). Once it ends, this session can run `langspan commit --mine` again",
    );
}

#[test]
fn a_handoff_says_when_the_commit_was_held_whatever_else_was_left() {
    let f = two_sessions();
    f.edit(BOB, "bob-1", "a.txt", "alpha\n", "alpha\nadded by Bob\n");
    let bobs = f.langspan(BOB, "bob-2", "commit --mine -m 'Add a line'");
    assert!(bobs.status.success(), "{}", said(&bobs));
    reads(&f, ALICE, "a.txt");
    f.edit(ALICE, "alice-1", "a.txt", "added by Bob\n", "");
    for file in ["one.json", "two.json"] {
        fs::write(f.work().join(file), "{}\n").unwrap();
    }
    assert_says(
        &alice_tells(&f, BOB),
        "it was held once, as it removes lines another live session added to 1 file(s). If that is meant, this session can run the same `langspan commit --mine` again",
    );
    let again = f.langspan(ALICE, "alice-again", "commit --mine -m work");
    assert!(again.status.success(), "{}", said(&again));
}
