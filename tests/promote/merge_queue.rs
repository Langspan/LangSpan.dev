use super::*;
use std::{process::Output, time::Duration};

#[path = "recovery_replay.rs"]
mod recovery_replay;

#[path = "composed.rs"]
mod composed;

fn ready() -> (World, String) {
    let w = enforced();
    let config = w.work().join(".langspan/land.json");
    let mut settings: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    settings["snapshot"] = json!(true);
    fs::write(config, settings.to_string()).unwrap();
    w.commit("policy-ready.txt", "install the qualified base policy");
    git(&w.work(), &["push", "-q", "origin", "HEAD:main"]);
    w.commit("snapshot.txt", "the promoted change");
    git(&w.work(), &["push", "-q", "origin", "HEAD:trunk"]);
    let head = git(&w.work(), &["rev-parse", "HEAD"]).trim().to_owned();
    let main = git(&w.work(), &["rev-parse", "origin/main"]);
    let tree = git(&w.work(), &["rev-parse", "HEAD^{tree}"]);
    let group = git(
        &w.work(),
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            main.trim(),
            "-p",
            &head,
            "-m",
            "queue candidate",
        ],
    );
    git(
        &w.work(),
        &[
            "push",
            "-q",
            "origin",
            &format!("{}:refs/heads/group", group.trim()),
        ],
    );
    let checks = queue_rules(&w);
    w.github("open", json!([{"number":7,"url":"https://github.com/acme/shop/pull/7","title":"snapshot","body":"","headRefName":format!("promote/{}", &head[..12]),"headRefOid":head,
        "isCrossRepository":false,"statusCheckRollup":checks.map(|name|json!({"name":name,"status":"COMPLETED","conclusion":"SUCCESS"}))}]));
    w.github("event", json!({"merge_group":{"base_ref":"refs/heads/main","head_sha":group.trim(),"base_sha":main.trim()}}));
    (w, head)
}

fn queue_rules(w: &World) -> [&'static str; 4] {
    let checks = ["Linux", "Content", "Workflows", "Trunk hold"];
    w.github("rules", json!([{"type":"merge_queue","parameters":{"merge_method":"MERGE","grouping_strategy":"ALLGREEN","max_entries_to_build":1,"max_entries_to_merge":1}},
        {"type":"required_status_checks","parameters":{"required_status_checks":checks.map(|context| if context == "Trunk hold" { json!({"context":context,"integration_id":15368}) } else { json!({"context":context}) })}}]));
    w.github("queue-branch", json!("main"));
    w.github("entry", json!(null));
    w.github("merged", json!(null));
    w.github("race", json!(false));
    w.github("group-job", json!({}));
    checks
}

fn workflow(w: &World, mode: &str) -> Output {
    let group = git(&w.work(), &["rev-parse", "origin/group"])
        .trim()
        .to_owned();
    let policy = std::env::current_dir().unwrap().join("scripts");
    Command::new("python3")
        .args(["-I", "-B"])
        .arg(policy.join(if mode == "watch" {
            "watch-merge-queue.py"
        } else {
            "trunk-hold.py"
        }))
        .current_dir(w.work())
        .env(
            "PATH",
            format!(
                "{}:{}",
                w.base.join("bin").display(),
                std::env::var("PATH").unwrap()
            ),
        )
        .env("GH_REPO", "acme/shop")
        .env("QUEUE_BRANCH", "main")
        .env("GITHUB_EVENT_NAME", "merge_group")
        .env("GITHUB_SHA", group)
        .env("GITHUB_RUN_ID", "43")
        .env("GITHUB_RUN_ATTEMPT", "1")
        .env("GITHUB_EVENT_PATH", w.base.join("bin/event.json"))
        .env("POLICY_ROOT", w.work())
        .output()
        .unwrap()
}

fn red(w: &World) {
    w.github("issues",json!([{"url":"https://github.com/acme/shop/issues/99","html_url":"https://github.com/acme/shop/issues/99","created_at":"2026-01-01T00:00:00Z"}]));
}

fn ok(out: &Output) {
    assert!(out.status.success(), "{out:?}");
}

