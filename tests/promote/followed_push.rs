use super::*;

#[test]
fn slow_original_follower_promotes_the_verified_repair() {
    promotes_the_verified_repair(false);
}

#[test]
fn supervisor_promotes_the_verified_repair_after_the_submitted_follower_hands_off() {
    promotes_the_verified_repair(true);
}

fn promotes_the_verified_repair(force_handoff: bool) {
    let w = enforced();
    let checks = queue_rules(&w);
    automatic_promotion(&w);
    let state = w.base.join("state");
    support::private_dir(&state);
    let _followers = support::Followers(state.clone());
    let handoff = force_handoff.then(|| hold_follower_lock(&state, &w.work()));
    let _daemon = registered_coordinator_with(&w, &state, FOLLOW_POLL);
    w.github("run", json!({"conclusion":"failure"}));
    let first = w.commit("delivery.txt", "feat: original change");
    let landed = land(&w, &state, &first, FOLLOW_POLL);
    assert_eq!(landed["landing"]["result"], "landed", "{landed}");
    let log = Path::new(landed["promotion"]["following"]["log"].as_str().unwrap());
    if let Some(lock) = handoff {
        support::wait_until(
            "submitted follower handed off",
            Duration::from_secs(30),
            || {
                fs::read(log)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                    .is_some_and(|v| v["handed_over"] == true)
            },
        );
        drop(lock);
    }
    let hub = w.base.join("hub.git");
    let pushed = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    let journal = log.with_file_name("state.json");
    let held = support::wait_for(
        "either actor records holding",
        Duration::from_secs(105),
        || {
            let row: Value =
                serde_json::from_slice(&fs::read(&journal).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            if row["state"] == "holding" {
                Ok(row)
            } else {
                Err(format!(
                    "{} {}: {}",
                    row["actor"], row["state"], row["reason"]
                ))
            }
        },
    );
    if force_handoff {
        assert_eq!(held["actor"], "supervisor", "{held}");
    }
    assert_eq!(held["recovery"]["pushed_oid"], pushed);
    let reason = held["reason"].as_str().unwrap();
    assert!(
        reason.contains(&pushed) && reason.contains("failure"),
        "{held}"
    );

    let fix = w.commit("delivery.txt", "fix: repair postsubmit");
    let repaired = land(&w, &state, &fix, FOLLOW_POLL);
    assert_eq!(repaired["landing"]["result"], "landed", "{repaired}");
    let repair = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    assert_ne!(pushed, repair);
    git(&hub, &["merge-base", "--is-ancestor", &pushed, &repair]);
    w.github("run", json!({}));

    let opened = support::wait_for(
        "the push's holder opens repair",
        Duration::from_secs(95),
        || {
            let row = record(&journal);
            if row["state"] == "waiting" {
                Ok(row)
            } else {
                Err(row["reason"].to_string())
            }
        },
    );
    let obligation = &held["recovery"]["push_key"];
    assert!(obligation.is_string(), "{held}");
    assert_eq!(opened["recovery"]["push_key"], *obligation, "{opened}");
    assert_eq!(opened["deadline_ms"], held["deadline_ms"]);
    let mut prs = record(&w.base.join("bin/open.json"));
    assert_eq!(prs[0]["headRefOid"], repair);
    prs[0]["statusCheckRollup"] =
        json!(checks.map(|name| json!({"name":name,"status":"COMPLETED","conclusion":"SUCCESS"})));
    w.github("open", prs);
    support::wait_until(
        "the holder enqueues repair",
        Duration::from_secs(95),
        || {
            let row = record(&journal);
            row["recovery"]["push_key"] == *obligation
                && row["recovery"]["queue_entry_id"] == "ENTRY"
        },
    );
    git(
        &w.work(),
        &["fetch", "-q", "origin", "group:refs/remotes/origin/group"],
    );
    ok(&workflow(&w, "check"));
    ok(&Command::new(w.base.join("bin/gh"))
        .arg("finish")
        .output()
        .unwrap());
    assert_eq!(git(&hub, &["rev-parse", "main^2"]).trim(), repair);
    let end = archived_decision(
        journal.parent().unwrap(),
        "the holder finishes",
        Duration::from_secs(95),
        |row| row["state"] == "synchronised" && row["recovery"]["push_key"] == *obligation,
    );
    assert_eq!(end["deadline_ms"], held["deadline_ms"], "{end}");
}
