use super::*;

fn local() -> World {
    let world = World::after_setup();
    let person = world.person();
    git(&person, &["remote", "remove", "origin"]);
    git(&person, &["rm", "-qr", ".langspan"]);
    git(&person, &["commit", "-qm", "local"]);
    assert!(world.line(&person, &["start"]).0);
    world.piece(&world.folder("first"), "a.txt");
    world
}

#[test]
fn the_next_folder_starts_at_the_persons_commit() {
    continues_from(local());
}

#[test]
fn a_cached_remote_does_not_override_the_local_branch_before_consent() {
    let world = World::after_setup();
    world.never_asked();
    assert!(world.line(&world.person(), &["on"]).0);
    world.piece(&world.folder("first"), "a.txt");
    continues_from(world);
}

fn continues_from(world: World) {
    assert!(world.bring_in().0);
    let b = world.made("b.txt", "mine\n");
    let next = world.folder("next");
    assert_eq!(git(&next, &["rev-parse", "HEAD"]).trim(), b);
    world.piece(&next, "c.txt");
    let person = world.person();
    assert!(!person.join("c.txt").exists());
    let (ok, text) = world.bring_in();
    assert!(ok && person.join("c.txt").exists(), "{text}");
    assert_eq!(git(&person, &["rev-parse", "HEAD^"]).trim(), b);
    world.stayed_local();
}

#[test]
fn unrelated_changes_can_still_be_brought_in() {
    let world = local();
    let b = world.made("b.txt", "mine\n");
    let (ok, text) = world.bring_in();
    assert!(ok, "{text}");
    let person = world.person();
    assert_eq!(git(&person, &["rev-parse", "HEAD^"]).trim(), b);
    assert!(person.join("a.txt").exists() && person.join("b.txt").exists());
    world.stayed_local();
}

#[test]
fn a_clash_keeps_the_whole_line() {
    let world = local();
    world.piece(&world.folder("next"), "c.txt");
    world.made("a.txt", "mine\n");
    let person = world.person();
    let tip = || git(&person, &["rev-parse", "refs/langspan/line"]);
    let before = (tip(), held(&person));
    let (ok, text) = world.bring_in();
    assert!(
        !ok && text.contains("fast-forward") && text.contains("a.txt"),
        "{text}"
    );
    assert_eq!(before, (tip(), held(&person)));
}

#[test]
fn another_target_waits_for_local_work_to_be_brought_in() {
    let world = local();
    let person = world.person();
    git(&person, &["remote", "add", "upstream", "../hub"]);
    let (ok, text) = world.switches_on(&[]);
    assert!(
        !ok && text.contains("a.txt") && text.contains("line land"),
        "{text}"
    );
    assert!(world.has("a.txt"));
    assert!(world.bring_in().0);
    world.on();
    assert_eq!(
        fs::read_to_string(world.place().join("lands")).unwrap(),
        "upstream\nmain"
    );
    assert!(person.join("a.txt").exists());
}

fn aside() -> (World, PathBuf) {
    let world = World::new();
    world.on();
    let person = world.person();
    let folder = world.folder("first");
    world.piece(&folder, "a.txt");
    assert!(world.line(&person, &["off", "everywhere"]).0);
    git(
        &person,
        &[
            "update-ref",
            "refs/langspan/line-aside",
            "refs/langspan/line",
        ],
    );
    git(&person, &["update-ref", "-d", "refs/langspan/line"]);
    assert!(world.line(&person, &["on", "everywhere"]).0);
    (world, folder)
}

#[test]
fn local_landing_recovers_the_line_of_a_killed_lander() {
    let (world, _) = aside();
    assert!(world.line(&world.person(), &["off"]).0);
    let (ok, text) = world.bring_in();
    assert!(ok && world.person().join("a.txt").exists(), "{text}");
}

#[test]
fn the_local_keeper_recovers_the_line_of_a_killed_lander() {
    let (world, _) = aside();
    assert!(world.line(&world.person(), &["off"]).0);
    let lock = world.another_landing();
    fs::write(world.mark(), "").unwrap();
    let _daemon = world.coordinator();
    support::wait_until("the keeper to look", LIMIT, || !world.mark().exists());
    assert!(!world.has("a.txt"));
    drop(lock);
    support::wait_until("the original line", LIMIT, || world.has("a.txt"));
    world.stayed_local();
}

#[test]
fn no_folder_starts_on_a_temporary_line() {
    let (world, _) = aside();
    let lock = world.another_landing();
    let path = world.place_for("next");
    let (ok, text) = world.line(&world.person(), &["folder", path.to_str().unwrap()]);
    assert!(
        !ok && text.contains("landing is at work") && !path.exists(),
        "{text}"
    );
    drop(lock);
    assert!(world.folder("next").join("a.txt").exists());
}