fn effects(w: &World, mutation: &str) -> usize {
    requests(w)
        .iter()
        .filter(|args| args.iter().any(|s| s.contains(mutation)))
        .count()
}

#[test]
fn hold_then_red_dequeues_before_merge_and_a_running_follower_restores_the_same_entry() {
    let (w, head) = ready();
    let old_main = git(&w.work(), &["rev-parse", "origin/main"]);
    let (code, out) = w.promote(&["--merge"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["result"], "queued");
    ok(&workflow(&w, "check"));
    red(&w);
    let held = workflow(&w, "watch");
    ok(&held);
    assert!(String::from_utf8_lossy(&held.stdout).contains("dequeued"));
    let finish = || {
        Command::new(w.base.join("bin/gh"))
            .arg("finish")
            .status()
            .unwrap()
    };
    ok(&workflow(&w, "watch"));
    assert!(!finish().success());
    assert_eq!(
        git(&w.base.join("hub.git"), &["rev-parse", "main"]),
        old_main
    );
    let state = w.base.join("state");
    let mut cmd = w.command(&[
        "promote",
        "--state-dir",
        state.to_str().unwrap(),
        "--follow",
    ]);
    let follower = support::Owned::spawn(&mut cmd);
    support::wait_until(
        "follower saw the red report",
        Duration::from_secs(30),
        || {
            fs::read_dir(state.join("promote-follow"))
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .any(|d| {
                    fs::read_to_string(d.path().join("last-hold"))
                        .is_ok_and(|s| s.contains("/issues/99"))
                })
        },
    );
    w.commit("repair.txt", "authorized repair on trunk");
    git(&w.work(), &["push", "-q", "origin", "HEAD:trunk"]);
    w.github("issues", json!([]));
    support::wait_until(
        "the follower re-enqueued PR 7",
        Duration::from_secs(95),
        || fs::read_to_string(w.base.join("bin/entry.json")).is_ok_and(|s| s.contains("ENTRY")),
    );
    drop(follower);
    ok(&workflow(&w, "check"));
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 2);
    assert_eq!(effects(&w, "dequeuePullRequest(input"), 1);
    let (code, result) = w.promote(&["--merge"]);
    assert_eq!(code, 0, "{result}");
    assert_eq!(result["result"], "queued", "{result}");
    assert_eq!(
        effects(&w, "enqueuePullRequest(input"),
        2,
        "restart duplicated enqueue"
    );
    assert!(finish().success());
    assert_eq!(
        git(&w.base.join("hub.git"), &["rev-parse", "main^{tree}"]),
        git(&w.work(), &["rev-parse", &format!("{head}^{{tree}}")])
    );
}

#[test]
fn a_merge_winning_during_revocation_is_recorded_with_its_commit() {
    let (w, _) = ready();
    let (code, result) = w.promote(&["--merge"]);
    assert_eq!(code, 0, "{result}");
    assert_eq!(result["result"], "queued", "{result}");
    ok(&workflow(&w, "check"));
    red(&w);
    w.github("race", json!(true));
    let outcome = workflow(&w, "watch");
    let receipt = String::from_utf8_lossy(&outcome.stdout);
    assert!(!outcome.status.success(), "{receipt}");
    assert!(
        receipt.contains("already_merged")
            && receipt.contains(git(&w.work(), &["rev-parse", "origin/group"]).trim()),
        "{outcome:?}"
    );
    let restarted = workflow(&w, "watch");
    assert!(
        String::from_utf8_lossy(&restarted.stdout).contains("already_merged"),
        "{restarted:?}"
    );
    assert_eq!(effects(&w, "dequeuePullRequest(input"), 1);
}

