use super::{Transcript, Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn no_tmux_bin(base: &Path) -> PathBuf {
    let dir = base.join("no-tmux-bin");
    if !dir.exists() {
        std::fs::create_dir_all(&dir).unwrap();
        let git = langspan::tmux::resolve_program("git", std::env::var_os("PATH").as_deref())
            .expect("git on PATH");
        std::os::unix::fs::symlink(git, dir.join("git")).unwrap();
    }
    assert!(!dir.join("tmux").exists());
    dir
}

fn run_env(
    t: &Transcript,
    cwd: &Path,
    extra_env: &[(&str, &str)],
    args: &[&str],
) -> (Option<i32>, String, String) {
    let bin = no_tmux_bin(&t.base);
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    super::support::in_home(&mut command, &t.base.join("home"))
        .env("PATH", &bin)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TZ", "UTC")
        .env("LANGSPAN_STATE_DIR", t.base.join("state"))
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env_remove("LANGSPAN_SWARM")
        .env_remove("LANGSPAN_SWARM_MEMBER")
        .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
        .envs(extra_env.iter().copied())
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = command.output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn run_hook(
    t: &Transcript,
    vendor: &str,
    workspace: &str,
    root: &Path,
    extra_env: &[(&str, &str)],
    event: &Value,
) {
    let mut command =
        super::support::hook_command(&t.base.join("state"), vendor, workspace, root, &[]);
    command
        .env("PATH", no_tmux_bin(&t.base))
        .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
        .envs(extra_env.iter().copied());
    let output = super::support::hook_output(&mut command, event);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{vendor} hook failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn json_run(t: &Transcript, cwd: &Path, args: &[&str], expected_code: i32) -> Value {
    let args: Vec<&str> = args.iter().copied().chain(["--json"]).collect();
    let (code, stdout, stderr) = run_env(t, cwd, &[], &args);
    assert_eq!(
        code,
        Some(expected_code),
        "{args:?}: stdout={stdout} stderr={stderr}"
    );
    serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("{args:?}: invalid JSON ({e}): stdout={stdout} stderr={stderr}"))
}

#[test]
fn headless_swarm_lifecycle_without_tmux() {
    let t = Transcript::new("headless-life");
    let work = t.work();
    let work_str = work.to_str().unwrap();
    let other = t.base.join("other-work");
    std::fs::create_dir_all(&other).unwrap();
    let other_str = other.to_str().unwrap();

    let (code, _, err) = run_env(
        &t,
        &t.base,
        &[],
        &["workspace", "add", "w", work_str, "--request-id", "ws-w"],
    );
    assert_eq!(code, Some(0), "{err}");
    let (code, _, err) = run_env(
        &t,
        &t.base,
        &[],
        &[
            "workspace",
            "add",
            "other",
            other_str,
            "--request-id",
            "ws-o",
        ],
    );
    assert_eq!(code, Some(0), "{err}");

    let lead = "claude-code.lead1";
    run_hook(
        &t,
        "claude-code",
        "w",
        &work,
        &[("CLAUDE_CODE_SESSION_ATTENDED", "0")],
        &json!({"hook_event_name": "SessionStart", "session_id": "lead1", "cwd": work_str}),
    );

    let worker1 = "codex.w1";
    let reg1 = json_run(
        &t,
        &t.base,
        &[
            "session",
            "start",
            worker1,
            "w",
            "--headless",
            "--request-id",
            "reg-w1",
        ],
        0,
    );
    assert_eq!(reg1["outcome"]["session"]["headless"], true);

    let worker2 = "antigravity.w2";
    let reg2 = json_run(
        &t,
        &t.base,
        &[
            "session",
            "start",
            worker2,
            "w",
            "--headless",
            "--request-id",
            "reg-w2",
        ],
        0,
    );
    assert_eq!(reg2["outcome"]["session"]["headless"], true);

    let interactive = "codex.interactive";
    run_hook(
        &t,
        "codex",
        "w",
        &work,
        &[],
        &json!({"hook_event_name": "SessionStart", "session_id": "interactive", "cwd": work_str}),
    );

    let other_worker = "codex.other";
    let reg_other = json_run(
        &t,
        &t.base,
        &[
            "session",
            "start",
            other_worker,
            "other",
            "--headless",
            "--request-id",
            "reg-other",
        ],
        0,
    );
    assert_eq!(reg_other["outcome"]["session"]["headless"], true);

    let (code, start_human, start_err) = run_env(
        &t,
        &t.base,
        &[],
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            lead,
            "--request-id",
            "start-1",
        ],
    );
    assert_eq!(code, Some(0), "{start_human}{start_err}");
    assert!(start_human.contains("headless"), "{start_human}");

    let start_retry = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            lead,
            "--request-id",
            "start-1",
        ],
        0,
    );
    assert_eq!(start_retry["replayed"], true);
    let swarm_id = start_retry["outcome"]["swarm"]["swarm_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(start_human.contains(&swarm_id), "{start_human}");
    assert_eq!(start_retry["outcome"]["swarm"]["headless"], true);
    assert_eq!(start_retry["outcome"]["swarm"]["workspace_id"], "w");
    assert!(start_retry["outcome"]["swarm"].get("terminal").is_none());
    assert_eq!(
        start_retry["outcome"]["swarm"]["members"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let start_no_id_retry = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", lead],
        0,
    );
    assert_eq!(start_no_id_retry["outcome"]["swarm"]["swarm_id"], swarm_id);

    let (code, join_human, join_err) = run_env(
        &t,
        &t.base,
        &[],
        &["swarm", "join", "--session", worker1, "--request-id", "j1"],
    );
    assert_eq!(code, Some(0), "{join_human}{join_err}");
    assert!(join_human.contains(&swarm_id), "{join_human}");

    let join_retry = json_run(
        &t,
        &t.base,
        &["swarm", "join", "--session", worker1, "--request-id", "j1"],
        0,
    );
    assert_eq!(join_retry["replayed"], true);
    assert_eq!(
        join_retry["outcome"]["swarm"]["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let join_again = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            worker1,
            "--request-id",
            "j1-again",
        ],
        0,
    );
    assert_eq!(join_again["replayed"], false);
    assert_eq!(
        join_again["outcome"]["swarm"]["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let join2 = json_run(
        &t,
        &t.base,
        &["swarm", "join", "--session", worker2, "--request-id", "j2"],
        0,
    );
    assert_eq!(
        join2["outcome"]["swarm"]["members"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let refused_interactive = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            interactive,
            "--request-id",
            "j-int",
        ],
        1,
    );
    assert_eq!(refused_interactive["outcome"]["code"], "invalid_swarm");

    let refused_other_ws = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            other_worker,
            "--request-id",
            "j-other",
        ],
        1,
    );
    assert_eq!(refused_other_ws["outcome"]["code"], "invalid_swarm");

    let added = json_run(
        &t,
        &t.base,
        &[
            "task",
            "add",
            "Check parser",
            "--session",
            lead,
            "--request-id",
            "t-add-1",
        ],
        0,
    );
    assert_eq!(added["outcome"]["tasks"][0]["task_id"], "t1");
    assert_eq!(added["outcome"]["tasks"][0]["state"], "open");

    let (code, list_open, err) = run_env(&t, &t.base, &[], &["task", "list", "--session", worker1]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        list_open.contains("t1") && list_open.contains("Check parser"),
        "{list_open}"
    );

    let claimed = json_run(
        &t,
        &t.base,
        &[
            "task",
            "claim",
            "t1",
            "--session",
            worker1,
            "--request-id",
            "t-claim-1",
        ],
        0,
    );
    assert_eq!(claimed["outcome"]["tasks"][0]["state"], "claimed");
    assert_eq!(claimed["outcome"]["tasks"][0]["owner"], worker1);

    let competing = json_run(
        &t,
        &t.base,
        &[
            "task",
            "claim",
            "t1",
            "--session",
            worker2,
            "--request-id",
            "t-claim-compete",
        ],
        1,
    );
    assert_eq!(competing["outcome"]["code"], "invalid_task");
    assert!(
        competing["outcome"]["message"]
            .as_str()
            .unwrap()
            .contains(worker1),
        "{competing}"
    );

    let blocked = json_run(
        &t,
        &t.base,
        &[
            "task",
            "block",
            "t1",
            "--reason",
            "Waiting for fixture",
            "--session",
            worker1,
            "--request-id",
            "t-block-1",
        ],
        0,
    );
    assert_eq!(blocked["outcome"]["tasks"][0]["state"], "blocked");
    assert_eq!(
        blocked["outcome"]["tasks"][0]["reason"],
        "Waiting for fixture"
    );

    let end_while_blocked = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            lead,
            "--request-id",
            "end-early",
        ],
        1,
    );
    assert_eq!(end_while_blocked["outcome"]["code"], "invalid_swarm");

    let released = json_run(
        &t,
        &t.base,
        &[
            "task",
            "release",
            "t1",
            "--session",
            worker1,
            "--request-id",
            "t-rel-1",
        ],
        0,
    );
    assert_eq!(released["outcome"]["tasks"][0]["state"], "open");
    assert!(released["outcome"]["tasks"][0]["owner"].is_null());

    let claimed2 = json_run(
        &t,
        &t.base,
        &[
            "task",
            "claim",
            "t1",
            "--session",
            worker2,
            "--request-id",
            "t-claim-2",
        ],
        0,
    );
    assert_eq!(claimed2["outcome"]["tasks"][0]["owner"], worker2);

    let verified = json_run(
        &t,
        &t.base,
        &[
            "task",
            "verify",
            "t1",
            "--evidence",
            "unit tests passed",
            "--session",
            worker2,
            "--request-id",
            "t-ver-1",
        ],
        0,
    );
    assert_eq!(verified["outcome"]["tasks"][0]["state"], "verified");
    assert_eq!(
        verified["outcome"]["tasks"][0]["evidence"],
        "unit tests passed"
    );

    let done_by_worker = json_run(
        &t,
        &t.base,
        &[
            "task",
            "done",
            "t1",
            "--session",
            worker2,
            "--request-id",
            "t-done-bad",
        ],
        1,
    );
    assert_eq!(done_by_worker["outcome"]["code"], "invalid_task");

    let done = json_run(
        &t,
        &t.base,
        &[
            "task",
            "done",
            "t1",
            "--session",
            lead,
            "--request-id",
            "t-done-1",
        ],
        0,
    );
    assert_eq!(done["outcome"]["tasks"][0]["state"], "done");

    let (code, list_done, err) = run_env(&t, &t.base, &[], &["task", "list", "--session", lead]);
    assert_eq!(code, Some(0), "{err}");
    assert!(
        list_done.contains("done") && list_done.contains("unit tests passed"),
        "{list_done}"
    );

    let end_by_worker = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            worker1,
            "--request-id",
            "end-worker",
        ],
        1,
    );
    assert_eq!(end_by_worker["outcome"]["code"], "not_swarm_lead");

    let (code, end_human, end_err) = run_env(
        &t,
        &t.base,
        &[],
        &[
            "swarm",
            "end",
            "--session",
            lead,
            "--summary",
            "Parser checked",
            "--request-id",
            "end-ok",
        ],
    );
    assert_eq!(code, Some(0), "{end_human}{end_err}");
    assert!(end_human.contains(&swarm_id), "{end_human}");
    assert!(!end_human.contains("panes are open"), "{end_human}");

    let end_retry = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            lead,
            "--summary",
            "Parser checked",
            "--request-id",
            "end-ok",
        ],
        0,
    );
    assert_eq!(end_retry["replayed"], true);
    assert_eq!(
        end_retry["outcome"]["swarm"]["ended"]["reason"],
        "lead_ended"
    );
    assert_eq!(
        end_retry["outcome"]["swarm"]["ended"]["summary"],
        "Parser checked"
    );

    let after_end = json_run(&t, &t.base, &["task", "list", "--session", lead], 1);
    assert_eq!(after_end["outcome"]["code"], "not_swarm_member");
}

