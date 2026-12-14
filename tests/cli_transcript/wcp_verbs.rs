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

#[test]
fn gate_reads_only_receipts_for_the_resolved_commit_tree() {
    let t = setup();
    let root = t.work();
    let dir = root.to_str().unwrap();
    let git = |args: &[&str]| {
        super::support::git_fixed_date(&root, args)
            .trim()
            .to_owned()
    };
    let head = git(&["rev-parse", "HEAD"]);
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let status = |rev| answer(&t, &["gate", "status", rev, "--root", dir]);
    let empty = answer(&t, &["gate", "status", "--root", dir]);
    assert_eq!(
        empty,
        json!({"oid":head, "tree_oid":tree, "receipts":[], "verdict":"none"})
    );
    output(
        &t,
        &["check", "run", "w", "--name", "smoke", "--", "true"],
        0,
    );
    let pass = status("HEAD");
    assert_eq!(pass["verdict"], "pass");
    let receipt = &pass["receipts"][0];
    assert_eq!(receipt["name"], "smoke");
    assert_eq!(receipt["result"], "pass");
    assert!(receipt["command"].as_str().unwrap().contains("true"));
    assert!(receipt["recorded_ms"].is_u64());
    output(
        &t,
        &["check", "run", "w", "--name", "lint", "--", "false"],
        1,
    );
    assert_eq!(status(&head)["verdict"], "fail");
    std::fs::write(root.join("next"), "next").unwrap();
    git(&["add", "next"]);
    git(&["commit", "-qm", "next"]);
    assert_eq!(status("HEAD")["receipts"], json!([]));
    assert_eq!(status(&head)["receipts"].as_array().unwrap().len(), 2);
    assert!(output(&t, &["gate", "status", "missing", "--root", dir], 1).contains("missing"));
}

#[test]
fn gate_uses_the_workspace_containing_the_requested_directory() {
    let t = Transcript::new("nested");
    let dir = t.work().join("src");
    let dir = dir.to_str().unwrap();
    output(
        &t,
        &[
            "workspace",
            "add",
            "nested",
            dir,
            "--request-id",
            "register",
        ],
        0,
    );
    assert_eq!(
        answer(&t, &["gate", "status", "--root", dir])["verdict"],
        "none"
    );
}

#[test]
fn claim_conflict_json_includes_retry_after_ms_hint() {
    let t = setup();
    let _ = answer(
        &t,
        &[
            "claim",
            "src/lib.rs",
            "--session",
            "claude-code.a",
            "--ttl-ms",
            "60000",
            "--request-id",
            "hold-1",
        ],
    );
    let claim_out = output(
        &t,
        &[
            "claim",
            "src/lib.rs",
            "--session",
            "codex.b",
            "--request-id",
            "conflict-1",
            "--json",
        ],
        2,
    );
    let claim_resp: Value = serde_json::from_str(&claim_out).unwrap();
    assert_eq!(claim_resp["replayed"], false);
    assert_eq!(claim_resp["outcome"]["type"], "conflict");
    assert_eq!(
        claim_resp["outcome"]["holders"][0]["session_id"],
        "claude-code.a"
    );
    assert_eq!(
        claim_resp["outcome"]["holders"][0]["paths"],
        json!(["src/lib.rs"])
    );
    assert_eq!(
        claim_resp["outcome"]["retry_after_ms"],
        json!(langspan_core::DEFAULT_WAIT_MS)
    );
    let admit_out = output(
        &t,
        &[
            "admit",
            "codex.b",
            "src/lib.rs",
            "--request-id",
            "conflict-2",
            "--json",
        ],
        2,
    );
    let admit_resp: Value = serde_json::from_str(&admit_out).unwrap();
    assert_eq!(admit_resp["outcome"]["type"], "conflict");
    assert_eq!(
        admit_resp["outcome"]["retry_after_ms"],
        json!(langspan_core::DEFAULT_WAIT_MS)
    );
}