#[test]
fn hold_requires_readable_full_evidence_on_the_group_and_current_trunk() {
    let (w, _) = ready();
    let (code, result) = w.promote(&["--merge"]);
    assert_eq!(code, 0, "{result}");
    assert_eq!(result["result"], "queued", "{result}");
    ok(&workflow(&w, "check"));
    for change in [
        json!({"conclusion":"neutral"}),
        json!({"head_sha":"0".repeat(40)}),
        json!({"status":"in_progress"}),
        json!({"run_id":42}),
    ] {
        w.github("group-job", change);
        assert!(!workflow(&w, "check").status.success());
    }
    w.github("group-job", json!({}));
    w.github("jobs", json!(["Linux"]));
    assert!(!workflow(&w, "check").status.success());
    w.github("jobs", json!(["Linux", "Linux tests 1"]));
    for bad_reports in [json!([null]), json!({}), json!([{}])] {
        w.github("issues", bad_reports);
        assert!(!workflow(&w, "check").status.success());
    }
    fs::write(w.base.join("bin/issues.json"), "{").unwrap();
    assert!(!workflow(&w, "check").status.success());
}

#[test]
fn restart_recovers_a_lost_enqueue_reply_without_enqueuing_twice() {
    let (w, _) = ready();
    fs::write(w.base.join("bin/lose-enqueue-reply"), "").unwrap();
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    let (code, resumed) = w.promote(&["--merge"]);
    assert_eq!(code, 0, "{resumed}");
    assert_eq!(resumed["result"], "queued", "{resumed}");
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 1);
}

fn registered_coordinator(w: &World, state: &std::path::Path) -> support::Owned {
    registered_coordinator_with(w, state, &[])
}

fn registered_coordinator_with(
    w: &World,
    state: &std::path::Path,
    env: &[(&str, &str)],
) -> support::Owned {
    let mut daemon = support::Owned::spawn(
        w.command(&[
            "daemon",
            "--state-dir",
            support::socket_fits(state).to_str().unwrap(),
        ])
        .env("LANGSPAN_TEST_IDLE_EXIT_MS", "0")
        .envs(env.iter().copied()),
    );
    support::daemon_started(state, &mut daemon);
    ok(&w.langspan(&[
        "workspace",
        "add",
        "delivery",
        w.work().to_str().unwrap(),
        "--state-dir",
        state.to_str().unwrap(),
        "--request-id",
        "local-delivery-workspace",
    ]));
    daemon
}

fn wait_decision(state: &std::path::Path, actor: &str, phase: &str) -> Value {
    support::wait_for(
        &format!("{actor} records {phase}"),
        Duration::from_secs(105),
        || {
            let checkout = fs::read_dir(state.join("promote-follow"))
                .map_err(|e| e.to_string())?
                .next()
                .ok_or("no promotion journal")?
                .map_err(|e| e.to_string())?;
            let bytes = fs::read(checkout.path().join("state.json")).map_err(|e| e.to_string())?;
            let record: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if record["actor"] == actor && record["state"] == phase {
                Ok(record)
            } else {
                Err(format!(
                    "{} {}: {}",
                    record["actor"], record["state"], record["reason"]
                ))
            }
        },
    )
}

#[test]
fn terminating_a_held_follower_leaves_the_same_obligation_with_the_coordinator() {
    use std::os::unix::process::ExitStatusExt;
    let (w, head) = ready();
    red(&w);
    let state = w.base.join("state");
    let daemon = registered_coordinator(&w, &state);
    let follower = support::Owned::spawn(
        w.command(&[
            "promote",
            "--follow",
            "--state-dir",
            state.to_str().unwrap(),
        ])
        .env(
            "LANGSPAN_PROMOTION_BUDGET",
            r#"{"remaining_hosted_runs":12,"costs":{"enqueue":7,"edit":0}}"#,
        ),
    );
    let before = wait_decision(&state, "follower", "holding");
    assert_eq!(before["recovery"]["attempts"], 1);
    assert!(before["deadline_ms"].as_u64().unwrap() > langspan::shell::now_ms());
    assert_ne!(follower.id(), daemon.id());
    ok(&Command::new("kill")
        .args(["-TERM", &follower.id().to_string()])
        .output()
        .unwrap());
    assert_eq!(follower.wait_with_output().status.signal(), Some(15));
    let after = wait_decision(&state, "supervisor", "holding");
    assert_eq!(after["candidate"], head);
    assert_eq!(after["deadline_ms"], before["deadline_ms"]);
    assert_eq!(after["recovery"]["attempts"], 2);
    assert_eq!(
        after["remaining_retries"],
        before["remaining_retries"].as_u64().unwrap() - 1
    );
    assert_eq!(before["recovery"]["remaining_hosted_runs"], 12);
    assert_eq!(after["recovery"]["remaining_hosted_runs"], 12);
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 0);
    assert!(!requests(&w).iter().any(|args| {
        args.starts_with(&["pr".into(), "create".into()])
            || args.starts_with(&["pr".into(), "merge".into()])
    }));
}