#[test]
fn headless_swarm_retries_refusals_cap_and_stop_without_tmux() {
    let t = Transcript::new("headless-edge");
    let work = t.work();
    let work_str = work.to_str().unwrap();

    let (code, _, err) = run_env(
        &t,
        &t.base,
        &[],
        &["workspace", "add", "w", work_str, "--request-id", "ws-w"],
    );
    assert_eq!(code, Some(0), "{err}");

    for id in ["lead", "w1", "w2", "w3", "w4"] {
        let session = format!("codex.{id}");
        let rid = format!("reg-{id}");
        let out = json_run(
            &t,
            &t.base,
            &[
                "session",
                "start",
                &session,
                "w",
                "--headless",
                "--request-id",
                &rid,
            ],
            0,
        );
        assert_eq!(out["outcome"]["session"]["headless"], true);
    }
    json_run(
        &t,
        &t.base,
        &[
            "session",
            "start",
            "codex.interactive",
            "w",
            "--request-id",
            "reg-int",
        ],
        0,
    );

    let (code, _, err) = run_env(
        &t,
        &t.base,
        &[],
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.lead",
            "--with",
            "codex",
        ],
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("--with"), "{err}");

    let unknown_start = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", "codex.missing"],
        1,
    );
    assert_eq!(unknown_start["outcome"]["code"], "session_not_found");

    let interactive_start = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.interactive",
        ],
        1,
    );
    assert_eq!(interactive_start["outcome"]["code"], "invalid_swarm");

    let join_before_start = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            "codex.w1",
            "--request-id",
            "j-early",
        ],
        1,
    );
    assert_eq!(join_before_start["outcome"]["code"], "invalid_swarm");

    let started = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", "codex.lead"],
        0,
    );
    let first_id = started["outcome"]["swarm"]["swarm_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let retried_no_id = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", "codex.lead"],
        0,
    );
    assert_eq!(retried_no_id["outcome"]["swarm"]["swarm_id"], first_id);

    let busy = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", "codex.w1"],
        1,
    );
    assert_eq!(busy["outcome"]["code"], "workspace_busy");

    let busy_new_id = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.lead",
            "--request-id",
            "start-second",
        ],
        1,
    );
    assert_eq!(busy_new_id["outcome"]["code"], "workspace_busy");

    for (session, rid) in [
        ("codex.w1", "join-1"),
        ("codex.w2", "join-2"),
        ("codex.w3", "join-3"),
    ] {
        let joined = json_run(
            &t,
            &t.base,
            &["swarm", "join", "--session", session, "--request-id", rid],
            0,
        );
        assert_eq!(joined["outcome"]["swarm"]["swarm_id"], first_id);
    }

    let conflict_id = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            "codex.w2",
            "--request-id",
            "join-1",
        ],
        1,
    );
    assert_eq!(conflict_id["outcome"]["code"], "request_id_conflict");

    let cap_refused = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            "codex.w4",
            "--request-id",
            "join-4",
        ],
        1,
    );
    assert_eq!(cap_refused["outcome"]["code"], "invalid_swarm");

    let stopped = json_run(&t, &work, &["swarm", "stop"], 0);
    assert_eq!(stopped["swarm_id"], first_id);
    assert_eq!(stopped["killed"], json!([]));
    assert_eq!(stopped["left"], json!([]));

    let second = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.lead",
            "--request-id",
            "start-after-stop",
        ],
        0,
    );
    let second_id = second["outcome"]["swarm"]["swarm_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(second_id, first_id);

    let start_conflict = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.w1",
            "--request-id",
            "start-after-stop",
        ],
        1,
    );
    assert_eq!(start_conflict["outcome"]["code"], "request_id_conflict");

    json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            "codex.w4",
            "--request-id",
            "join-w4-run2",
        ],
        0,
    );
    json_run(
        &t,
        &t.base,
        &[
            "task",
            "add",
            "Release on exit",
            "--session",
            "codex.lead",
            "--request-id",
            "add-r2",
        ],
        0,
    );
    json_run(
        &t,
        &t.base,
        &[
            "task",
            "claim",
            "t1",
            "--session",
            "codex.w4",
            "--request-id",
            "claim-r2",
        ],
        0,
    );

    let end_w4 = serde_json::json!({
        "version": langspan::protocol::PROTOCOL_VERSION,
        "request_id": "end-w4",
        "command": {"op": "session_end", "session_id": "codex.w4"}
    })
    .to_string();
    json_run(&t, &t.base, &["request", &end_w4], 0);

    let listed = json_run(&t, &t.base, &["task", "list", "--session", "codex.lead"], 0);
    assert_eq!(listed["outcome"]["tasks"][0]["state"], "open");
    assert!(listed["outcome"]["tasks"][0]["owner"].is_null());

    let rejoin_ended = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            "codex.w4",
            "--request-id",
            "rejoin-w4",
        ],
        1,
    );
    assert_eq!(rejoin_ended["outcome"]["code"], "invalid_swarm");

    let end_lead = serde_json::json!({
        "version": langspan::protocol::PROTOCOL_VERSION,
        "request_id": "end-lead",
        "command": {"op": "session_end", "session_id": "codex.lead"}
    })
    .to_string();
    json_run(&t, &t.base, &["request", &end_lead], 0);

    let after_all_left = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "join",
            "--session",
            "codex.w1",
            "--request-id",
            "join-after-all-left",
        ],
        1,
    );
    assert_eq!(after_all_left["outcome"]["code"], "invalid_swarm");
}

