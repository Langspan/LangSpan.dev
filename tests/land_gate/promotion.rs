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
                && said.contains("`langspan ship BRANCH COMMIT... --pr`")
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
    let held: Vec<String> = (0..6)
        .map(|n| w.commit("Alice", &format!("held{n}.txt"), "held\n"))
        .collect();
    let state = w.base.join("state");
    let queue = state.join("land-queue");
    let journal = state.join("promote-follow/work");
    for dir in [&queue, &journal] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(journal.join("state.json"), r#"{"state":"holding"}"#).unwrap();
    let entry = queue.join("held.json");
    let row =
        |session: &str| json!({"session": session, "commits": held, "queued_ms": 1}).to_string();
    fs::write(&entry, row("s1")).unwrap();
    fs::write(queue.join("unknown.json"), row("gone")).unwrap();

    let next = w.commit("Alice", "next.txt", "next\n");
    let landed = w.land_cli(&["land", &next, "--alone"], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert_eq!(w.hub_file("next.txt").as_deref(), Some("next\n"));
    assert_eq!(w.hub_file("held0.txt"), None, "it is not landed unasked");
    assert_eq!(
        said.matches(&held.join(" ")).count(),
        2,
        "the log names the commits: {said}"
    );
    assert_eq!(fs::read_dir(&queue).unwrap().count(), 0);
    let brief = w
        .command(&["brief", "s1", "--request-id", "told"], &[])
        .output()
        .unwrap();
    let told = text(&brief);
    assert!(
        told.contains("Your held landing did not run") && told.contains(&held[5][..12]),
        "{told}"
    );
    let mut args = vec!["land"];
    args.extend(held.iter().map(String::as_str));
    let again = w.land_cli(&args, &[]);
    assert_eq!(again.status.code(), Some(0), "{}", text(&again));
    assert_eq!(w.hub_file("held5.txt").as_deref(), Some("held\n"));
}

fn hold(w: &World, name: &str, row: Value) -> PathBuf {
    let queue = w.base.join("state/land-queue");
    fs::create_dir_all(&queue).unwrap();
    let path = queue.join(name);
    fs::write(&path, row.to_string()).unwrap();
    path
}

fn register(w: &World, session: &str) {
    request(
        w,
        session,
        json!({"op": "session_register", "session_id": session, "workspace_id": "app"}),
    );
}

fn inbox(w: &World, session: &str) -> String {
    let brief = w
        .command(&["brief", session, "--request-id", "inbox"], &[])
        .output()
        .unwrap();
    text(&brief)
}

/// A supervised landing's log is read by nobody, so what it could not tell
/// stays until a person lands and sees it.
#[test]
fn a_held_landing_whose_session_cannot_be_told_stays_until_a_person_is_shown_it() {
    let w = World::new();
    let held = w.commit("Alice", "held.txt", "held\n");
    let entry = hold(
        &w,
        "gone.json",
        json!({"submitted_workspace": "app", "session": "gone", "commits": [held],
            "queued_ms": 1}),
    );
    let first = w.commit("Alice", "first.txt", "first\n");
    let receipt = submission::submit(&w, &first, &[]);
    assert_eq!(submission::terminal(&receipt)["result"], "landed");
    assert!(entry.exists(), "deleted with nobody told");
    let second = w.commit("Alice", "second.txt", "second\n");
    let landed = w.land_cli(&["land", &second, "--alone"], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(
        said.contains(&format!("langspan land {held}")) && said.contains("could not be told"),
        "{said}"
    );
    assert!(!entry.exists());
}

#[test]
fn landing_a_held_landing_again_never_tells_its_session_it_did_not_run() {
    for submitted in [false, true] {
        let w = World::new();
        register(&w, "s1");
        let held = w.commit("Alice", "held.txt", "held\n");
        let mut row = json!({"session": "s1", "commits": [held], "queued_ms": 1});
        if submitted {
            row["submitted_workspace"] = "app".into();
        }
        let entry = hold(&w, "held.json", row);
        if submitted {
            let receipt = submission::submit(&w, &held, &[]);
            assert!(!entry.exists(), "the submission took it over");
            assert_eq!(submission::terminal(&receipt)["result"], "landed");
        } else {
            let landed = w.land_cli(&["land", &held], &[]);
            assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
        }
        assert!(!entry.exists());
        assert_eq!(w.hub_file("held.txt").as_deref(), Some("held\n"));
        let told = inbox(&w, "s1");
        assert!(!told.contains("did not run"), "{told}");
    }
}

#[test]
fn a_submitted_landing_held_before_is_told_to_its_session_by_another_landing() {
    let w = World::new();
    register(&w, "s1");
    let held = w.commit("Alice", "held.txt", "held\n");
    let entry = hold(
        &w,
        "held.json",
        json!({"submitted_workspace": "app", "session": "s1", "commits": [held],
            "queued_ms": 1}),
    );
    let next = w.commit("Alice", "next.txt", "next\n");
    let receipt = submission::submit(&w, &next, &[]);
    assert_eq!(submission::terminal(&receipt)["result"], "landed");
    assert!(!entry.exists());
    let told = inbox(&w, "s1");
    assert!(told.contains("Your held landing did not run"), "{told}");
}

/// The checkout's own `land.json` still says `"promote": true` in both.
#[test]
fn a_submission_is_judged_by_what_would_land_and_not_by_the_checkout() {
    let off = PROMOTING.replace("true", "false");
    for already_landed in [true, false] {
        let w = World::new();
        publish(&w, PROMOTING);
        let fix = w.commit("Alice", ".langspan/land.json", &off);
        if already_landed {
            git(&w.work(), &["push", "-q", "origin", "trunk"]);
        }
        git(&w.work(), &["reset", "-q", "--hard", "HEAD~1"]);
        let wanted = if already_landed {
            w.commit("Alice", "mine.txt", "mine\n")
        } else {
            fix
        };
        let ended = submission::terminal(&submission::submit(&w, &wanted, &[]));
        assert_eq!(ended["result"], "landed", "{ended}");
        assert_eq!(w.hub_file(".langspan/land.json"), Some(off.clone()));
    }
}
