use super::{Value, World, fs, git, json};

fn response(w: &World, name: &str, value: &Value) {
    fs::write(w.base.join("bin").join(name), value.to_string()).unwrap();
}

/// Record a red verdict, queue a landing, and promote a replacement tip.
/// The local checkout still has the queued commit for the ordinary gate to read.
fn merged_replacement() -> (World, String, Value, Value) {
    let w = World::new();
    let red = w.hub_trunk();
    let (_, result) = w.promotion(&red, "FAILURE");
    assert_eq!(result["line"]["verdict"], "red", "{result}");
    let tip = w.commit("fix.txt", "fix: repair the promotion");
    git(&w.work(), &["push", "origin", "trunk"]);
    let queued = w.commit("queued.txt", "feat: deferred change");
    let (code, held) = w.land(&queued);
    assert_eq!(code, 7, "{held}");
    git(
        &w.work(),
        &["push", "origin", &format!("{tip}:refs/heads/main")],
    );
    let pr = json!({"number":8,"mergedAt":"2026-12-02T13:30:02Z",
        "headRefOid":tip,"headRefName":format!("promote/{}", &tip[..12]),
        "baseRefName":"main","isCrossRepository":false,
        "headRepository":{"nameWithOwner":"acme/shop"},"mergeCommit":{"oid":tip}});
    let checks = json!({"headRefOid":tip,"statusCheckRollup":[
        {"name":"Linux","status":"COMPLETED","conclusion":"SUCCESS"}]});
    response(&w, "merged.json", &json!([pr]));
    response(&w, "open.json", &json!([]));
    response(&w, "checks.json", &checks);
    response(
        &w,
        "rules.json",
        &json!([{"type":"required_status_checks",
        "parameters":{"required_status_checks":[{"context":"Linux"}]}}]),
    );
    (w, tip, pr, checks)
}

#[test]
fn merged_promotion_reopens_its_exact_head_and_runs_the_deferred_gate() {
    let (w, tip, _, _) = merged_replacement();
    // A separate merge on main makes merge-back necessary. Its new trunk
    // commit has no promotion of its own: the receipt covers the old tip.
    git(&w.work(), &["checkout", "-q", "-B", "main", &tip]);
    w.commit("main.txt", "docs: work merged on main");
    git(&w.work(), &["push", "origin", "main"]);
    let (code, dry) = w.json(&["promote", "--dry-run"]);
    assert_eq!(code, 0, "{dry}");
    assert!(dry["line"].is_null(), "{dry}");
    assert_eq!(w.hub_trunk(), tip);
    let (code, report) = w.json(&["promote"]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["line"]["verdict"], "green", "{report}");
    let hub = w.base.join("hub.git");
    assert_eq!(
        git(&hub, &["show", "trunk:queued.txt"]).trim(),
        "feat: deferred change"
    );
    let (_, next) = w.json(&["promote"]);
    assert_eq!(next["merged_back"]["result"], "merged", "{next}");
    assert_eq!(
        git(&hub, &["show", "trunk:main.txt"]).trim(),
        "docs: work merged on main"
    );
}

