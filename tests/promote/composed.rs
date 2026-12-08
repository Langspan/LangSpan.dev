use super::*;
use std::path::Path;

#[path = "followed_push.rs"]
mod followed_push;

const FOLLOW_POLL: &[(&str, &str)] = &[("LANGSPAN_TEST_FOLLOW_POLL_MS", "2000")];

fn record(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn assert_process(w: &World, pid: u32, arguments: &str) {
    let parent = Command::new("ps")
        .args(["-ww", "-p", &pid.to_string(), "-o", "command="])
        .output()
        .unwrap();
    ok(&parent);
    let command = String::from_utf8(parent.stdout).unwrap();
    let program = w.command(&[]);
    let executable = program.get_program().to_str().unwrap();
    assert!(
        command
            .trim_start()
            .strip_prefix(executable)
            .is_some_and(|args| args.starts_with(' ') && args.contains(arguments)),
        "{command}"
    );
    println!("pid={pid} {}", command.trim());
}

fn restart_after_acceptance(w: &World, state: &Path, daemon: &mut support::Owned) -> u64 {
    let server = w.base.join("bin");
    support::wait_until(
        "enqueue accepted before reply loss",
        Duration::from_secs(95),
        || server.join("interrupted.json").exists(),
    );
    let interrupted = record(&server.join("interrupted.json"));
    assert_eq!(interrupted["recovery"]["remaining_hosted_runs"], 8);
    assert_eq!(interrupted["state"], "reconciling");
    assert_eq!(interrupted.get("next_check_at_ms"), Some(&Value::Null));
    let pid: u32 = serde_json::from_value(record(&server.join("request-parent.json"))).unwrap();
    if pid == daemon.id() {
        assert_eq!(interrupted["actor"], "supervisor");
        assert_process(w, pid, "daemon --state-dir");
        daemon.stop();
    } else {
        assert_eq!(interrupted["actor"], "follower");
        assert_process(w, pid, "promote --follow");
        daemon.stop();
        ok(&Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .output()
            .unwrap());
    }
    support::release_fixture(&server.join("replay.sock"));
    *daemon = registered_coordinator(w, state);
    assert_process(w, daemon.id(), "daemon --state-dir");
    interrupted["recovery"]["attempts"].as_u64().unwrap() + 1
}

fn automatic_promotion(w: &World) -> String {
    let work = w.work();
    let config = json!({"version":1,"onto":"trunk","gate":["true"],"snapshot":true,"promote":true});
    fs::write(work.join(".langspan/land.json"), config.to_string()).unwrap();
    let base = w.commit("policy.txt", "chore: enable automatic promotion");
    git(&work, &["push", "-q", "origin", "HEAD:main", "HEAD:trunk"]);
    git(&work, &["config", "user.name", "Dev"]);
    git(&work, &["config", "user.email", "dev@example.invalid"]);
    base
}

fn hold_follower_lock(state: &Path, work: &Path) -> fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    let key: String = work
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let parent = state.join("promote-follow");
    support::private_dir(&parent);
    let journal = parent.join(key);
    support::private_dir(&journal);
    let lock = fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(journal.join("lock"))
        .unwrap();
    lock.lock().unwrap();
    lock
}

fn due_supervisor_poll(journal: &Path) -> fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    let lock = fs::File::open(journal.join("lock")).unwrap();
    lock.lock().unwrap();
    let path = journal.join("state.json");
    let mut row = record(&path);
    assert_eq!(row["actor"], "supervisor", "{row}");
    let delay = row["next_check_at_ms"].as_u64().unwrap() - row["at_ms"].as_u64().unwrap();
    match row["state"].as_str() {
        Some("waiting") => assert_eq!(delay, 60_000),
        Some("holding") => assert!((1..=60_000).contains(&delay)),
        _ => panic!("unexpected supervised poll: {row}"),
    }
    row["next_check_at_ms"] = json!(0);
    let due = path.with_extension("due");
    let file = fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&due)
        .unwrap();
    serde_json::to_writer(file, &row).unwrap();
    fs::rename(due, path).unwrap();
    lock
}