#[test]
fn no_commit_is_collected_on_a_temporary_line() {
    let (world, folder) = aside();
    let lock = world.another_landing();
    fs::write(folder.join("b.txt"), "b").unwrap();
    git(&folder, &["add", "b.txt"]);
    git(&folder, &["commit", "-qm", "b"]);
    let (ok, text) = world.line(&folder, &["follow", "unseen"]);
    assert!(!ok && text.contains("landing is at work"), "{text}");
    drop(lock);
    let person = world.person();
    git(
        &person,
        &[
            "update-ref",
            "refs/langspan/line",
            "refs/langspan/line-aside",
        ],
    );
    git(&person, &["update-ref", "-d", "refs/langspan/line-aside"]);
    assert!(world.line(&folder, &["follow", "unseen"]).0);
    assert!(world.has("a.txt") && world.has("b.txt"));
}

#[test]
fn off_during_the_second_failure_stops_the_round() {
    let world = World::new();
    world.on();
    world.piece(&world.folder("one"), "bad.txt");
    let holds = support::until_there("$HOME/go");
    world.during(&format!(
        r#"if test -f bad.txt; then
        if test -f "$HOME/first"; then touch "$HOME/second"; {holds}; fi
        touch "$HOME/first"; exit 1
    fi"#
    ));
    let trace = world.base.join("trace");
    let lander = support::Owned::spawn(world.lander().env("GIT_TRACE", &trace));
    support::wait_until("second check", LIMIT, || world.base.join("second").exists());
    assert!(world.line(&world.person(), &["off"]).0);
    let fetches = || {
        fs::read_to_string(&trace)
            .unwrap()
            .matches("git fetch")
            .count()
    };
    let before = fetches();
    assert!(before > 0);
    world.check_goes_on();
    let ended = lander.wait_with_output().status;
    assert!(
        ended.success() && world.has("bad.txt") && fetches() == before,
        "fetches {before} -> {}, kept {}",
        fetches(),
        world.has("bad.txt")
    );
}

#[test]
fn a_finished_on_wins_over_a_delayed_local_start() {
    let world = World::after_setup();
    let person = world.person();
    git(&person, &["remote", "remove", "origin"]);
    let bin = world.base.join("bin");
    fs::create_dir(&bin).unwrap();
    let holds = support::until_there("$HOME/go");
    support::write_executable(
        bin.join("git"),
        format!(
            r#"#!/bin/sh
PATH=${{PATH#*:}}
case "$*" in
  *" remote") git "$@" && touch "$HOME/seen"; {holds}; exit 0;;
esac
exec git "$@"
"#
        ),
    );
    let mut start = world.command(support::langspan_executable(), &person);
    start.env(
        "PATH",
        format!("{}:{}", bin.display(), world.path.to_string_lossy()),
    );
    let start = support::Owned::spawn(start.args(["line", "start"]));
    support::wait_until("local decision", LIMIT, || world.base.join("seen").exists());
    git(&person, &["remote", "add", "origin", "../hub"]);
    world.on();
    world.check_goes_on();
    assert!(start.wait_with_output().status.success());
    assert!(world.is_on() && !world.place().join("not-on").exists());
}

#[test]
fn on_calls_after_removing_off() {
    let world = World::new();
    world.on();
    assert!(world.line(&world.person(), &["off"]).0);
    fs::hard_link(world.place().join("off"), world.mark()).unwrap();
    world.on();
    assert!(world.is_on() && fs::read(world.mark()).unwrap().is_empty());
}

#[test]
fn on_everywhere_calls_the_keeper_again() {
    let world = World::new();
    world.on();
    let person = world.person();
    assert!(world.line(&person, &["off", "everywhere"]).0);
    fs::remove_file(world.mark()).unwrap();
    world.piece(&world.folder("one"), "waits.txt");
    assert!(!world.mark().exists());
    assert!(world.line(&person, &["on", "everywhere"]).0);
    assert!(world.mark().exists());
}

#[test]
fn a_later_yes_pushes_no_commit_of_the_person() {
    for was_off in [false, true] {
        let world = World::new();
        let person = world.person();
        world.on();
        if was_off {
            assert!(world.line(&person, &["off"]).0);
        } else {
            world.never_asked();
        }
        world.made("mine.txt", "not pushed\n");
        let folder = world.folder("next");
        assert!(folder.join("mine.txt").exists());
        world.piece(&folder, "c.txt");
        world.on();
        let (landed, text) = world.line(&person, &["land", "waiting"]);
        assert_eq!(world.on_main(), ["c.txt", "base"], "{landed} {text}");
    }
}