#[test]
fn missing_or_ambiguous_promotion_evidence_leaves_the_deferred_landing_held() {
    let (w, tip, pr, checks) = merged_replacement();
    for (key, other) in [
        ("baseRefName", json!("dev")),
        ("headRefOid", json!(w.commit("other", "other"))),
        ("headRefName", json!("feature")),
        ("isCrossRepository", json!(true)),
        ("headRepository", json!({"nameWithOwner":"other/shop"})),
        (
            "mergeCommit",
            json!({"oid":git(&w.work(), &["rev-parse","HEAD"]).trim()}),
        ),
        ("mergedAt", Value::Null),
    ] {
        let mut bad = pr.clone();
        bad[key] = other;
        response(&w, "merged.json", &json!([bad]));
        let (_, report) = w.json(&["promote"]);
        assert!(report["line"].is_null(), "{key}: {report}");
        assert_eq!(w.hub_trunk(), tip, "{key}");
    }
    response(&w, "merged.json", &json!([pr, pr]));
    let (_, ambiguous) = w.json(&["promote"]);
    assert!(ambiguous["line"].is_null(), "{ambiguous}");
    response(&w, "merged.json", &json!([pr]));
    let mut stale = checks.clone();
    stale["headRefOid"] = json!(git(&w.work(), &["rev-parse", "HEAD"]).trim());
    let mut missing = checks.clone();
    missing["statusCheckRollup"] = json!([]);
    let mut failed = checks.clone();
    failed["statusCheckRollup"][0]["conclusion"] = json!("FAILURE");
    let mut duplicate = checks.clone();
    duplicate["statusCheckRollup"] = json!([
        checks["statusCheckRollup"][0],
        checks["statusCheckRollup"][0]
    ]);
    for evidence in [stale, missing, failed, duplicate] {
        response(&w, "checks.json", &evidence);
        let (_, report) = w.json(&["promote"]);
        assert!(report["line"].is_null(), "{evidence}: {report}");
        assert_eq!(w.hub_trunk(), tip);
    }
    response(&w, "checks.json", &checks);
    response(
        &w,
        "rules.json",
        &json!([{"type":"required_status_checks",
        "parameters":{"required_status_checks":[{"context":"Linux","integration_id":123}]}}]),
    );
    let (_, app_bound) = w.json(&["promote"]);
    assert!(app_bound["line"].is_null(), "{app_bound}");
    assert_eq!(w.hub_trunk(), tip);
    fs::remove_file(w.base.join("bin/rules.json")).unwrap();
    let (_, denied) = w.json(&["promote"]);
    assert!(denied["line"].is_null(), "{denied}");
    assert_eq!(w.hub_trunk(), tip);
}

#[test]
fn a_trunk_change_during_the_check_lookup_leaves_the_landing_queued() {
    let (w, tip, _, _) = merged_replacement();
    git(&w.work(), &["checkout", "-q", "-b", "racing", &tip]);
    let raced = w.commit("race.txt", "feat: concurrent landing");
    fs::write(w.base.join("bin/move-trunk"), &raced).unwrap();
    let (_, report) = w.json(&["promote"]);
    assert!(report["line"].is_null(), "{report}");
    assert_eq!(w.hub_trunk(), raced, "{report}");
    let (code, held) = w.land(&w.commit("another.txt", "feat: another landing"));
    assert_eq!(code, 7, "{held}");
    assert_eq!(held["landing"]["result"], "line_stopped", "{held}");
}

#[test]
fn p0_green_merge_before_a_merge_back_releases_the_older_red_landing() {
    let (w, promoted, _, mut checks) = merged_replacement();
    let mut first = checks["statusCheckRollup"][0].clone();
    first["detailsUrl"] = json!("https://github.com/acme/shop/actions/runs/42/job/123");
    let mut second = first.clone();
    second["detailsUrl"] = json!("https://github.com/acme/shop/actions/runs/43/job/456");
    checks["statusCheckRollup"] = json!([first, second]);
    response(&w, "checks.json", &checks);
    let work = w.work();
    let tree = git(&work, &["rev-parse", &format!("{promoted}^{{tree}}")]);
    let tip = git(
        &work,
        &[
            "commit-tree",
            tree.trim(),
            "-p",
            &promoted,
            "-m",
            "sync main",
        ],
    );
    git(
        &work,
        &[
            "push",
            "-q",
            "origin",
            &format!("{}:refs/heads/trunk", tip.trim()),
        ],
    );
    let (_, report) = w.json(&["promote"]);
    assert_eq!(report["line"]["verdict"], "green", "{report}");
    assert_ne!(w.hub_trunk(), tip.trim(), "deferred landing stayed held");
    let (code, result) = w.land(&w.commit("after.txt", "feat: ordinary landing"));
    assert_eq!(code, 0, "{result}");
}
