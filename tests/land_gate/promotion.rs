//! Promotion was removed: what a repository or a state directory that used
//! it sees now.

use super::*;
use serde_json::{Value, json};

const PROMOTING: &str =
    r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"], "promote": true}"#;

fn publish(w: &World, config: &str) -> String {
    let set = w.commit("Policy", ".langspan/land.json", config);
    git(&w.work(), &["push", "-q", "origin", "trunk"]);
    set
}

fn request(w: &World, id: &str, command: Value) -> Value {
    let body = json!({"version": langspan::protocol::PROTOCOL_VERSION,
        "request_id": id, "command": command});
    let output = w
        .command(&["request", &body.to_string(), "--json"], &[])
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{}", text(&output)))
}

#[test]
fn promote_true_refuses_until_a_commit_sets_it_to_false() {
    let w = World::new();
    let base = publish(&w, PROMOTING);
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    for submit in [&[][..], &["--submit"]] {
        let refused = w.land_cli(&[&["land", &mine], submit].concat(), &[]);
        let said = text(&refused);
        assert_eq!(refused.status.code(), Some(1), "{said}");
        assert!(
            said.contains(r#"sets "promote": true, but LangSpan no longer promotes"#)
                && said.contains(r#"set "promote" to false"#)
                && said.contains("nothing was landed"),
            "{said}"
        );
        assert_eq!(w.hub_trunk(), base, "nothing was pushed");
    }
    let fix = w.commit(
        "Alice",
        ".langspan/land.json",
        &PROMOTING.replace("true", "false"),
    );
    let landed = w.land_cli(&["land", &mine, &fix], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
}

#[test]
fn promote_false_and_the_keys_only_promotion_read_land_without_a_word() {
    let w = World::new();
    publish(
        &w,
        r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"], "promote": false, "snapshot": true, "commit_override": true, "max_batch": 5, "repair_checks": {"Linux": ["true"]}}"#,
    );
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let landed = w.land_cli(&["land", &mine], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(!said.contains("does not read"), "{said}");
    assert!(!said.to_lowercase().contains("promot"), "{said}");
}

#[test]
fn the_removed_promote_command_says_so_with_any_of_its_options() {
    let w = World::new();
    for flags in [
        &[][..],
        &["--merge"],
        &["--dry-run"],
        &["--follow", "--root", "."],
    ] {
        let output = w
            .command(&[&["promote"], flags].concat(), &[])
            .output()
            .unwrap();
        let said = text(&output);
        assert_eq!(output.status.code(), Some(1), "{said}");
        assert!(
            said.contains("promote was removed") && said.contains("`langspan land`"),
            "{said}"
        );
    }
}

/// State an earlier version left: a failed promotion of the branch, which
/// stopped its line; a landing queued behind it; and a follower's journal.
#[test]
fn a_stopped_line_and_a_held_landing_from_before_do_not_block_a_landing() {
    let w = World::new();
    let red = w.hub_trunk();
    let tree = git(&w.work(), &["rev-parse", "HEAD^{tree}"]);
    request(
        &w,
        "s1",
        json!({"op": "session_register", "session_id": "s1", "workspace_id": "app"}),
    );
    let recorded = request(
        &w,
        "red",
        json!({"op": "record_check", "workspace_id": "app", "name": "promotion",
            "command": "langspan promote: every check GitHub reports on the head",
            "tree_oid": tree.trim(), "head_oid": red, "inputs": [red],
            "result": {"type": "failed", "exit_code": 1}, "duration_ms": 0}),
    );
    assert_ne!(recorded["outcome"]["type"], "error", "{recorded}");
    let held = w.commit("Alice", "held.txt", "held\n");
    let state = w.base.join("state");
    let queue = state.join("land-queue");
    let journal = state.join("promote-follow/work");
    for dir in [&queue, &journal] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(journal.join("state.json"), r#"{"state":"holding"}"#).unwrap();
    let entry = queue.join("held.json");
    let row =
        |session: &str| json!({"session": session, "commits": [held], "queued_ms": 1}).to_string();
    fs::write(&entry, row("s1")).unwrap();
    fs::write(queue.join("unknown.json"), row("gone")).unwrap();

    let next = w.commit("Alice", "next.txt", "next\n");
    let landed = w.land_cli(&["land", &next, "--alone"], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert_eq!(w.hub_file("next.txt").as_deref(), Some("next\n"));
    assert_eq!(w.hub_file("held.txt"), None, "it is not landed unasked");
    assert!(said.contains(&held), "the log names the commits: {said}");
    assert_eq!(fs::read_dir(&queue).unwrap().count(), 0);
    let brief = w
        .command(&["brief", "s1", "--request-id", "told"], &[])
        .output()
        .unwrap();
    let told = text(&brief);
    assert!(
        told.contains("Your held landing of 1 commit(s) did not run"),
        "{told}"
    );
    let again = w.land_cli(&["land", &held], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", text(&again));
    assert_eq!(w.hub_file("held.txt").as_deref(), Some("held\n"));
}
