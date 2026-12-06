use super::*;
use std::path::Path;

#[path = "followed_push.rs"]
mod followed_push;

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

fn restart_after_acceptance(w: &World, state: &Path, daemon: &mut support::Owned) {
    let server = w.base.join("bin");
    support::wait_until(
        "enqueue accepted before reply loss",
        Duration::from_secs(95),
        || server.join("interrupted.json").exists(),
    );
    let interrupted = record(&server.join("interrupted.json"));
    assert_eq!(interrupted["recovery"]["remaining_hosted_runs"], 8);
    let pid: u32 = serde_json::from_value(record(&server.join("request-parent.json"))).unwrap();
    assert_process(w, pid, "promote --follow");
    daemon.stop();
    ok(&Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .output()
        .unwrap());
    support::release_fixture(&server.join("replay.sock"));
    *daemon = registered_coordinator(w, state);
    assert_process(w, daemon.id(), "daemon --state-dir");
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

fn composed(lose_reply: bool) {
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
    let mut daemon = registered_coordinator(&w, &state);
    if lose_reply {
        w.github("interrupt", json!("after enqueue"));
    }
    let landed = land(&w, &state, &mine);
    assert_eq!(landed["landing"]["result"], "landed", "{landed}");
    let journal = Path::new(landed["promotion"]["following"]["log"].as_str().unwrap())
        .parent()
        .unwrap();
    let head = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    let opened = wait_decision(&state, "follower", "waiting");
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
    let mut prs = record(&server.join("open.json"));
    assert_eq!(prs.as_array().unwrap().len(), 1, "{opened}");
    assert_eq!(prs[0]["headRefOid"], head);
    assert_eq!(snapshot_refs().trim(), head);
    assert_eq!(prs[0]["headRefName"], format!("promote/{}", &head[..12]));
    assert_eq!(prs[0]["statusCheckRollup"], json!([]));
    assert_eq!(effects(&w, "enqueuePullRequest(input"), 0);
    prs[0]["statusCheckRollup"] =
        json!(checks.map(|name| json!({"name":name,"status":"COMPLETED","conclusion":"SUCCESS"})));
    w.github("open", prs);
    let actor = if lose_reply {
        restart_after_acceptance(&w, &state, &mut daemon);
        "supervisor"
    } else {
        "follower"
    };
    support::wait_for(
        "accepted queue membership recorded",
        Duration::from_secs(95),
        || {
            let row = record(&journal.join("state.json"));
            if row["actor"] == actor
                && row["state"] == "waiting"
                && row["recovery"]["queue_entry_id"] == "ENTRY"
            {
                Ok(())
            } else {
                Err(row["reason"].to_string())
            }
        },
    );
    let queued = record(&journal.join("state.json"));
    assert_eq!(queued["recovery"]["remaining_hosted_runs"], 8);
    assert_eq!(queued["deadline_ms"], opened["deadline_ms"]);
    if lose_reply {
        let interrupted = record(&server.join("interrupted.json"));
        assert_eq!(
            queued["recovery"]["attempts"].as_u64().unwrap(),
            interrupted["recovery"]["attempts"].as_u64().unwrap() + 1
        );
    }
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
    ok(&Command::new(server.join("gh"))
        .arg("finish")
        .output()
        .unwrap());
    let end = wait_decision(&state, actor, "synchronised");
    println!("final journal {end}");
    assert_eq!(end["terminal"], true);
    assert_eq!(end["next_check_at_ms"], Value::Null);
    let archived = journal
        .join("runs")
        .join(format!("{}.json", end["run_id"].as_str().unwrap()));
    support::wait_until(
        "terminal run receipt persisted",
        Duration::from_secs(5),
        || record(&archived) == end,
    );
    let accepted: Vec<_> = fs::read_dir(journal.join("accepted"))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(accepted.len(), 1);
    let obligation = record(&accepted[0].path());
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

fn land(w: &World, state: &Path, commit: &str) -> Value {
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
        .output()
        .unwrap();
    ok(&out);
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn slow_accepted_landing_reaches_a_verified_merge() {
    composed(false);
}

#[test]
fn slow_accepted_landing_recovers_the_lost_enqueue_reply() {
    composed(true);
}
