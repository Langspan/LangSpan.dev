/// The hook, `commit` and `land` as setup leaves them: a first session
/// registers itself, and its commit reaches the shared branch.
#[test]
fn a_first_session_after_setup_lands_its_commit() {
    let base = Base::new();
    let work = base.0.join("work");
    fs::create_dir(&work).unwrap();
    let hub = base.0.join("hub.git");
    support::git(&base.0, &["init", "--bare", "-qb", "main", "hub.git"]);
    support::git(&work, &["init", "-qb", "main"]);
    support::git(&work, &["remote", "add", "origin", hub.to_str().unwrap()]);
    fs::create_dir(work.join(".langspan")).unwrap();
    fs::write(
        work.join(".langspan/land.json"),
        r#"{"version":1,"onto":"main","gate":["git","diff","--exit-code"]}"#,
    )
    .unwrap();
    support::git(&work, &["add", "."]);
    support::git(&work, &["commit", "-qm", "landing policy"]);
    support::git(&work, &["push", "-qu", "origin", "main"]);
    fs::create_dir_all(base.home().join(".local/state")).unwrap();
    let _daemon = support::coordinator(&base.home().join(".local/state/langspan"));
    set_up(&base);
    let settings = fs::read(base.home().join(".claude/settings.json")).unwrap();
    let settings: serde_json::Value = serde_json::from_slice(&settings).unwrap();
    let start = &settings["hooks"]["SessionStart"][0]["hooks"][0]["command"];
    let id = "e71b63e0-3a9d-4dd8-bc1b-3bf1c99c00d0";
    let event = json!({"session_id": id, "transcript_path": "/dev/null", "cwd": work,
        "hook_event_name": "SessionStart", "source": "startup"});
    let script = r#"set -eu
printf '%s' "$EVENT" | sh -c "$START"
"$LANGSPAN" brief "$SESSION" --request-id first-brief
printf 'first change\n' > first.txt
git add first.txt
git -c user.name=Agent -c user.email=agent@example.invalid commit -qm first
"$LANGSPAN" land "$(git rev-parse HEAD)" --session "$SESSION" --request-id first-land
"#;
    let mut agent = Process::new("/bin/sh");
    support::in_home(&mut agent, &base.home())
        .args(["-c", script])
        .env("EVENT", event.to_string())
        .env("START", start.as_str().unwrap())
        .env("LANGSPAN", env!("CARGO_BIN_EXE_langspan"))
        .env("SESSION", format!("claude-code.{id}"))
        .env("LANGSPAN_AUTOSTART", "off")
        .current_dir(&work);
    let out = support::run_step("first session and land", Duration::from_secs(30), agent);
    let shown = text(&out);
    assert!(out.status.success(), "{shown}");
    assert!(shown.contains(id) && shown.contains("LANDED"), "{shown}");
    let landed = support::git(&hub, &["show", "main:first.txt"]);
    assert_eq!(landed, "first change\n");
}
