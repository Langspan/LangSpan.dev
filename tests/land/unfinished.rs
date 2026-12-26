#![cfg(unix)]

use super::line_by_itself::LIMIT;
use super::own_folders::{World, said};
use crate::support;
use serde_json::json;
use std::fs;

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";
const THREE: &str = "aca00000-1111-4111-8111-000000000003";

#[test]
fn a_new_repository_at_the_same_path_leaves_the_old_draft_alone() {
    let world = World::new();
    world.on();
    let person = world.person();
    let old = world.agent(ONE).sent_away();
    fs::write(old.join("draft"), "only copy").unwrap();
    fs::write(world.notes(&old).join("langspan-ended"), "").unwrap();
    let dir = world.own_place().join("unfinished");
    fs::create_dir_all(&dir).unwrap();
    let note = json!({"session":format!("claude-code.{ONE}"),"folder":old,"task":"Draft"});
    let name = old.file_name().unwrap().to_str().unwrap();
    fs::write(dir.join(format!("folder-{name}")), note.to_string()).unwrap();

    let original = world.base.join("original");
    fs::rename(&person, &original).unwrap();
    support::git(&world.base, &["init", "-q", "-b", "main", "person"]);
    world.put(&[("check.sh", "new project")]);
    support::git(&person, &["add", "."]);
    support::git(&person, &["commit", "-qm", "replacement"]);
    let (ok, why) = said(world.command("git", &old).args(["log", "-1"]));
    assert!(!ok && why.contains("bad object HEAD"), "{why}");
    let next = world.agent(TWO);
    assert!(!next.told.contains("left unfinished work"), "{}", next.told);
    let write = json!({"file_path":old.join("draft"),"content":"changed"});
    let reply = next.event("PreToolUse", &old, "Write", &write);
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(world.notes(&old).join("langspan-ended").exists());
    let (off, text) = world.line(&person, &["off"]);
    assert!(off && !text.contains("Unfinished work"), "{text}");
    let new = world.agent(ONE).sent_away();
    assert_ne!(old, new);
    assert_eq!(
        support::git(&new, &["show", "HEAD:check.sh"]),
        "new project"
    );
    assert_eq!(fs::read_to_string(old.join("draft")).unwrap(), "only copy");

    fs::rename(&person, world.base.join("replacement")).unwrap();
    fs::rename(original, person).unwrap();
    assert!(world.agent(THREE).told.contains("left unfinished work"));
}

#[test]
fn refused_piece_passes_once_after_the_author_ends() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    let other = world.folder("other");
    world.holds_the_check();
    one.write(&folder.join("bad.txt"), "BROKEN\n").unwrap();
    one.commits(&folder, "bad.txt");
    support::wait_until("the check to run", LIMIT, || world.base.join("at").exists());
    one.event("SessionEnd", &world.person(), "", &json!({}));
    world.check_goes_on();
    support::wait_until("the refusal", LIMIT, || {
        world.lander_said().contains("is taken out")
    });
    let text = world.agent_that_starts(("claude-code", TWO), &other).told;
    for part in [
        "bad.txt",
        "error: broken",
        "langspan line back ",
        "Tell the person.",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!world.agent(THREE).told.contains("line back "));
    let id = text
        .split("line back ")
        .nth(1)
        .unwrap()
        .split('`')
        .next()
        .unwrap();
    let (ok, said) = world.line(&other, &["back", id]);
    assert!(ok, "{said}");
}

#[test]
fn a_refusal_passes_an_unknown_subagent_of_an_ended_session() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    world.holds_the_check();
    one.write(&folder.join("bad.txt"), "BROKEN\n").unwrap();
    one.commits(&folder, "bad.txt");
    support::wait_until("the check to run", LIMIT, || world.base.join("at").exists());
    let authors = world.own_place().join("authors");
    let notes = fs::read_to_string(&authors).unwrap();
    let unknown = notes.replace(&format!("{ONE}\""), &format!("{ONE}.never-seen\""));
    assert_ne!(notes, unknown);
    fs::write(&authors, unknown).unwrap();
    one.event("SessionEnd", &world.person(), "", &json!({}));
    world.check_goes_on();
    support::wait_until("the note for the next session", LIMIT, || {
        pending(&world) == 1
    });
    assert!(world.agent(TWO).told.contains("line back "));
}

