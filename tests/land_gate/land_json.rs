use super::*;

fn publish(w: &World, config: &str) {
    let work = w.work();
    fs::write(work.join(".langspan/land.json"), config).unwrap();
    git(&work, &["add", ".langspan/land.json"]);
    git(
        &work,
        &["commit", "-q", "-m", "land.json from a later release"],
    );
    git(&work, &["push", "-q", "origin", "trunk"]);
}

#[test]
fn a_land_json_key_this_build_does_not_know_is_ignored_with_a_warning_and_the_landing_goes_ahead() {
    let w = World::new();
    publish(
        &w,
        r#"{"version": 1, "onto": "trunk", "gate": ["sh", "gate.sh"], "from_the_future": {"nested": [1, 2]}}"#,
    );
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let landed = w.land_cli(&["land", &mine], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    assert!(said.contains("LANDED "), "{said}");
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
    let warning = String::from_utf8_lossy(&landed.stderr);
    assert!(
        warning.contains(r#""level":"warn""#)
            && warning.contains("from_the_future")
            && warning.contains("does not read"),
        "{said}"
    );
}

#[test]
fn a_land_json_that_requires_a_newer_release_is_refused_naming_the_release_to_install() {
    let w = World::new();
    publish(
        &w,
        r#"{"version": 1, "requires": "999.0.0", "onto": "trunk", "gate": ["sh", "gate.sh"], "protected": ["gate.sh"]}"#,
    );
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let refused = w.land_cli(&["land", &mine], &[]);
    let said = text(&refused);
    assert!(!refused.status.success(), "{said}");
    assert!(
        said.contains("requires LangSpan 999.0.0 or later")
            && said.contains("install LangSpan 999.0.0 or later"),
        "{said}"
    );
    assert_eq!(w.hub_file("mine.txt"), None, "nothing lands");
}

#[test]
fn a_misspelt_land_json_key_is_refused_naming_the_key_it_resembles() {
    let w = World::new();
    publish(
        &w,
        r#"{"version": 1, "requries": "999.0.0", "onto": "trunk", "gate": ["sh", "gate.sh"]}"#,
    );
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let refused = w.land_cli(&["land", &mine], &[]);
    let said = text(&refused);
    assert!(!refused.status.success(), "{said}");
    assert!(
        said.contains(r#"has key \"requries\"; did you mean `requires`? Fix the key at HEAD"#),
        "{said}"
    );
    assert_eq!(w.hub_file("mine.txt"), None, "nothing lands");
}

#[test]
fn a_land_json_that_requires_this_release_or_an_older_one_lands() {
    let w = World::new();
    let config = format!(
        r#"{{"version": 1, "requires": "{}", "onto": "trunk", "gate": ["sh", "gate.sh"]}}"#,
        env!("CARGO_PKG_VERSION")
    );
    publish(&w, &config);
    let mine = w.commit("Alice", "mine.txt", "mine\n");
    let landed = w.land_cli(&["land", &mine], &[]);
    assert_eq!(landed.status.code(), Some(0), "{}", text(&landed));
    assert_eq!(w.hub_file("mine.txt").as_deref(), Some("mine\n"));
}
