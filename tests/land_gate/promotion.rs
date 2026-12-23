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

fn hold(w: &World, name: &str, session: &str, commits: &[&str]) -> PathBuf {
    let queue = w.base.join("state/land-queue");
    fs::create_dir_all(&queue).unwrap();
    let path = queue.join(format!("{name}.json"));
    let row = json!({"session": session, "commits": commits, "queued_ms": 1});
    fs::write(&path, row.to_string()).unwrap();
    path
}

/// What a command a person types prints, once it succeeded.
fn by_hand(w: &World, args: &[&str]) -> String {
    let output = w.command(args, &[]).output().unwrap();
    let said = text(&output);
    assert_eq!(output.status.code(), Some(0), "{said}");
    said
}

const QUEUE: [&str; 4] = ["land-queue", "app", "--onto", "trunk"];

#[test]
fn a_held_landing_stays_until_a_person_clears_it() {
    let w = World::new();
    let without = by_hand(&w, &[&QUEUE[..], &["--json"]].concat());
    assert!(!without.contains(r#""held":"#), "{without}");
    let other = w.base.join("other");
    git(&w.base, &["clone", "-q", "hub.git", "other"]);
    by_hand(
        &w,
        &[
            "workspace",
            "add",
            "other",
            other.to_str().unwrap(),
            "--request-id",
            "add",
        ],
    );
    for (id, body) in [
        (
            "start",
            json!({"op": "session_register", "session_id": "ended", "workspace_id": "app"}),
        ),
        ("end", json!({"op": "session_end", "session_id": "ended"})),
    ] {
        let answer = request(&w, id, body);
        assert_ne!(answer["outcome"]["type"], "error", "{answer}");
    }
    let many: Vec<String> = (0..8)
        .map(|n| w.commit("Alice", &format!("many{n}.txt"), "held\n"))
        .collect();
    let short = w.commit("Alice", "short.txt", "held\n");
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let ended = hold(&w, "ended", "ended", &many);
    let unknown = hold(&w, "unknown", "gone", &[&short]);
    let typed = hold(&w, "typed", "gone", &["HEAD"]);
    fs::write(typed.with_file_name("broken.json"), "{").unwrap();

    let first = w.commit("Alice", "first.txt", "first\n");
    let receipt = submission::submit(&w, &first, &[]);
    assert_eq!(submission::terminal(&receipt)["result"], "landed");
    let second = w.commit("Alice", "second.txt", "second\n");
    let agent = w.land_cli(&["land", &second, "--alone"], &[]);
    assert_eq!(agent.status.code(), Some(0), "{}", text(&agent));
    assert!(!text(&agent).contains("held landing"), "{}", text(&agent));

    let third = w.commit("Alice", "third.txt", "third\n");
    let said = by_hand(&w, &["land", &third, "--alone"]);
    assert!(said.contains("left 4 held landing(s)"), "{said}");
    let doctor = w.command(&["doctor"], &[]).output().unwrap();
    assert!(text(&doctor).contains("left 4 held landing(s)"));
    let said = by_hand(&w, &[&["land"], &many[..], &["--alone"]].concat());
    assert!(said.contains("left 4 held landing(s)"), "{said}");
    let listed = by_hand(&w, &QUEUE);
    let clear = "langspan land-cancel app --onto trunk --request-id";
    for line in [
        &format!(
            "(session ended). Land it with: langspan land {}   Then clear it with: {clear} ended\n",
            many.join(" ")
        ),
        &format!(
            "(session gone). Land it with: langspan land {short}   Then clear it with: {clear} unknown\n"
        ),
        "langspan land HEAD ",
        "check with `git show`",
        "broken.json can't be read",
    ] {
        assert!(listed.contains(line), "{line}: {listed}");
    }
    let damaged = listed.lines().find(|line| line.contains("broken.json"));
    assert!(!damaged.unwrap().contains("langspan land "), "{listed}");
    let json = by_hand(&w, &[&QUEUE[..], &["--json"]].concat());
    let json: Value = serde_json::from_str(json.trim()).unwrap();
    assert_eq!(json["held"].as_array().unwrap().len(), 4, "{json}");

    let cancel = |workspace: &str, onto: &str, id: &str| {
        by_hand(
            &w,
            &["land-cancel", workspace, "--onto", onto, "--request-id", id],
        )
    };
    for (workspace, onto) in [("other", "trunk"), ("app", "elsewhere")] {
        let said = cancel(workspace, onto, "ended");
        assert!(said.contains("was not waiting"), "{said}");
    }
    for path in [&ended, &unknown, &typed] {
        assert!(path.exists(), "{}", path.display());
    }
    for id in ["ended", "unknown", "typed", "broken"] {
        let said = cancel("app", "trunk", id);
        assert!(said.contains("cleared"), "{said}");
    }
    assert_eq!(by_hand(&w, &[&QUEUE[..], &["--json"]].concat()), without);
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