#[test]
fn refused_piece_stays_with_a_live_author() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    let folder = one.sent_away();
    world.holds_the_check();
    one.write(&folder.join("bad.txt"), "BROKEN\n").unwrap();
    one.commits(&folder, "bad.txt");
    world.check_goes_on();
    one.hears(&folder, "error: broken");
    one.event("SessionEnd", &world.person(), "", &json!({}));
    assert!(!world.agent(TWO).told.contains("line back "));
}

fn pending(world: &World) -> usize {
    fs::read_dir(world.own_place().join("unfinished"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| !f.file_name().to_string_lossy().starts_with('.'))
        .filter(|f| f.metadata().is_ok_and(|m| m.len() > 0))
        .count()
}

#[test]
fn unfinished_draft_expires_on_commit_and_a_missing_folder_keeps_the_piece_id() {
    let world = World::new();
    let folder = world.folder("draft");
    let dir = world.own_place().join("unfinished");
    fs::create_dir_all(&dir).unwrap();
    let draft = json!({"session":"host.one","folder":folder,"task":"Draft"});
    fs::write(dir.join("folder-draft"), draft.to_string()).unwrap();
    fs::write(folder.join("draft.txt"), "done").unwrap();
    world.commit(&folder, "draft.txt", "done");
    let id = "abcdef0123".repeat(4);
    let piece = json!({"session":"host.one","folder":world.base.join("gone"),"task":"Subject\u{202e}here","piece":[id,"error: failed\u{001b}"]});
    fs::write(dir.join(format!("piece-{id}")), piece.to_string()).unwrap();
    let text = world.agent(ONE).told;
    assert!(
        text.contains("Subject here") && text.contains("error: failed"),
        "{text}"
    );
    assert!(text.contains("langspan line back abcdef0123"), "{text}");
    assert!(!text.contains("left unfinished work"), "{text}");
    assert_eq!(pending(&world), 0);
}

#[test]
fn unfinished_folder_passes_to_the_next_writer() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let one = world.agent(ONE);
    one.event_with(
        "UserPromptSubmit",
        &world.person(),
        ("", &json!({})),
        &json!({"prompt":"Finish the draft"}),
    );
    let folder = one.sent_away();
    let path = folder.to_str().unwrap();
    one.write(&folder.join("draft.txt"), "first\n").unwrap();
    let live = world.agent("aca00000-1111-4111-8111-000000000003");
    assert!(!live.told.contains("left unfinished work"));
    let empty = live.sent_away();
    live.event("SessionEnd", &world.person(), "", &json!({}));
    one.event("SessionEnd", &world.person(), "", &json!({}));
    support::wait_until("the keeper to note the draft", LIMIT, || {
        pending(&world) == 1 && !empty.exists()
    });
    let next = world.agent(TWO);
    for part in [
        "claude-code",
        "Finish the draft",
        path,
        "left unfinished work",
        "Tell the person.",
    ] {
        assert!(next.told.contains(part), "{}", next.told);
    }
    assert!(!next.told.contains(empty.to_str().unwrap()));
    assert!(!world.agent(TWO).told.contains("left unfinished work"));
    next.write(&folder.join("draft.txt"), "first\nsecond\n")
        .unwrap();
    assert_eq!(pending(&world), 0);
    let said = next.commits(&folder, "draft.txt");
    assert!(said.contains("is on the line."), "{said}");
    world.lands("the draft to land", "draft.txt");
    let third = world.agent("aca00000-1111-4111-8111-000000000004");
    assert!(
        !third.told.contains("left unfinished work"),
        "{}",
        third.told
    );
}