#[test]
fn headless_swarm_omitted_from_dashboard_end_replay_and_handover() {
    let t = Transcript::new("headless-clip");
    let mut swarm_ids = Vec::new();
    for i in 0..8 {
        let ws = format!("w{i}");
        let dir = t.base.join(&ws);
        std::fs::create_dir_all(&dir).unwrap();
        let (code, _, err) = run_env(
            &t,
            &t.base,
            &[],
            &[
                "workspace",
                "add",
                &ws,
                dir.to_str().unwrap(),
                "--request-id",
                &format!("ws-{i}"),
            ],
        );
        assert_eq!(code, Some(0), "{err}");
        let lead = format!("codex.lead{i}");
        json_run(
            &t,
            &t.base,
            &[
                "session",
                "start",
                &lead,
                &ws,
                "--headless",
                "--request-id",
                &format!("reg-lead-{i}"),
            ],
            0,
        );
        let started = json_run(
            &t,
            &t.base,
            &[
                "swarm",
                "start",
                "--headless",
                "--lead",
                &lead,
                "--request-id",
                &format!("start-{i}"),
            ],
            0,
        );
        swarm_ids.push(
            started["outcome"]["swarm"]["swarm_id"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }

    let dashboard = langspan::ipc::client::call(
        &t.base.join("state"),
        &langspan::protocol::Request::new("dash-clip", langspan_core::Command::Dashboard),
    )
    .unwrap();
    let langspan_core::Outcome::Dashboard { dashboard } = dashboard.outcome else {
        panic!("expected dashboard outcome: {dashboard:?}");
    };
    assert!(
        dashboard.more_swarms > 0,
        "expected clipped dashboard swarms: {dashboard:?}"
    );
    let omitted_id = &swarm_ids[0];
    assert!(
        !dashboard
            .swarms
            .iter()
            .any(|row| row.swarm.swarm_id == *omitted_id),
        "expected {omitted_id} to be omitted from dashboard: {dashboard:?}"
    );

    let implicit_retry = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", "codex.lead0"],
        0,
    );
    assert_eq!(
        implicit_retry["outcome"]["swarm"]["swarm_id"],
        omitted_id.as_str()
    );

    let ended_a = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            "codex.lead0",
            "--summary",
            "Run A done",
            "--request-id",
            "end-run-a",
        ],
        0,
    );
    assert_eq!(ended_a["outcome"]["swarm"]["swarm_id"], omitted_id.as_str());
    assert_eq!(ended_a["outcome"]["swarm"]["ended"]["reason"], "lead_ended");

    let run_b = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.lead0",
            "--request-id",
            "start-0-b",
        ],
        0,
    );
    let run_b_id = run_b["outcome"]["swarm"]["swarm_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(run_b_id, *omitted_id);

    let end_a_replayed = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            "codex.lead0",
            "--summary",
            "Run A done",
            "--request-id",
            "end-run-a",
        ],
        0,
    );
    assert_eq!(end_a_replayed["replayed"], true);
    assert_eq!(
        end_a_replayed["outcome"]["swarm"]["swarm_id"],
        omitted_id.as_str()
    );
    assert_eq!(
        end_a_replayed["outcome"]["swarm"]["ended"]["summary"],
        "Run A done"
    );

    let live_b = langspan::ipc::client::call(
        &t.base.join("state"),
        &langspan::protocol::Request::new(
            "get-w0-b",
            langspan_core::Command::SwarmGet {
                swarm_id: None,
                workspace_id: "w0".into(),
            },
        ),
    )
    .unwrap();
    let langspan_core::Outcome::Swarm { swarm: live_b } = live_b.outcome else {
        panic!("expected live swarm B: {live_b:?}");
    };
    assert_eq!(live_b.swarm_id, run_b_id);
    assert!(live_b.ended.is_none());

    let end_a_conflict = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            "codex.lead0",
            "--summary",
            "Different summary",
            "--request-id",
            "end-run-a",
        ],
        1,
    );
    assert_eq!(end_a_conflict["outcome"]["code"], "request_id_conflict");

    json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "end",
            "--session",
            "codex.lead0",
            "--request-id",
            "end-run-b",
        ],
        0,
    );

    json_run(
        &t,
        &t.base,
        &[
            "session",
            "start",
            "codex.lead0b",
            "w0",
            "--headless",
            "--request-id",
            "reg-lead0b",
        ],
        0,
    );
    let run_c = json_run(
        &t,
        &t.base,
        &[
            "swarm",
            "start",
            "--headless",
            "--lead",
            "codex.lead0b",
            "--request-id",
            "start-0-c",
        ],
        0,
    );
    let run_c_id = run_c["outcome"]["swarm"]["swarm_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let handover_busy = json_run(
        &t,
        &t.base,
        &["swarm", "start", "--headless", "--lead", "codex.lead0"],
        1,
    );
    assert_eq!(handover_busy["outcome"]["code"], "workspace_busy");

    let live_c = langspan::ipc::client::call(
        &t.base.join("state"),
        &langspan::protocol::Request::new(
            "get-w0-c",
            langspan_core::Command::SwarmGet {
                swarm_id: None,
                workspace_id: "w0".into(),
            },
        ),
    )
    .unwrap();
    let langspan_core::Outcome::Swarm { swarm: live_c } = live_c.outcome else {
        panic!("expected live swarm C: {live_c:?}");
    };
    assert_eq!(live_c.swarm_id, run_c_id);
    assert_eq!(live_c.members.len(), 1);
}
