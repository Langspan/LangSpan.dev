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
        said.contains(r#"has key "requries"; did you mean `requires`? Fix the key at HEAD"#)
            && !said.contains(r#"{"level""#),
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

#[test]
fn a_landing_names_the_branch_it_pushed_to_when_the_bases_land_json_names_another() {
    let w = World::new();
    let work = w.work();
    git(&work, &["push", "-q", "origin", "trunk:main"]);
    let trunk = w.hub_trunk();
    let moved = r#"{"version": 1, "onto": "main", "gate": ["sh", "gate.sh"]}"#;
    let mine = w.commit("Alice", ".langspan/land.json", moved);
    let landed = w.land_cli(&["land", &mine], &[]);
    let said = text(&landed);
    assert_eq!(landed.status.code(), Some(0), "{said}");
    let hub = w.hub();
    let main = git(&hub, &["show", "main:.langspan/land.json"]);
    assert_eq!(main, moved, "{said}");
    assert_eq!(w.hub_trunk(), trunk, "{said}");
    let pushed = git(&hub, &["rev-parse", "main"]);
    let pushed = pushed.trim();
    assert!(
        said.contains(&format!("Landed {pushed} on origin/main,")),
        "{said}"
    );
    assert!(
        said.contains(&format!("LANDED {pushed} on origin/main:")),
        "{said}"
    );
    assert!(!said.contains("origin/trunk"), "{said}");
}