#[test]
fn closing_the_starting_terminal_after_enqueue_resumes_the_same_obligation() {
    let (w, head) = ready();
    let state = w.base.join("state");
    let directory = w.base.join("bin");
    w.github("interrupt", json!("after enqueue"));
    let hook = directory.join("pre-push");
    fs::write(
        &hook,
        "#!/bin/sh\ntouch \"$(dirname \"$0\")/unexpected-push\"\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    git(
        &w.work(),
        &["config", "core.hooksPath", directory.to_str().unwrap()],
    );
    let _daemon = registered_coordinator(&w, &state);
    let script = r#"
import os, pty, sys, signal
pid, terminal = pty.fork()
if pid == 0:
    signal.signal(signal.SIGHUP, signal.SIG_DFL)
    os.execv(sys.argv[1], sys.argv[1:])
sys.stdin.buffer.read(1)
os.close(terminal)
_, status = os.waitpid(pid, 0)
assert os.waitstatus_to_exitcode(status) == -signal.SIGHUP, status
"#;
    let base = w.command(&[]);
    let mut terminal = Command::new("python3");
    terminal
        .current_dir(w.work())
        .envs(base.get_envs().filter_map(|(k, v)| v.map(|v| (k, v))));
    let session = terminal
        .env("LANGSPAN_STATE_DIR", &state)
        .env(
            "LANGSPAN_PROMOTION_BUDGET",
            r#"{"remaining_hosted_runs":12,"costs":{"enqueue":7,"edit":0}}"#,
        )
        .args([
            "-c",
            script,
            base.get_program().to_str().unwrap(),
            "promote",
            "--follow",
            "--json",
        ])
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    support::wait_until(
        "enqueue accepted before terminal loss",
        Duration::from_secs(60),
        || directory.join("interrupted.json").exists(),
    );
    let before = wait_decision(&state, "follower", "reconciling");
    ok(&session.wait_with_output().unwrap());
    support::release_fixture(&directory.join("replay.sock"));
    let after = wait_decision(&state, "supervisor", "waiting");
    assert_eq!(after["candidate"], head);
    assert_eq!(after["deadline_ms"], before["deadline_ms"]);
    assert_eq!(after["recovery"]["attempts"], 2);
    assert_eq!(
        after["recovery"]["remaining_hosted_runs"],
        before["recovery"]["remaining_hosted_runs"]
    );
    assert_eq!(after["recovery"]["remaining_hosted_runs"], 5);
    assert_eq!(
        after["recovery"]["pr"],
        "https://github.com/acme/shop/pull/7"
    );
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 1);
    assert!(!directory.join("unexpected-push").exists());
    assert!(
        !requests(&w)
            .iter()
            .any(|args| args.starts_with(&["pr".into(), "merge".into()]))
    );
    assert!(
        !requests(&w)
            .iter()
            .any(|args| args.starts_with(&["pr".into(), "create".into()]))
    );
}

