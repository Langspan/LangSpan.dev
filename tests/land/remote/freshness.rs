use super::*;

fn hub_publication(hub: &Path, participant: &str) -> Option<Value> {
    let output = Process::new("git")
        .arg("-C")
        .arg(hub)
        .args([
            "show",
            &format!("refs/langspan/peers/{participant}:state.json"),
        ])
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| serde_json::from_slice::<Value>(&output.stdout).unwrap()["publication"].clone())
}

fn names_in_current_generation(state: &Value) -> Vec<String> {
    peers(state)
        .iter()
        .filter(|peer| peer["generation"] == state["generation"])
        .filter_map(|peer| peer["publication"]["name"].as_str().map(str::to_owned))
        .collect()
}

fn published_completed_edit(publication: &Value, file: &str) -> bool {
    publication["work"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|work| {
            work["recent"]
                .as_array()
                .is_some_and(|paths| paths.iter().any(|p| p == file))
                && work["editing"]
                    .as_array()
                    .is_some_and(|paths| paths.iter().all(|p| p != file))
        })
}

#[test]
fn a_recent_write_with_a_live_editing_lease_is_not_a_completed_publication() {
    let file = "src/api.rs";
    let publication = |editing: Value| json!({"work": [{"recent": [file], "editing": editing}]});
    assert!(!published_completed_edit(&publication(json!([file])), file));
    assert!(published_completed_edit(&publication(json!([])), file));
}

pub(super) fn edit_and_wait_for_the_publish_pass(
    w: &World,
    developer: &Developer,
    session: &str,
    file: &str,
) {
    let call = file.replace(['/', '.'], "-");
    assert_eq!(developer.edits(session, &call, file, "t"), "admitted");
    let participant = developer.participant();
    support::wait_until(
        &format!("{}'s publication after completing {file}", developer.name),
        WAIT,
        || {
            hub_publication(&w.hub(), &participant)
                .is_some_and(|publication| published_completed_edit(&publication, file))
        },
    );
}

fn join(developer: &Developer, name: &str, request: &str) {
    let root = developer.clone.to_str().unwrap().to_owned();
    developer.enable(name, &["--root", &root], request);
}

fn assert_not_briefed_about_alice(developer: &Developer, session: &str) {
    let context = developer.briefing(session).unwrap_or_default();
    assert!(
        !context.contains("\"Alice\""),
        "{} was briefed about an abandoned publication:\n{context}",
        developer.name
    );
}

#[test]
fn a_new_receiver_does_not_show_a_publication_it_has_never_seen_advance() {
    let mut w = World::new();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    w.alice.stop();

    join(&w.bob, "Bob", "en-b");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/one.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/two.rs");

    let state = w.bob.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");
    assert_not_briefed_about_alice(&w.bob, "bob-1");
}

#[test]
fn a_publication_shown_after_its_sequence_advances_while_the_receiver_watches() {
    let w = World::new();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    join(&w.bob, "Bob", "en-b");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/one.rs");
    let state = w.bob.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");

    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/later.rs");
    let state = w
        .bob
        .wait_for("Alice after her sequence advanced", |state| {
            recent_of(state).contains(&"src/later.rs".to_owned())
        });
    assert_eq!(names_in_current_generation(&state), ["Alice"]);
    assert_eq!(peers(&state)[0]["generation"], state["generation"]);
    let context = w.bob.briefing("bob-1").expect("a briefing naming Alice");
    assert!(context.contains("\"Alice\""), "{context}");
    assert!(context.contains("last heard"), "{context}");
}

#[test]
fn a_restarted_receiver_does_not_revive_an_abandoned_publication() {
    let mut w = World::new();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    join(&w.bob, "Bob", "en-b");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/one.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/later.rs");
    w.bob
        .wait_for("Alice after her sequence advanced", |state| {
            names_in_current_generation(state) == ["Alice"]
        });
    w.alice.stop();

    w.bob.stop();
    w.bob.start();
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/two.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/three.rs");

    let state = w.bob.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");
    assert_not_briefed_about_alice(&w.bob, "bob-1");
}

