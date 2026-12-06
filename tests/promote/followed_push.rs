use super::*;

#[test]
fn slow_original_follower_promotes_the_verified_repair() {
    let w = enforced();
    let checks = queue_rules(&w);
    automatic_promotion(&w);
    let state = w.base.join("state");
    support::private_dir(&state);
    let _daemon = registered_coordinator(&w, &state);
    w.github("run", json!({"conclusion":"failure"}));
    let first = w.commit("delivery.txt", "feat: original change");
    let landed = land(&w, &state, &first);
    assert_eq!(landed["landing"]["result"], "landed", "{landed}");
    let hub = w.base.join("hub.git");
    let pushed = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    let held = wait_decision(&state, "follower", "holding");
    assert_eq!(held["recovery"]["pushed_oid"], pushed);
    let reason = held["reason"].as_str().unwrap();
    assert!(
        reason.contains(&pushed) && reason.contains("failure"),
        "{held}"
    );

    let fix = w.commit("delivery.txt", "fix: repair postsubmit");
    let repaired = land(&w, &state, &fix);
    assert_eq!(repaired["landing"]["result"], "landed", "{repaired}");
    let repair = git(&hub, &["rev-parse", "trunk"]).trim().to_owned();
    assert_ne!(pushed, repair);
    git(&hub, &["merge-base", "--is-ancestor", &pushed, &repair]);
    w.github("run", json!({}));

    let journal = Path::new(landed["promotion"]["following"]["log"].as_str().unwrap())
        .with_file_name("state.json");
    let opened = support::wait_for(
        "original follower opens repair",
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
    assert_eq!(opened["run_id"], held["run_id"]);
    assert_eq!(opened["deadline_ms"], held["deadline_ms"]);
    let mut prs = record(&w.base.join("bin/open.json"));
    assert_eq!(prs[0]["headRefOid"], repair);
    prs[0]["statusCheckRollup"] =
        json!(checks.map(|name| json!({"name":name,"status":"COMPLETED","conclusion":"SUCCESS"})));
    w.github("open", prs);
    support::wait_until(
        "original follower enqueues repair",
        Duration::from_secs(95),
        || {
            let row = record(&journal);
            row["run_id"] == held["run_id"] && row["recovery"]["queue_entry_id"] == "ENTRY"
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
    let receipt = journal
        .with_file_name("runs")
        .join(format!("{}.json", held["run_id"].as_str().unwrap()));
    support::wait_until(
        "original follower finishes",
        Duration::from_secs(95),
        || record(&receipt)["state"] == "synchronised",
    );
}