#[test]
fn supervisor_replay_cannot_spend_an_exhausted_budget_or_switch_destinations() {
    for (repository, remaining, reason) in [
        ("acme/shop", 0, "hosted attempts"),
        ("other/shop", 12, "destination changed"),
    ] {
        let (w, head) = ready();
        let state = w.base.join("state");
        support::private_dir(&state);
        let _daemon = registered_coordinator(&w, &state);
        let parent = state.join("promote-follow");
        support::private_dir(&parent);
        let root = w.work().canonicalize().unwrap();
        let name: String = root
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let dir = parent.join(name);
        support::private_dir(&dir);
        let original_deadline = langspan::shell::now_ms() + 60_000;
        let journal = dir.join("state.json");
        fs::write(&journal,json!({"state":"reconciling","reason":"interrupted","deadline_ms":original_deadline,
            "recovery":{"root":root,"attempts":239,"deadline_ms":original_deadline,
            "destination":[repository,"trunk","main"],"candidate":head,"tree":git(&w.work(),&["rev-parse","HEAD^{tree}"]).trim(),
            "pr":"https://github.com/acme/shop/pull/7","workflow_attempts":[[42,1]],
            "remaining_hosted_runs":remaining,"initial_hosted_runs":remaining,"costs":{"enqueue":7,"edit":0}}}).to_string()).unwrap();
        fs::set_permissions(&journal, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(w.base.join("bin/requests"), "").unwrap();
        let end: Value = support::wait_for(
            "supervisor records the refused action",
            Duration::from_secs(55),
            || {
                let value: Value =
                    serde_json::from_slice(&fs::read(&journal).map_err(|e| e.to_string())?)
                        .map_err(|e| e.to_string())?;
                (value["state"] == "failed")
                    .then_some(value)
                    .ok_or_else(|| "awaiting failure".to_owned())
            },
        );
        assert!(end["reason"].as_str().unwrap().contains(reason), "{end}");
        assert_eq!(end["deadline_ms"], original_deadline);
        assert_eq!(end["remaining_retries"], 0);
        assert_eq!(end["recovery"]["remaining_hosted_runs"], remaining);
        assert_eq!(effects(&w, "enqueuePullRequest(input"), 0);
        assert_eq!(
            fs::read_to_string(w.base.join("bin/entry.json")).unwrap(),
            "null"
        );
    }
}

#[test]
fn installing_the_rules_without_qualifying_the_branch_keeps_the_client_held() {
    let (w, _) = ready();
    w.github("queue-branch", json!("qualify-scratch"));
    let (code, result) = w.promote(&["--merge"]);
    assert_ne!(code, 0, "{result}");
    assert!(
        result
            .to_string()
            .contains("qualified server-side merge condition"),
        "{result}"
    );
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 0);
}

#[test]
fn a_completed_promotion_settles_an_unacknowledged_enqueue() {
    let (w, head) = ready();
    fs::write(w.base.join("bin/lose-enqueue-reply"), "").unwrap();
    let (code, _) = w.promote(&["--merge"]);
    assert_ne!(code, 0);
    let refs = || {
        git(
            &w.base.join("hub.git"),
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/langspan/queue/",
            ],
        )
    };
    let intent = refs();
    assert!(
        intent.contains("/enqueue/7/") && intent.contains(&head),
        "{intent}"
    );
    let requests = requests(&w);
    let reservation = requests
        .iter()
        .position(|args| {
            args.iter()
                .any(|arg| arg.starts_with("ref=refs/langspan/queue/"))
        })
        .unwrap();
    let enqueue = requests
        .iter()
        .position(|args| {
            args.iter()
                .any(|arg| arg.contains("enqueuePullRequest(input"))
        })
        .unwrap();
    assert!(
        requests[reservation + 1..enqueue]
            .iter()
            .any(|args| args.starts_with(&["issue".into(), "list".into()]))
    );
    assert!(
        Command::new(w.base.join("bin/gh"))
            .arg("finish")
            .status()
            .unwrap()
            .success()
    );
    ok(&workflow(&w, "watch"));
    let settled = refs();
    assert!(
        settled.contains("/enqueue_merged/7/") && !settled.contains("/enqueue/7/"),
        "{settled}"
    );
}

#[test]
fn restarted_watcher_confirms_the_original_dequeue_after_the_entry_disappears() {
    let (w, _) = ready();
    red(&w);
    w.github("entry", json!({"id":"ENTRY"}));
    fs::write(w.base.join("bin/readback-offline"), "").unwrap();
    let first = workflow(&w, "watch");
    assert!(!first.status.success());
    assert!(String::from_utf8_lossy(&first.stdout).contains("unresolved_entry"));
    fs::remove_file(w.base.join("bin/readback-offline")).unwrap();
    let resumed = workflow(&w, "watch");
    ok(&resumed);
    let receipts: Vec<Value> = String::from_utf8_lossy(&resumed.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        receipts
            .iter()
            .any(|r| r["result"] == "confirmed_absent" && r["entry"] == "ENTRY")
    );
    let refs = git(
        &w.base.join("hub.git"),
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/langspan/queue/",
        ],
    );
    assert!(refs.contains("/confirmed_absent/7/505237/454e545259"));
    assert!(refs.contains("/unconfirmed_dequeue/7/505237/454e545259"));
    assert!(!refs.contains("/dequeue/"));
    assert_eq!(effects(&w, "dequeuePullRequest(input"), 1);
}

