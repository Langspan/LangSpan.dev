#![cfg(unix)]

use crate::{
    line_by_itself::{Agent, LIMIT},
    own_folders::{World, held, said},
    support::{self, git},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[path = "on_by_default/every_tool.rs"]
mod every_tool;

const ONE: &str = "0a0a0a0a-1111-4111-8111-000000000001";
const TWO: &str = "0b0b0b0b-2222-4222-8222-000000000002";
const THREE: &str = "0c0c0c0c-3333-4333-8333-000000000003";

impl World {
    fn setup(&self) -> Command {
        self.setup_of("claude-code")
    }

    fn setup_of(&self, host: &str) -> Command {
        fs::create_dir_all(self.base.join(".claude")).unwrap();
        let mut setup = self.command(support::langspan_executable(), &self.base);
        setup.args(["setup", "--hosts", host, "--home"]);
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
    world.agent(ONE).sent_away_soon();
    assert!(world.place().join("off").exists());

    world.on();
    world.agent(TWO).sent_away();
    assert!(world.line(&world.person(), &["off"]).0);
    assert!(world.line(&world.person(), &["start"]).0);
    world.agent(THREE).sent_away();
    assert!(world.place().join("off").exists());
    world.stayed_local();
}

#[test]
fn local_line_leaves_a_topic_branch_to_its_writer() {
    let world = World::after_setup();
    let person = world.person();
    git(&person, &["remote", "remove", "origin"]);
    git(&person, &["rm", "-qr", ".langspan"]);
    git(&person, &["commit", "-qm", "local"]);
    git(&person, &["checkout", "-qb", "topic"]);
    assert!(world.line(&person, &["start"]).0);
    let agent = world.agent(ONE);
    let refusal = agent.write(&person.join("one.txt"), "x\n").unwrap_err();
    assert!(refusal.contains("on topic, not on main"), "{refusal}");
    agent.writes_in_the_persons_checkout("one.txt");
    assert!(person.join("one.txt").exists());
    world.stayed_local();
}

#[test]
fn setup_names_both_folder_permissions_even_when_off_everywhere() {
    let world = World::new();
    assert!(world.line(&world.base, &["off", "everywhere"]).0);
    let mut setup = world.setup_of("codex,claude-code");
    let shown = support::terminal::answered(&mut setup, "n\n").1;
    let (plan, _) = shown
        .split_once("Set this up?")
        .unwrap_or_else(|| panic!("{shown}"));
    for key in [
        "Off on this whole machine",
        "permissions.additionalDirectories",
        "sandbox_workspace_write.writable_roots",
    ] {
        assert!(plan.contains(key), "{plan}");
    }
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
    assert!(world.agent(TWO).sent_away().join("a.txt").exists());
    let mut commit = world.command(support::langspan_executable(), &world.person());
    commit.args(["commit", "--shared", "-m", "two", "two.txt", "--session"]);
    let (made, text) = said(commit.arg(format!("claude-code.{TWO}")));
    assert!(!made && text.contains("folder"), "{text}");
    let (on, text) = world.line(&world.person(), &["on"]);
    assert!(!on && text.contains("line on everywhere"), "{text}");
    assert!(world.line(&world.person(), &["start"]).0);
    world.stayed_local();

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
fn a_repository_that_cannot_land_is_left_alone_for_an_hour() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.person_agrees_to_setup();
    let address = git(&world.person(), &["remote", "get-url", "origin"]);
    git(&world.person(), &["remote", "remove", "origin"]);
    let agent = world.agent(ONE);
    let gave_up = world.place().join("not-on");
    support::wait_until("the line to give up", LIMIT, || gave_up.exists());
    let folder = agent.sent_away_soon();
    world.piece(&folder, "one.txt");
    world.stayed_local();

    let person = world.person();
    git(&person, &["remote", "add", "origin", address.trim()]);
    git(&person, &["fetch", "-q", "origin"]);
    assert_eq!(agent.sent_away(), folder);
    assert!(gave_up.exists());
    let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3601);
    let file = fs::File::open(&gave_up).unwrap();
    file.set_modified(an_hour_ago).unwrap();
    let _next = world.agent(TWO);
    support::wait_until("the line to start by itself", LIMIT, || {
        world.is_on() && !gave_up.exists()
    });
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
    let (gone, text) = world.uninstall(false);
    assert!(gone, "{text}");
    assert_eq!(world.settings(), own);
    assert_eq!(world.lines_on(), 0, "the line outlives LangSpan");
    assert!(!world.base.join("state/landing-agreed").exists());
}

#[test]
fn an_allowed_folder_is_there_before_a_tool_can_start_and_ignore_it() {
    let world = World::new();
    let _daemon = world.coordinator();
    let all = ["state/folders", "state/codex-folders"].map(|one| world.base.join(one));
    fs::create_dir(world.base.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(world.base.join("elsewhere"), &all[0]).unwrap();
    let refused = world.person_agrees_to_setup();
    assert!(allowed_or_none(&world.settings()).is_empty(), "{refused}");
    fs::remove_file(&all[0]).unwrap();

    let done = world.person_agrees_to_setup();
    assert_eq!(allowed_or_none(&world.settings()), [world.folders()]);
    assert!(all.iter().all(|one| one.is_dir()), "{done}");
    for one in &all {
        fs::remove_dir(one).unwrap();
    }
    let again = world.person_agrees_to_setup();
    assert!(again.contains("Already set up"), "{again}");
    assert!(all.iter().all(|one| one.is_dir()), "{again}");
}

fn allowed_or_none(settings: &str) -> Vec<String> {
    match settings {
        "" => Vec::new(),
        settings => allowed(settings),
    }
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

#[test]
fn codex_gets_its_own_folder_once_setup_lets_it_write_there() {
    let world = World::new();
    world.on();
    let _daemon = world.coordinator();
    let person = world.person();
    let config = world.base.join(".codex/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "model = \"theirs\"\n").unwrap();
    let codex = world.agent_of("codex", ONE);
    let patch = json!({"command": "*** Begin Patch\n*** Add File: new.txt\n+x\n*** End Patch\n"});
    let refused = || {
        let said = codex.event("PreToolUse", &person, "apply_patch", &patch);
        let why = said["hookSpecificOutput"]["permissionDecisionReason"].as_str();
        why.unwrap_or_default().to_owned()
    };
    let refusal = refused();
    assert!(refusal.contains("`langspan setup` allows it"), "{refusal}");

    let all = world.base.join("state/codex-folders");
    let root = format!("writable_roots = [\"{}\"]", all.display());
    let setup = || world.setup_of("codex");
    let plan = support::terminal::answered(&mut setup(), "n\n").1;
    assert!(
        plan.contains("sandbox_workspace_write.writable_roots"),
        "{plan}"
    );
    let settings = || fs::read_to_string(&config).unwrap();
    assert_eq!(settings(), "model = \"theirs\"\n");
    let done = support::terminal::answered(&mut setup(), "y\n").1;
    assert!(settings().contains(&root), "{done}");

    let folder = codex.sent_away_in(&refused());
    let may_write = |place: &Path| fs::canonicalize(place).unwrap().starts_with(&all);
    let other = world.agent(TWO).sent_away();
    assert!(may_write(&folder) && !may_write(&other) && !may_write(&world.notes(&folder)));
    let git_dir = fs::read_to_string(world.notes(&folder).join("git")).unwrap();
    assert!(!may_write(Path::new(&git_dir)));
    fs::write(folder.join("new.txt"), "x\n").unwrap();
    let run = "git add new.txt && git commit -m new.txt";
    let mut sandboxed = world.command("sh", &folder);
    let (made, text) = said(sandboxed.args(["-c", run]));
    assert!(made, "{text}");
    world.lands("what Codex committed to land", "new.txt");

    let shared = |folder: &Path, text: &str| {
        fs::write(folder.join("shared.txt"), text).unwrap();
        git(folder, &["commit", "-qam", text]);
    };
    shared(&other, "theirs\n");
    world.lands("the other's to land", "theirs");
    shared(&folder, "mine\n");
    let head = git(&folder, &["rev-parse", "HEAD"]);
    let followed = world.notes(&folder).join("langspan-followed");
    support::wait_until("the clash to be found", LIMIT, || {
        fs::read_to_string(&followed).is_ok_and(|seen| seen == head.trim())
    });
    let mut follow = world.command(support::langspan_executable(), &folder);
    let follow = follow.env("CODEX_SANDBOX", "seatbelt");
    let (goes, text) = said(follow.args(["line", "follow"]));
    assert!(!goes && text.contains("does not try again"), "{text}");

    let runs = |command: &str| {
        let input = json!({"command": command});
        codex
            .event("PreToolUse", &folder, "Bash", &input)
            .to_string()
    };
    let back = format!("langspan line back {}", head.trim());
    runs(&format!("{back} && touch more"));
    assert_eq!(git(&folder, &["rev-parse", "HEAD"]), head);
    let done = runs(&back);
    assert!(
        done.contains("deny") && done.contains("unfinished work here again"),
        "{done}"
    );
    let both = fs::read_to_string(folder.join("shared.txt")).unwrap();
    assert!(both.contains("theirs") && both.contains("mine"), "{both}");
    let line = fs::File::open(world.place().join("lock")).unwrap();
    line.lock().unwrap();
    let begun = runs(&back);
    assert!(begun.contains("LangSpan began this for you"), "{begun}");
    drop(line);

    let (removed, text) = world.uninstall(false);
    assert!(removed, "{text}");
    assert_eq!(settings(), "model = \"theirs\"\n");
}

impl World {
    fn bring_in(&self) -> (bool, String) {
        let mut cmd = self.command(support::langspan_executable(), &self.person());
        let output = support::terminal::person(cmd.args(["line", "land"]));
        (
            output.status.success(),
            String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned(),
        )
    }

    fn local_piece(&self, how: &str) -> PathBuf {
        let person = self.person();
        match how {
            "off" => assert!(self.line(&person, &["off"]).0),
            "everywhere" => assert!(self.line(&person, &["off", "everywhere"]).0),
            "never" => self.never_asked(),
            "none" => {
                git(&person, &["remote", "remove", "origin"]);
                git(&person, &["rm", "-qr", ".langspan"]);
                git(&person, &["commit", "-qm", "local"]);
            }
            _ => unreachable!(),
        }
        self.during("touch \"$HOME/ran\"\n");
        let before = held(&person);
        let trace = self.base.join("local-trace");
        let mut start = self.command(support::langspan_executable(), &person);
        let (ok, text) = said(start.env("GIT_TRACE", &trace).args(["line", "start"]));
        assert!(ok && !text.contains("Push to"), "{text}");
        let calls = fs::read_to_string(trace).unwrap();
        for network in ["git fetch", "git push", "git ls-remote"] {
            assert!(!calls.contains(network), "{calls}");
        }
        let first = self.agent(ONE).sent_away();
        fs::write(first.join("shared.txt"), "first\n").unwrap();
        let notice = self.commit(&first, "shared.txt", "first");
        assert!(
            notice.contains("langspan line land") && !notice.contains("langspan_ask_to_land"),
            "{notice}"
        );
        let next = self.agent(TWO).sent_away();
        assert_eq!(
            fs::read_to_string(next.join("shared.txt")).unwrap(),
            "first\n"
        );
        self.piece(&next, "second.txt");
        assert_eq!(held(&person), before);
        assert!(!self.line(&next, &["land"]).0);
        let mut agent = self.command(support::langspan_executable(), &person);
        agent.env("LANGSPAN_TEST_HOST_PID", std::process::id().to_string());
        let (_master, slave) = support::terminal::pair(24, 80);
        let (ok, text) = said(agent.stdin(slave).args(["line", "land"]));
        assert!(!ok && text.contains("own terminal"), "{text}");
        assert_eq!(held(&person), before);
        next
    }

    fn stayed_local(&self) {
        assert!(!self.base.join("ran").exists());
        assert_eq!(self.on_main(), ["base"]);
    }
}

#[test]
fn local_line_without_a_remote() {
    let world = World::after_setup();
    world.local_piece("none");
    let (ok, text) = world.bring_in();
    assert!(ok, "{text}");
    let person = world.person();
    assert_eq!(
        git(&person, &["rev-parse", "HEAD"]),
        git(&person, &["rev-parse", "refs/langspan/line^1"])
    );
    assert!(person.join("second.txt").exists());
    world.stayed_local();
}

#[test]
fn local_line_protects_the_persons_files() {
    let world = World::after_setup();
    world.local_piece("off");
    let person = world.person();
    fs::write(person.join("shared.txt"), "mine\n").unwrap();
    let before = held(&person);
    let (ok, text) = world.bring_in();
    assert!(!ok && text.contains("shared.txt"), "{text}");
    assert_eq!(held(&person), before);
    assert!(world.place().join("off").exists());
    world.stayed_local();
}

#[test]
fn local_line_refuses_divergence() {
    let world = World::after_setup();
    world.local_piece("everywhere");
    let person = world.person();
    git(&person, &["commit", "-qm", "mine", "--allow-empty"]);
    let before = held(&person);
    let (ok, text) = world.bring_in();
    assert!(
        !ok && text.contains("fast-forward") && text.contains("refs/langspan/line^1"),
        "{text}"
    );
    assert_eq!(held(&person), before);
    world.stayed_local();
}

#[test]
fn local_line_without_a_push_yes_survives_uninstall() {
    let world = World::after_setup();
    world.local_piece("never");
    let tip = || git(&world.person(), &["rev-parse", "refs/langspan/line^1"]);
    let before = tip();
    assert!(!world.place().join("agreed").exists());
    let (ok, text) = world.uninstall(false);
    assert!(ok, "{text}");
    assert_eq!(tip(), before);
    world.stayed_local();
}

#[test]
fn two_local_commits_are_visible_until_brought_in() {
    let world = World::new();
    let _daemon = world.coordinator();
    world.person_agrees_to_setup();
    let person = world.person();
    assert!(world.line(&person, &["off"]).0);
    world.during("touch \"$HOME/ran\"\n");
    for (id, name) in [(ONE, "a.txt"), (TWO, "b.txt")] {
        let agent = world.agent(id);
        let folder = agent.sent_away_soon();
        fs::write(folder.join(name), "x\n").unwrap();
        let text = agent.commits(&folder, name);
        assert_eq!(text.matches("langspan line land").count(), 1, "{text}");
        assert!(!agent.next_call(&folder).contains("langspan line land"));
    }
    let show = || {
        let command = || world.command(support::langspan_executable(), &person);
        let status = said(command().arg("status"));
        let bare = support::terminal::answered(command().env("TERM", "xterm"), "");
        [status, bare]
    };
    for (ok, text) in show() {
        assert!(ok, "{text}");
        assert_eq!(
            text.matches("2 finished commits wait. Bring them in: langspan line land")
                .count(),
            1,
            "{text}"
        );
    }
    assert!(world.bring_in().0);
    for (ok, text) in show() {
        assert!(ok && !text.contains("Bring them in"), "{text}");
    }
    world.stayed_local();
}

#[test]
fn a_commit_waits_while_a_landing_has_set_the_line_aside() {
    let world = World::new();
    world.on();
    let person = world.person();
    let folder = world.folder("one");
    world.piece(&folder, "first.txt");
    assert!(world.line(&person, &["off"]).0);
    let line = git(&person, &["rev-parse", "refs/langspan/line"]);
    let aside = ["update-ref", "refs/langspan/line-aside", line.trim()];
    let lock = world.another_landing();
    git(&person, &aside);
    git(&person, &["update-ref", "-d", "refs/langspan/line"]);
    fs::write(folder.join("second.txt"), "x\n").unwrap();
    git(&folder, &["add", "second.txt"]);
    git(&folder, &["commit", "-qm", "second"]);
    let (followed, text) = world.line(&folder, &["follow", "unseen"]);
    assert!(!followed && text.contains("a landing is at work"), "{text}");
    let refs = git(&person, &["for-each-ref", "refs/langspan/line"]);
    assert_eq!(refs, "");
    drop(lock);
    let (followed, text) = world.line(&folder, &["follow", "unseen"]);
    assert!(
        followed && world.has("first.txt") && world.has("second.txt"),
        "{text}"
    );
}

#[path = "on_by_default/line_repair.rs"]
mod line_repair;