#[test]
fn unfinished_folders_do_not_add_git_calls_at_start() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let start = |id: &str| {
        let trace = world.base.join(id);
        let mut counted = world.command("git", &world.person());
        counted.env("GIT_TRACE2_EVENT", &trace).arg("version");
        assert!(said(&mut counted).0);
        let mut hook = world.command(support::langspan_executable(), &world.person());
        hook.args(["hook", "claude-code", "--budget-ms", "4000"])
            .env("GIT_TRACE2_EVENT", &trace);
        let event = json!({"session_id":id,"cwd":world.person(),"hook_event_name":"SessionStart","source":"startup"});
        let out = support::hook_output(&mut hook, &event);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(id), "{text}");
        let calls = fs::read_to_string(trace)
            .unwrap()
            .lines()
            .filter(|line| line.contains("\"event\":\"start\""))
            .count();
        (calls.checked_sub(1).unwrap(), text)
    };
    let (first, _) = start(ONE);
    let ids: Vec<_> = (0..5)
        .map(|n| format!("aba00000-1111-4111-8111-00000000000{n}"))
        .collect();
    let agents: Vec<_> = ids.iter().map(|id| world.agent(id)).collect();
    for agent in &agents {
        let folder = agent.sent_away();
        fs::write(folder.join("draft"), "draft").unwrap();
    }
    for agent in agents {
        agent.event("SessionEnd", &world.person(), "", &json!({}));
    }
    support::wait_until("five notes", LIMIT, || pending(&world) == 5);
    let (count, text) = start(TWO);
    assert_eq!(text.matches("left unfinished work").count(), 3, "{text}");
    assert!(text.contains("2 more"), "{text}");
    assert!(
        count <= 1 && first <= 1 && count <= first,
        "{count} {first:?}"
    );
}

#[test]
fn unfinished_folders_are_local_newest_first_and_bounded() {
    let world = World::new();
    world.on();
    let dir = world.own_place().join("unfinished");
    fs::create_dir_all(&dir).unwrap();
    for n in 1..=5 {
        let folder = world.folder(&format!("agent-{n}"));
        let note = json!({"session":format!("host.{n}"),"folder":folder,"task":format!("Task {n} {}", "界".repeat(100))});
        let path = dir.join(format!("folder-agent-{n}"));
        fs::write(&path, note.to_string()).unwrap();
        fs::File::open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(n))
            .unwrap();
    }
    let elsewhere = world.cloned("hub", "elsewhere");
    assert!(
        !world
            .agent_that_starts(("claude-code", ONE), &elsewhere)
            .told
            .contains("left unfinished work")
    );
    let text = world.agent(TWO).told;
    assert_eq!(text.matches("left unfinished work").count(), 3, "{text}");
    assert!(
        text.contains("2 more") && text.contains("Tell the person."),
        "{text}"
    );
    let mut last = 0;
    for n in [5, 4, 3] {
        let at = text.find(&format!("agent-{n}")).unwrap();
        assert!(at > last && text.contains(&format!("Task {n}")), "{text}");
        last = at;
    }
    assert!(text.split("Tell the person.").next().unwrap().len() + "Tell the person.".len() <= 600);
    assert_eq!(pending(&world), 2);
}

#[test]
fn unfinished_work_survives_failed_output_and_skips_its_own_author() {
    let world = World::new();
    let dir = world.own_place().join("unfinished");
    fs::create_dir_all(&dir).unwrap();
    let folder = world.folder("draft");
    let note = json!({"session":format!("claude-code.{ONE}"),"folder":folder,"task":"Draft"});
    fs::write(dir.join("folder-draft"), note.to_string()).unwrap();
    let start = json!({"session_id": TWO, "cwd":world.person(),"hook_event_name":"SessionStart","source":"startup"});
    let input = world.base.join("start.json");
    fs::write(&input, start.to_string()).unwrap();
    let output = world
        .command(support::langspan_executable(), &world.person())
        .args(["hook", "claude-code"])
        .stdin(fs::File::open(input).unwrap())
        .stdout(fs::File::open("/dev/null").unwrap())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("output_failed"));
    assert_eq!(pending(&world), 1);
    assert!(!world.agent(ONE).told.contains("left unfinished work"));
    assert!(world.agent(THREE).told.contains("left unfinished work"));
    assert_eq!(pending(&world), 0);
}