#[test]
fn a_base_update_after_the_history_read_keeps_the_hold_stopping() {
    let (w, _) = ready();
    red(&w);
    w.github("open", json!([]));
    fs::write(w.base.join("bin/advance-after-history"), "").unwrap();
    let sweep = workflow(&w, "watch");
    let receipts = String::from_utf8_lossy(&sweep.stdout);
    assert!(
        !sweep.status.success() && !receipts.contains("hold_effective"),
        "{receipts}"
    );
    let recovered = workflow(&w, "watch");
    assert!(String::from_utf8_lossy(&recovered.stdout).contains("already_merged"));
}

#[test]
fn an_unreadable_enqueue_does_not_prevent_other_entries_from_being_reconciled() {
    let (w, head) = ready();
    red(&w);
    w.github("entry", json!({"id":"ENTRY"}));
    git(
        &w.base.join("hub.git"),
        &[
            "update-ref",
            "refs/langspan/queue/6d61696e/enqueue/8/pending",
            &head,
        ],
    );
    let out = workflow(&w, "watch");
    assert!(!out.status.success());
    let log = String::from_utf8_lossy(&out.stdout);
    assert!(
        log.contains("stopping") && log.contains("confirmed_absent"),
        "{log}"
    );
    assert!(!log.contains("hold_effective"), "{log}");
}

#[test]
fn outstanding_admission_keeps_an_empty_queue_stopping_until_the_entry_is_reconciled() {
    let (w, head) = ready();
    red(&w);
    let intent = "refs/langspan/queue/6d61696e/enqueue/7/attempt1";
    git(&w.base.join("hub.git"), &["update-ref", intent, &head]);
    let before = workflow(&w, "watch");
    let log = String::from_utf8_lossy(&before.stdout);
    assert!(
        log.contains("outstanding_enqueue") && !log.contains("hold_effective"),
        "{log}"
    );
    w.github("entry", json!({"id":"ENTRY"}));
    git(
        &w.base.join("hub.git"),
        &["update-ref", "-d", intent, &head],
    );
    let after = workflow(&w, "watch");
    ok(&after);
    let log = String::from_utf8_lossy(&after.stdout);
    assert!(
        log.contains("confirmed_absent") && !log.contains("hold_effective"),
        "{log}"
    );
    assert!(log.contains("admission_unconfirmed"), "{log}");
    w.github("open", json!([]));
    let closed = workflow(&w, "watch");
    ok(&closed);
    assert!(String::from_utf8_lossy(&closed.stdout).contains("hold_effective"));
}

#[test]
fn moving_the_queued_head_or_base_invalidates_the_checked_group() {
    for move_base in [false, true] {
        let (w, head) = ready();
        let hub = w.base.join("hub.git");
        let base = git(&hub, &["rev-parse", "main"]);
        let branch = format!("refs/heads/promote/{}", &head[..12]);
        git(&hub, &["update-ref", &branch, &head]);
        let (code, queued) = w.promote(&["--merge"]);
        assert_eq!(code, 0, "{queued}");
        ok(&workflow(&w, "check"));
        let reason = if move_base {
            git(&hub, &["update-ref", "refs/heads/main", &head, base.trim()]);
            "merge group base moved"
        } else {
            let mut pull: Value =
                serde_json::from_slice(&fs::read(w.base.join("bin/open.json")).unwrap()).unwrap();
            git(&hub, &["update-ref", &branch, base.trim(), &head]);
            pull[0]["headRefOid"] = json!(base.trim());
            w.github("open", pull);
            "queue tree differs from the verified snapshot"
        };
        let refused = workflow(&w, "check");
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains(reason),
            "{refused:?}"
        );
    }
}
