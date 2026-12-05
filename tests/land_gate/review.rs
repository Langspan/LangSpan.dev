use super::*;

fn worker_commit(w: &World, session: &str, file: &str) -> String {
    let root = w.work();
    fs::write(root.join(file), file).unwrap();
    let made = w
        .command(
            &["commit", "--mine", "-m", file, "--session", session, file],
            &[],
        )
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", text(&made));
    git(&root, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn handoff(w: &World, tip: &str) -> Output {
    w.land_cli(
        &[
            "review",
            "handoff",
            "--summary",
            "Reviewed",
            "--rev",
            tip,
            "--submit",
            "--json",
        ],
        &[],
    )
}

#[test]
fn reviewed_range_lands_three_commits_in_order_with_one_receipt() {
    let w = World::new();
    git(&w.work(), &["checkout", "-qb", "worker"]);
    let commits = ["one", "two", "three"].map(|name| worker_commit(&w, "s1", name));
    git(&w.work(), &["checkout", "-q", "trunk"]);
    let output = handoff(&w, &commits[2]);
    assert!(output.status.success(), "{}", text(&output));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    let r = terminal(Path::new(reply["receipt"].as_str().unwrap()));
    assert_eq!(r["commits"], serde_json::json!(commits));
    assert_eq!(r["result"], "landed", "{r}");
    let log = git(&w.hub(), &["log", "--reverse", "--format=%s", "trunk"]);
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        ["base", "one", "two", "three"]
    );
    assert_eq!(w.hub_file("one").as_deref(), Some("one"));
    assert_eq!(w.hub_file("two").as_deref(), Some("two"));
    assert_eq!(w.hub_file("three").as_deref(), Some("three"));
    assert_eq!(
        fs::read_dir(w.base.join("state/land-submissions/app"))
            .unwrap()
            .count(),
        1
    );
}

fn assert_refused(w: &World, tip: &str) {
    let base = w.hub_trunk();
    let result = handoff(w, tip);
    let message = text(&result);
    assert!(!result.status.success(), "{message}");
    assert!(
        message.contains("langspan land")
            && message.contains("--submit")
            && message.contains("--session"),
        "{message}"
    );
    assert_eq!(base, w.hub_trunk());
    assert!(!w.base.join("state/land-submissions/app").exists());
}

#[test]
fn reviewed_range_refuses_another_sessions_commit_with_the_same_git_author() {
    let w = World::new();
    worker_commit(&w, "s1", "one");
    worker_commit(&w, "s10", "two");
    assert_refused(&w, &worker_commit(&w, "s1", "three"));
}

#[test]
fn reviewed_range_refuses_unattributed_ancestors() {
    let w = World::new();
    w.commit("Dev", "one", "one");
    assert_refused(&w, &worker_commit(&w, "s1", "two"));
}

#[test]
fn reviewed_range_refuses_a_merge_below_the_tip() {
    let w = World::new();
    git(&w.work(), &["checkout", "-qb", "side"]);
    worker_commit(&w, "s1", "side");
    git(&w.work(), &["checkout", "-q", "trunk"]);
    worker_commit(&w, "s1", "one");
    git(&w.work(), &["merge", "-q", "--no-edit", "side"]);
    assert_refused(&w, &worker_commit(&w, "s1", "two"));
}
