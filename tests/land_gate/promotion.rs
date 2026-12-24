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
fn a_landing_that_would_turn_promotion_on_is_refused() {
    let w = World::new();
    let base = publish(&w, &PROMOTING.replace("true", "false"));
    let on = w.commit("Alice", ".langspan/land.json", PROMOTING);
    for on_head in [true, false] {
        if !on_head {
            git(&w.work(), &["reset", "-q", "--hard", "HEAD~1"]);
        }
        for submit in [&[][..], &["--submit"]] {
            let refused = w.land_cli(&[&["land", &on], submit].concat(), &[]);
            let said = text(&refused);
            assert_eq!(refused.status.code(), Some(1), "{said}");
            assert!(
                said.contains("no longer promotes") && said.contains("nothing was landed"),
                "{said}"
            );
            assert_eq!(w.hub_trunk(), base, "nothing was pushed");
        }
    }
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

/// State an earlier version left: a failed promotion of the branch, which
/// stopped its line, and a follower's journal.
#[test]
fn a_stopped_line_from_before_does_not_block_a_landing() {
    let w = World::new();
    let red = w.hub_trunk();
    let tree = git(&w.work(), &["rev-parse", "HEAD^{tree}"]);
    let recorded = request(
        &w,
        "red",
        json!({"op": "record_check", "workspace_id": "app", "name": "promotion",
            "command": "langspan promote: every check GitHub reports on the head",
            "tree_oid": tree.trim(), "head_oid": red, "inputs": [red],
            "result": {"type": "failed", "exit_code": 1}, "duration_ms": 0}),
    );
    assert_ne!(recorded["outcome"]["type"], "error", "{recorded}");
    let journal = w.base.join("state/promote-follow/work");
    fs::create_dir_all(&journal).unwrap();
    fs::write(journal.join("state.json"), r#"{"state":"holding"}"#).unwrap();

    let next = w.commit("Alice", "next.txt", "next\n");
    let landed = w.land_cli(&["land", &next, "--alone"], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert_eq!(w.hub_file("next.txt").as_deref(), Some("next\n"));
}

/// Every landing, the MCP tool's too, takes this route.
#[test]
fn a_named_branch_that_would_turn_promotion_on_is_refused() {
    let w = World::new();
    let base = publish(&w, &PROMOTING.replace("true", "false"));
    git(&w.work(), &["checkout", "-q", "-b", "on"]);
    w.commit("Alice", ".langspan/land.json", PROMOTING);
    git(&w.work(), &["checkout", "-q", "trunk"]);
    let land = [
        "land",
        "app",
        "--onto",
        "trunk",
        "on",
        "--name",
        "ok",
        "--apply",
        "--check-again",
        "--",
        "true",
    ];
    let refused = w.command(&land, &[]).output().unwrap();
    let said = text(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(said.contains("no longer promotes"), "{said}");
    assert_eq!(w.hub_trunk(), base, "nothing was pushed");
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
