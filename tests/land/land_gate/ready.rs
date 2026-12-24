//! `land --ready` (issue #1936, owner decision of 21 December 2026): a lead
//! whose workers handed it commits lands them together in one gate run,
//! and a lone landing is refused while they wait, until `--alone`.

use super::*;
use serde_json::Value;

/// Three worker sessions and their lead, registered in `w`'s workspace;
/// each worker makes one commit with `commit --mine --handoff lead`.
/// Returns each commit's full and short ID, oldest first.
fn three_handoffs(w: &World) -> Vec<(String, String)> {
    for session in ["lead", "w1", "w2", "w3"] {
        let body = serde_json::json!({"version": langspan::protocol::PROTOCOL_VERSION,
            "request_id": format!("register-{session}"),
            "command": {"op": "session_register", "session_id": session, "workspace_id": "app"}});
        let registered = w
            .command(&["request", &body.to_string()], &[])
            .output()
            .unwrap();
        assert!(registered.status.success(), "{}", text(&registered));
    }
    ["w1", "w2", "w3"]
        .iter()
        .map(|session| {
            let file = format!("{session}.txt");
            fs::write(w.work().join(&file), format!("{session}\n")).unwrap();
            let args = [
                "commit",
                "--mine",
                "-m",
                &file,
                "--session",
                session,
                "--handoff",
                "lead",
                &file,
            ];
            let made = w.command(&args, &[]).output().unwrap();
            assert!(made.status.success(), "{}", text(&made));
            assert!(
                text(&made).contains("Handed off to lead."),
                "{}",
                text(&made)
            );
            let full = git(&w.work(), &["rev-parse", "HEAD"]).trim().to_owned();
            let short = git(&w.work(), &["rev-parse", "--short", "HEAD"])
                .trim()
                .to_owned();
            (full, short)
        })
        .collect()
}

fn land(w: &World, args: &[&str], env: &[(&str, &Path)]) -> Output {
    let args = [&["land"][..], args, &["--session", "lead"]].concat();
    w.command(&args, env).output().unwrap()
}

#[test]
fn a_lone_landing_is_refused_naming_the_other_ready_handoffs() {
    let w = World::new();
    let commits = three_handoffs(&w);
    let (first, second, third) = (&commits[0], &commits[1], &commits[2]);

    let refused = land(&w, &[&first.0], &[]);
    let said = text(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains(&format!(
            "2 other commit(s) handed off to this session are ready to land: {} (from w2), {} (from w3).",
            second.1, third.1
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!("`langspan land {} --ready`", first.0)),
        "{said}"
    );
    assert_eq!(w.hub_file("w1.txt"), None, "{said}");

    let listed = land(&w, &[&first.0, "--json"], &[]);
    assert_eq!(listed.status.code(), Some(1), "{}", text(&listed));
    let body: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(body["result"], "refused", "{body}");
    let ready: Vec<(&str, &str)> = body["ready"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["commit"].as_str().unwrap(),
                r["session"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ready,
        [(second.0.as_str(), "w2"), (third.0.as_str(), "w3")],
        "{body}"
    );
}

#[test]
fn land_ready_lands_every_ready_handoff_oldest_first_in_one_gate_run() {
    let w = World::new();
    three_handoffs(&w);
    let count = w.base.join("count");
    let landed = land(&w, &["--ready"], &[("LAND_COUNT", count.as_path())]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert_eq!(said.matches("LANDED ").count(), 3, "{said}");
    let runs = fs::read_to_string(&count).unwrap_or_default();
    assert_eq!(
        runs.lines().count(),
        1,
        "one gate run for all three: {runs}"
    );
    let log = git(&w.hub(), &["log", "--format=%s", "trunk"]);
    assert_eq!(log, "w3.txt\nw2.txt\nw1.txt\nbase\n", "oldest first");

    let again = land(&w, &["--ready"], &[]);
    assert_eq!(again.status.code(), Some(0), "{}", text(&again));
    assert!(
        text(&again).contains("Nothing handed off to this session is ready to land."),
        "{}",
        text(&again)
    );
}

#[test]
fn alone_lands_the_named_commit_by_itself_while_handoffs_are_ready() {
    let w = World::new();
    let commits = three_handoffs(&w);
    let alone = land(&w, &[&commits[0].0, "--alone"], &[]);
    assert_eq!(alone.status.code(), Some(0), "{}", text(&alone));
    assert_eq!(w.hub_file("w1.txt").as_deref(), Some("w1\n"));
    assert_eq!(w.hub_file("w2.txt"), None);
    assert_eq!(w.hub_file("w3.txt"), None);
}
