#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT},
    own_folders::{World, held, said},
    support,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::PathBuf, process::Command};

#[path = "on_by_default/every_tool.rs"]
mod every_tool;

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";
const THREE: &str = "0c0c0c0c-3333-4333-8333-000000000003";

impl World {
    fn setup(&self) -> Command {
        fs::create_dir_all(self.base.join(".claude")).unwrap();
        let mut setup = self.command(support::langspan_executable(), &self.base);
        setup.args(["setup", "--hosts", "claude-code", "--home"]);
        setup.arg(&self.base).arg("--state-dir");
        setup.arg(self.base.join("state"));
        setup
    }

    fn person_agrees_to_setup(&self) -> String {
        support::terminal::answered(&mut self.setup(), "y\n").1
    }

    fn agent_sets_up(&self) -> String {
        let mut setup = self.setup();
        setup.env("LANGSPAN_TEST_HOST_PID", std::process::id().to_string());
        said(setup.arg("--yes")).1
    }

    fn settings(&self) -> String {
        fs::read_to_string(self.base.join(".claude/settings.json")).unwrap_or_default()
    }

    fn folders(&self) -> String {
        self.base.join("state/folders").display().to_string()
    }

    fn lines_on(&self) -> usize {
        let lines = fs::read_dir(self.base.join("state/line"));
        let lines = lines.into_iter().flatten().flatten();
        lines.filter(|line| line.path().join("on").exists()).count()
    }
}

impl Agent<'_> {
    fn sent_away_soon(&self) -> PathBuf {
        support::wait_until("the line to start by itself", LIMIT, || {
            self.world.lines_on() == 1
        });
        self.sent_away()
    }

    fn writes_in_the_persons_checkout(&self, name: &str) {
        let written = self.write(&self.world.person().join(name), "x\n");
        assert!(written.is_ok(), "{written:?}");
    }
}

#[test]
fn the_yes_to_setup_switches_landing_on_wherever_agents_work() {
    let world = World::new();
    let _daemon = world.coordinator();
    let plan = said(&mut world.setup()).1;
    for part in [
        "folders of their own",
        "one line",
        "pushed to the main branch",
        "`langspan line off`",
        "additionalDirectories",
        &world.folders(),
    ] {
        assert!(plan.contains(part), "{part}: {plan}");
    }
    assert!(!world.settings().contains(&world.folders()));
    world
        .agent(ONE)
        .writes_in_the_persons_checkout("before.txt");
    assert_eq!(world.lines_on(), 0, "on without a yes");

    let done = world.person_agrees_to_setup();
    assert!(world.settings().contains(&world.folders()), "{done}");
    let agent = world.agent(TWO);
    let folder = agent.sent_away_soon();
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    agent.commits(&folder, "a.txt");
    world.lands("the piece to land", "a.txt");
    let again = world.person_agrees_to_setup();
    assert!(again.contains("Already set up"), "{again}");
}

#[test]
fn a_first_change_through_the_shell_is_sent_to_the_sessions_own_folder() {
    let world = World::new();
    let _daemon = world.coordinator();
    let before = held(&world.person());
    world.person_agrees_to_setup();
    let first = [
        (ONE, "cat > new.txt <<'E'\nx\nE"),
        (TWO, "sed -i '' s/one/1/ shared.txt"),
        (THREE, "./format.sh"),
    ];
    let agents = first.map(|(session, change)| {
        let agent = world.agent(session);
        let refusal = agent.runs(change).expect_err(change);
        assert!(refusal.contains("our own folder"), "{refusal}");
        (agent, change, refusal)
    });
    support::wait_until("the line to start by itself", LIMIT, || {
        world.lines_on() == 1
    });
    let folders = agents.map(|(agent, change, first)| {
        let refusal = match agent.runs(change) {
            Err(refusal) => refusal,
            Ok(_) if change == "./format.sh" => first,
            Ok(said) => panic!("{change} went through: {said}"),
        };
        agent.sent_away_in(&refusal)
    });
    assert_eq!(BTreeSet::from(folders).len(), 3);
    assert_eq!(held(&world.person()), before);
}

#[test]
fn off_stays_off_after_a_restart_and_another_setup() {
    let world = World::new();
    let daemon = world.coordinator();
    world.person_agrees_to_setup();
    let (off, text) = world.line(&world.person(), &["off"]);
    assert!(off && text.contains("`langspan line on`"), "{text}");
    drop(daemon);
    let _daemon = world.coordinator();
    world.person_agrees_to_setup();
    world.agent(ONE).writes_in_the_persons_checkout("one.txt");
    assert_eq!(world.lines_on(), 0);

    world.on();
    world.agent(TWO).sent_away();
    assert!(world.line(&world.person(), &["off"]).0);
    assert!(!world.line(&world.person(), &["start"]).0);
    world
        .agent(THREE)
        .writes_in_the_persons_checkout("three.txt");
    assert_eq!(world.lines_on(), 0);
}