#[test]
fn an_advance_made_while_the_receiver_was_stopped_is_not_shown_after_its_restart() {
    let mut w = World::new();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    join(&w.bob, "Bob", "en-b");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/one.rs");
    w.bob.stop();

    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/while-bob-was-down.rs");
    stop_after_last_push_recorded(&mut w, |w| &mut w.alice);
    w.bob.start();
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/two.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/three.rs");

    let state = w.bob.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");
    assert_not_briefed_about_alice(&w.bob, "bob-1");

    w.alice.start();
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-2", "src/after-bob-restarted.rs");
    let state = w
        .bob
        .wait_for("Alice after she advanced while Bob ran", |state| {
            recent_of(state).contains(&"src/after-bob-restarted.rs".to_owned())
        });
    assert_eq!(names_in_current_generation(&state), ["Alice"]);
}

fn stop_after_last_push_recorded(w: &mut World, developer: fn(&mut World) -> &mut Developer) {
    let hub = w.hub();
    let developer = developer(w);
    let pushed = hub_publication(&hub, &developer.participant()).unwrap()["sequence"].clone();
    developer.wait_for("the pushed sequence recorded as published", |state| {
        state["remote_links"]["app"]["sequence"] == pushed
    });
    developer.stop();
}

#[test]
fn an_advance_made_while_sharing_was_off_is_not_shown_after_enabling_again() {
    let mut w = World::new();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    join(&w.bob, "Bob", "en-b");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/one.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/later.rs");
    w.bob
        .wait_for("Alice after her sequence advanced", |state| {
            names_in_current_generation(state) == ["Alice"]
        });

    let (code, text) = w
        .bob
        .cli(&["remote", "disable", "app", "--request-id", "dis-b"]);
    assert_eq!(code, 0, "{text}");
    w.bob.wait_for("Bob's withdrawal", |state| {
        state["remote_links"]["app"]["withdrawn"] == true
    });
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/while-bob-was-off.rs");
    stop_after_last_push_recorded(&mut w, |w| &mut w.alice);

    join(&w.bob, "Bob", "en-b2");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/two.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/three.rs");

    let state = w.bob.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");
    assert_not_briefed_about_alice(&w.bob, "bob-1");
}

#[test]
fn disabling_and_enabling_again_during_a_fetch_backoff_still_resets_the_baseline() {
    let mut w = World::new();
    let hold = w.base.join("bob-waits-out-a-backoff");
    w.bob.stop();
    w.bob.env.push((
        "LANGSPAN_TEST_BACK_OFF_ONLY_WHILE_THIS_FILE_EXISTS",
        hold.clone(),
    ));
    w.bob.start();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    join(&w.bob, "Bob", "en-b");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/one.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/later.rs");
    w.bob
        .wait_for("Alice after her sequence advanced", |state| {
            names_in_current_generation(state) == ["Alice"]
        });

    git(
        &w.bob.clone,
        &["config", "remote.origin.uploadpack", "false"],
    );
    w.bob
        .wait_for_log("Bob's fetch backing off for 30 s", |log| {
            log.contains("\"retry_in_ms\":30000")
        });
    fs::write(&hold, "").unwrap();
    git(
        &w.bob.clone,
        &["config", "--unset", "remote.origin.uploadpack"],
    );
    let (code, text) = w
        .bob
        .cli(&["remote", "disable", "app", "--request-id", "dis-b"]);
    assert_eq!(code, 0, "{text}");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/while-bob-was-off.rs");
    stop_after_last_push_recorded(&mut w, |w| &mut w.alice);
    join(&w.bob, "Bob", "en-b2");
    assert_eq!(
        w.bob.status()["remote_links"]["app"]["withdrawn"],
        false,
        "the re-enable landed inside the backoff, before any withdrawal pass"
    );
    fs::remove_file(&hold).unwrap();

    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/two.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.bob, "bob-1", "src/three.rs");

    let state = w.bob.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");
    assert_not_briefed_about_alice(&w.bob, "bob-1");
}

#[test]
fn a_machine_whose_participant_changed_is_not_briefed_about_its_old_one() {
    let mut w = World::new();
    join(&w.alice, "Alice", "en-a");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/api.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-1", "src/more.rs");
    let old = w.alice.participant();
    w.alice.stop();
    fs::rename(&w.alice.state, w.base.join("alice-state-old")).unwrap();

    w.alice.start();
    join(&w.alice, "Alice", "en-a2");
    assert_ne!(w.alice.participant(), old);
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-2", "src/one.rs");
    edit_and_wait_for_the_publish_pass(&w, &w.alice, "alice-2", "src/two.rs");

    let state = w.alice.status();
    assert!(names_in_current_generation(&state).is_empty(), "{state:#}");
    assert_not_briefed_about_alice(&w.alice, "alice-2");
}
