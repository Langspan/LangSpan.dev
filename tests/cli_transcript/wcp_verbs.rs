use super::{Transcript, Value, json};

fn output(t: &Transcript, args: &[&str], expected: i32) -> String {
    let (code, stdout, stderr) = t.run(args);
    assert_eq!(code, Some(expected), "{args:?}: {stdout}{stderr}");
    format!("{stdout}{stderr}")
}

fn answer(t: &Transcript, args: &[&str]) -> Value {
    let args: Vec<_> = args.iter().copied().chain(["--json"]).collect();
    serde_json::from_str(&output(t, &args, 0)).unwrap()
}

fn setup() -> Transcript {
    let t = Transcript::new("wcp");
    output(
        &t,
        &[
            "workspace",
            "add",
            "w",
            t.work().to_str().unwrap(),
            "--request-id",
            "ws",
        ],
        0,
    );
    for id in ["claude-code.a", "codex.b"] {
        output(&t, &["session", "start", id, "w", "--request-id", id], 0);
    }
    t
}

#[test]
fn session_lists_and_shows_intent_and_live_leases() {
    let t = setup();
    let id = "claude-code.a";
    output(
        &t,
        &[
            "intent",
            "set",
            id,
            "src/lib.rs",
            "--summary",
            "editing",
            "--request-id",
            "intent",
        ],
        0,
    );
    let lease = answer(&t, &["admit", id, "src/lib.rs", "--request-id", "lease"]);
    let list = answer(&t, &["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let row = &rows[0];
    assert_eq!(
        row,
        &json!({"session_id": id, "workspace_id":"w", "harness":"claude-code", "generation":"current", "live_lease_count":1})
    );
    let show = answer(&t, &["session", "show", id]);
    assert_eq!(
        show["leases"][0]["lease_id"],
        lease["outcome"]["lease"]["lease_id"]
    );
    assert_eq!(show["leases"][0]["paths"], json!(["src/lib.rs"]));
    assert!(show["leases"][0]["expires_at_ms"].is_u64());
    assert_eq!(show["intent_summary"], "editing");
    assert!(output(&t, &["session", "show", "missing"], 1).contains("missing"));
}

#[test]
fn claim_replays_admit_and_refuses_another_holder() {
    let t = setup();
    let id = "claude-code.a";
    let admitted = answer(
        &t,
        &[
            "admit",
            id,
            "src/lib.rs",
            "--ttl-ms",
            "60000",
            "--request-id",
            "alias",
        ],
    );
    let claimed = answer(
        &t,
        &[
            "claim",
            "src/lib.rs",
            "--session",
            id,
            "--ttl-ms",
            "60000",
            "--request-id",
            "alias",
        ],
    );
    assert_eq!(claimed["outcome"], admitted["outcome"]);
    assert_eq!(claimed["replayed"], true);
    assert_eq!(claimed["lease_valid"], true);
    assert!(
        output(
            &t,
            &[
                "claim",
                "src/lib.rs",
                "--session",
                "codex.b",
                "--request-id",
                "other"
            ],
            2
        )
        .contains(id)
    );
    assert!(output(&t, &["claim", "src/lib.rs"], 1).contains("--session"));
}

#[test]
fn claim_shared_is_refused_without_a_coordinator() {
    let t = Transcript::new("shared");
    let absent = t.base.join("absent");
    let text = output(
        &t,
        &[
            "claim",
            "src/lib.rs",
            "--session",
            "s",
            "--shared",
            "--state-dir",
            absent.to_str().unwrap(),
        ],
        2,
    );
    assert!(text.contains("shared claims are not supported yet: LangSpan leases are exclusive"));
}

#[test]
fn release_completes_whole_matching_leases_and_unblocks_peer() {
    let t = setup();
    let a = "claude-code.a";
    let b = "codex.b";
    let path = "src/lib.rs";
    let claim = |id, paths: &[&str], req, code| {
        let mut args = vec![
            "claim",
            "--session",
            id,
            "--ttl-ms",
            "60000",
            "--request-id",
            req,
        ];
        args.extend_from_slice(paths);
        output(&t, &args, code)
    };
    claim(a, &[path, "other"], "one", 0);
    claim(a, &["another"], "two", 0);
    assert!(claim(b, &[path], "busy", 2).contains(a));
    let released = answer(&t, &["release", path, "another", "--session", a]);
    assert_eq!(
        released,
        json!({"released":[{"lease_id":"one","paths":["other","src/lib.rs"]},{"lease_id":"two","paths":["another"]}]})
    );
    claim(b, &[path, "spare"], "free", 0);
    let miss = output(&t, &["release", path, "--session", a], 1);
    assert!(
        miss.contains("no lease of claude-code.a covers src/lib.rs"),
        "{miss}"
    );
    let human = output(&t, &["release", path, "--session", b], 0);
    assert!(
        human.contains("released lease free (also covered: spare)"),
        "{human}"
    );
}