#[test]
fn off_everywhere_holds_in_every_repository_and_through_restart_and_setup() {
    let world = World::new();
    let daemon = world.coordinator();
    world.person_agrees_to_setup();
    let folder = world.agent(ONE).sent_away_soon();
    let mut agents = world.command(support::langspan_executable(), &world.base);
    agents.env("LANGSPAN_TEST_HOST_PID", std::process::id().to_string());
    let (off, text) = said(agents.args(["line", "off", "everywhere"]));
    assert!(!off && text.contains("Only the owner"), "{text}");
    let (off, text) = world.line(&world.base, &["off", "everywhere"]);
    assert!(off && text.contains("line on everywhere"), "{text}");
    drop(daemon);
    let _daemon = world.coordinator();
    let shown = world.person_agrees_to_setup();
    assert!(shown.contains("Off on this whole machine"), "{shown}");
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    let kept = world.commit(&folder, "a.txt", "a.txt");
    assert!(kept.contains("the line is off"), "{kept}");
    world.agent(TWO).writes_in_the_persons_checkout("two.txt");
    let mut commit = world.command(support::langspan_executable(), &world.person());
    commit.args(["commit", "--shared", "-m", "two", "two.txt", "--session"]);
    let (made, text) = said(commit.arg(format!("claude-code.{TWO}")));
    assert!(made, "{text}");
    let (on, text) = world.line(&world.person(), &["on"]);
    assert!(!on && text.contains("line on everywhere"), "{text}");
    assert!(!world.line(&world.person(), &["start"]).0);

    assert!(world.line(&world.base, &["on", "everywhere"]).0);
    world.agent(THREE).sent_away();
}

#[test]
fn an_agents_setup_does_not_switch_landing_on() {
    let world = World::new();
    let _daemon = world.coordinator();
    let done = world.agent_sets_up();
    assert!(done.contains("in a terminal of your own"), "{done}");
    assert!(world.settings().contains("langspan"), "{done}");
    assert!(!world.settings().contains(&world.folders()), "{done}");
    let agent = world.agent(ONE);
    agent.writes_in_the_persons_checkout("one.txt");
    let (started, text) = world.line(&world.person(), &["start"]);
    assert!(!started && world.lines_on() == 0, "{text}");
}

#[test]
fn an_installation_that_never_saw_the_new_text_is_told_once() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.agent_sets_up();
    let first = world.agent(ONE);
    let new = "`langspan setup`, in a terminal of their own";
    assert!(first.told.contains(new), "{}", first.told);
    let second = world.agent(TWO);
    assert!(!second.told.contains(new), "{}", second.told);
    assert_eq!(world.lines_on(), 0);
    let shown = said(&mut world.setup()).1;
    assert!(!shown.contains("Already set up"), "{shown}");
}

#[test]
fn a_repository_that_cannot_land_is_left_alone() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.person_agrees_to_setup();
    support::git(&world.person(), &["remote", "remove", "origin"]);
    let agent = world.agent(ONE);
    let gave_up = world.place().join("not-on");
    support::wait_until("the line to give up", LIMIT, || gave_up.exists());
    agent.writes_in_the_persons_checkout("one.txt");
    assert_eq!(world.lines_on(), 0);
}

fn allowed(settings: &str) -> Vec<String> {
    let now: Value = serde_json::from_str(settings).unwrap();
    let all = now["permissions"]["additionalDirectories"].as_array();
    let all = all.into_iter().flatten().map(|one| one.as_str().unwrap());
    all.map(str::to_owned).collect()
}

#[test]
fn claude_code_may_write_in_the_folders_until_langspan_goes() {
    let world = World::new();
    let _daemon = world.coordinator();
    let settings = world.base.join(".claude/settings.json");
    fs::create_dir(world.base.join(".claude")).unwrap();
    let own = json!({"permissions": {"additionalDirectories": ["/own/entry"]}});
    let own = serde_json::to_string_pretty(&own).unwrap() + "\n";
    fs::write(&settings, &own).unwrap();
    world.person_agrees_to_setup();
    assert_eq!(allowed(&world.settings()), ["/own/entry", &world.folders()]);
    world.on();
    let hook = world.person().join(".git/hooks/post-commit");
    assert!(hook.exists());
    let (gone, text) = world.uninstall(false);
    assert!(gone, "{text}");
    assert_eq!(world.settings(), own);
    assert!(!hook.exists());
    assert_eq!(world.lines_on(), 0, "the line outlives LangSpan");
    assert!(!world.base.join("state/landing-agreed").exists());
}

#[test]
fn a_setup_that_cannot_allow_the_folders_agrees_to_nothing() {
    let world = World::new();
    let _daemon = world.coordinator();
    fs::create_dir(world.base.join(".claude")).unwrap();
    let wrong = r#"{"permissions": {"additionalDirectories": "not a list"}}"#;
    fs::write(world.base.join(".claude/settings.json"), wrong).unwrap();
    let text = world.person_agrees_to_setup();
    assert!(text.contains("is not a list"), "{text}");
    assert!(text.contains("Landing stays off"), "{text}");
    assert_eq!(world.settings(), wrong);
    assert!(!world.base.join("state/landing-agreed").exists());
}