fn archived_decision(
    journal: &Path,
    description: &str,
    limit: Duration,
    matches: impl Fn(&Value) -> bool,
) -> Value {
    support::wait_for(description, limit, || {
        for run in fs::read_dir(journal.join("runs")).unwrap() {
            let path = run.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let row = record(&path);
                if row["state"] != "reconciling" && matches(&row) {
                    return Ok(row);
                }
            }
        }
        Err(record(&journal.join("state.json"))["reason"].to_string())
    })
}

enum Enqueue {
    Acknowledged,
    LostReply,
    LostReplyAfterHandoff,
}

fn composed(enqueue: Enqueue) {
    let w = enforced();
    let work = w.work();
    let hub = w.base.join("hub.git");
    let server = w.base.join("bin");
    let checks = queue_rules(&w);
    let base = automatic_promotion(&w);
    let mine = w.commit("delivery.txt", "feat: deliver the submitted change");
    let tree = git(&work, &["rev-parse", "HEAD^{tree}"]);
    let snapshot_refs = || {
        git(
            &hub,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads/promote/",
            ],
        )
    };
    assert!(snapshot_refs().is_empty());
    assert_eq!(record(&server.join("open.json")), json!([]));
    let state = w.base.join("state");
    support::private_dir(&state);
    let _followers = support::Followers(state.clone());
    let force_handoff = matches!(enqueue, Enqueue::LostReplyAfterHandoff);
    let lose_reply = !matches!(enqueue, Enqueue::Acknowledged);
    let handoff = force_handoff.then(|| hold_follower_lock(&state, &work));
    let poll = if force_handoff { &[][..] } else { FOLLOW_POLL };
    let mut daemon = registered_coordinator_with(&w, &state, poll);
    if lose_reply {
        w.github("interrupt", json!("after enqueue"));
    }
    let landed = land(&w, &state, &mine, poll);
    assert_eq!(landed["landing"]["result"], "landed", "{landed}");
    let journal = Path::new(landed["promotion"]["following"]["log"].as_str().unwrap())
        .parent()
        .unwrap();
    if let Some(lock) = handoff {
        support::wait_until(
            "submitted follower handed off",
            Duration::from_secs(30),
            || {
                fs::read(journal.join("follow.log"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                    .is_some_and(|v| v["handed_over"] == true)
            },
        );
        drop(lock);
    }
    let head = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    let mut prs = support::wait_for("snapshot PR opened", Duration::from_secs(105), || {
        let prs = record(&server.join("open.json"));
        (!prs.as_array().unwrap().is_empty())
            .then_some(prs)
            .ok_or_else(|| "no PR".to_owned())
    });
    let policies = fs::read_dir(state.join("promotion-proof")).unwrap();
    let policy_tree = git(&hub, &["rev-parse", &format!("{base}^{{tree}}")]);
    assert!(policies.map(Result::unwrap).any(|file| {
        fs::read(file.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|proof| {
                proof["result"] == "passed"
                    && proof["base"] == base
                    && proof["head"] == head
                    && proof["tree"] == tree.trim()
                    && proof["policy"] == policy_tree.trim()
            })
    }));
    assert_eq!(prs.as_array().unwrap().len(), 1);
    assert_eq!(prs[0]["headRefOid"], head);
    assert_eq!(snapshot_refs().trim(), head);
    assert_eq!(prs[0]["headRefName"], format!("promote/{}", &head[..12]));
    assert_eq!(prs[0]["statusCheckRollup"], json!([]));
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 0);
    prs[0]["statusCheckRollup"] =
        json!(checks.map(|name| json!({"name":name,"status":"COMPLETED","conclusion":"SUCCESS"})));
    let poll = force_handoff.then(|| due_supervisor_poll(journal));
    w.github("approved", prs);
    fs::rename(server.join("approved.json"), server.join("open.json")).unwrap();
    drop(poll);
    let recovery_attempt = lose_reply.then(|| restart_after_acceptance(&w, &state, &mut daemon));
    let queued = archived_decision(
        journal,
        "accepted queue membership recorded",
        Duration::from_secs(95),
        |row| match recovery_attempt {
            Some(n) => row["recovery"]["attempts"] == n,
            None => row["state"] == "waiting" && row["recovery"]["queue_entry_id"] == "ENTRY",
        },
    );
    if recovery_attempt.is_some() {
        assert_eq!(queued["actor"], "supervisor", "{queued}");
    }
    assert_eq!(queued["state"], "waiting", "{queued}");
    assert_eq!(queued["recovery"]["queue_entry_id"], "ENTRY", "{queued}");
    assert_eq!(queued["recovery"]["remaining_hosted_runs"], 8);
    assert_eq!(git(&hub, &["rev-parse", "main"]).trim(), base);
    git(
        &work,
        &[
            "fetch",
            "-q",
            "origin",
            "refs/heads/group:refs/remotes/origin/group",
        ],
    );
    ok(&workflow(&w, "check"));
    let poll = lose_reply.then(|| due_supervisor_poll(journal));
    ok(&Command::new(server.join("gh"))
        .arg("finish")
        .output()
        .unwrap());
    drop(poll);
    let end = archived_decision(
        journal,
        "promotion synchronised",
        Duration::from_secs(105),
        |row| row["state"] == "synchronised",
    );
    let actor = end["actor"].as_str().unwrap();
    if lose_reply {
        assert_eq!(actor, "supervisor");
    } else {
        assert!(matches!(actor, "supervisor" | "follower"));
    }
    println!("final journal {end}");
    assert_eq!(end["terminal"], true);
    assert_eq!(end["next_check_at_ms"], Value::Null);
    assert_eq!(record(&journal.join("state.json")), end);
    let archived = journal
        .join("runs")
        .join(format!("{}.json", end["run_id"].as_str().unwrap()));
    assert_eq!(record(&archived), end);
    let accepted: Vec<_> = fs::read_dir(journal.join("accepted"))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(accepted.len(), 1);
    let obligation = record(&accepted[0].path());
    assert_eq!(queued["deadline_ms"], obligation["deadline_ms"]);
    assert_eq!(end["recovery"]["push_key"], obligation["push_key"]);
    assert_eq!(end["deadline_ms"], obligation["deadline_ms"]);
    assert_eq!(end["recovery"]["remaining_hosted_runs"], 6);
    git(&hub, &["merge-base", "--is-ancestor", "main", "trunk"]);
    assert_eq!(fs::read_dir(journal.join("pending")).unwrap().count(), 0);
    assert_eq!(record(&server.join("enqueue-count.json")), 1);
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 1);
    assert_eq!(
        requests(&w)
            .iter()
            .filter(|a| a.iter().take(2).map(String::as_str).eq(["pr", "create"]))
            .count(),
        1
    );
    assert_eq!(git(&hub, &["rev-parse", "main^{tree}"]), tree);
    assert_eq!(
        git(&hub, &["show", "-s", "--format=%P", "main"]).trim(),
        format!("{base} {head}")
    );
    println!(
        "actor={actor} executable={} daemon={} policy={} push={} deadline={} tree={} parents={base} {head} state={}",
        w.command(&[]).get_program().to_string_lossy(),
        daemon.id(),
        git(
            &hub,
            &["rev-parse", &format!("{base}:.langspan/promotion.json")]
        )
        .trim(),
        obligation["push_key"],
        end["deadline_ms"],
        tree.trim(),
        end["state"]
    );
}

fn land(w: &World, state: &Path, commit: &str, env: &[(&str, &str)]) -> Value {
    let out = w
        .command(&[
            "--state-dir",
            state.to_str().unwrap(),
            "land",
            commit,
            "--session",
            "submitter",
            "--json",
        ])
        .env(
            "LANGSPAN_PROMOTION_BUDGET",
            r#"{"remaining_hosted_runs":20,"costs":{"push":2,"open":3,"enqueue":7,"edit":0}}"#,
        )
        .env("LANGSPAN_TEST_FOLLOWER_IN_CALLER_GROUP", "1")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    ok(&out);
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn slow_accepted_landing_reaches_a_verified_merge() {
    composed(Enqueue::Acknowledged);
}

#[test]
fn slow_accepted_landing_recovers_the_lost_enqueue_reply() {
    composed(Enqueue::LostReply);
}

#[test]
fn supervisor_recovers_a_lost_enqueue_reply_after_the_submitted_follower_hands_off() {
    composed(Enqueue::LostReplyAfterHandoff);
}
