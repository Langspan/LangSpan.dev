#![cfg(unix)]

use crate::{
    own_folders::{World, developer, said},
    support::{self, git},
};
use rmcp::{
    ClientHandler, ClientLifecycleMode, ClientServiceExt, ErrorData, RoleClient,
    model::{
        CallToolRequestParams, ClientConfig, ElicitRequestParams, ElicitResult, ProtocolVersion,
    },
    service::RequestContext,
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use std::{
    fs,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

pub(crate) const ASKS: &str = "Push to main of ";

impl World {
    fn lands_now(&self, file: &str) -> (bool, String) {
        let person = self.person();
        git(&person, &["pull", "-q", "--rebase", "origin", "main"]);
        fs::write(person.join(file), "x\n").unwrap();
        self.commit(&person, file, file);
        let mut land = self.command(support::langspan_executable(), &person);
        said(land.args(["land", "HEAD"]))
    }

    fn has_run(&self) -> bool {
        self.base.join("ran").exists()
    }

    fn line_on(&self) -> String {
        fs::write(self.base.join("state/landing-agreed"), "").unwrap();
        let (on, text) = self.line(&self.person(), &["on"]);
        assert!(on, "{text}");
        text
    }

    fn agreed(&self) -> bool {
        self.place().join("agreed").exists()
    }

    fn setup_here(&self, more: &[&str]) -> Command {
        fs::create_dir_all(self.base.join(".claude")).unwrap();
        let mut setup = self.command(support::langspan_executable(), &self.person());
        setup.args(["setup", "--hosts", "claude-code", "--home"]);
        setup.arg(&self.base).arg("--state-dir");
        setup.arg(self.base.join("state")).args(more);
        setup
    }
}

fn never_asked() -> World {
    let world = World::new();
    world.never_asked();
    world.during("touch \"$HOME/ran\"\n");
    world
}

#[test]
fn nothing_is_checked_or_pushed_before_the_person_agreed() {
    let world = never_asked();
    let person = fs::canonicalize(world.person()).unwrap();
    let text = world.line_on();
    for part in [
        ASKS,
        &format!("Repository: {} \n", person.display()),
        &format!("Push to main of {}? \n", world.address()),
        "Check before each push: sh check.sh \n",
        "From then on, finished work that passes goes there by itself.",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    world.piece(&world.folder("one"), "a.txt");
    let (_, text) = world.line(&world.person(), &["land"]);
    assert!(text.contains(ASKS), "{text}");
    let (done, text) = world.lands_now("b.txt");
    assert!(!done && text.contains(ASKS), "{text}");
    assert!(!world.has_run() && world.on_main() == ["base"]);

    world.on();
    let (landed, text) = world.line(&world.person(), &["land"]);
    assert!(landed && world.has_run(), "{text}");
    assert_eq!(world.on_main(), ["a.txt", "base"]);
    assert!(!world.line_on().contains(ASKS), "asked twice");
}

#[test]
fn an_older_store_set_aside_takes_no_yes_away_and_gives_none() {
    let world = never_asked();
    let state = world.base.join("state");
    let starts_over_to = |name: &str| {
        let store = rusqlite::Connection::open(state.join("state.sqlite3")).unwrap();
        store.pragma_update(None, "user_version", 4).unwrap();
        drop(store);
        drop(world.coordinator());
        assert!(state.join(name).is_file(), "{name}");
    };
    drop(world.coordinator());
    starts_over_to("state.sqlite3.format-4");
    let (done, text) = world.lands_now("a.txt");
    assert!(!done && text.contains(ASKS), "{text}");
    assert!(!world.has_run() && world.on_main() == ["base"]);

    world.on();
    starts_over_to("state.sqlite3.format-4.2");
    let (done, text) = world.lands_now("b.txt");
    assert!(done, "{text}");
}

#[test]
fn another_address_or_check_is_asked_about_again() {
    let world = World::new();
    let person = world.person();
    git(&world.base, &["clone", "-q", "--bare", "hub", "other"]);
    let goes_to = |place: &str| git(&person, &["remote", "set-url", "origin", place]);
    goes_to("../other");
    let (done, text) = world.lands_now("a.txt");
    assert!(!done && text.contains("/other? \n"), "{text}");
    goes_to("../hub");
    let filter = ["config", "remote.origin.partialclonefilter", "blob:none"];
    git(&person, &filter);
    let (done, text) = world.lands_now("b.txt");
    assert!(done, "{text}");

    git(&person, &["pull", "-q", "--rebase", "origin", "main"]);
    let gate = r#"{"version":1,"onto":"main","gate":["sh","check.sh","one"]}"#;
    fs::write(person.join(".langspan/land.json"), gate).unwrap();
    world.commit(&person, ".langspan/land.json", "gate");
    let mut land = world.command(support::langspan_executable(), &person);
    let (done, text) = said(land.args(["land", "HEAD"]));
    assert!(done, "{text}");
    let (done, text) = world.lands_now("c.txt");
    for part in [
        "each push: sh check.sh one \n",
        "not the one the person agreed to",
    ] {
        assert!(!done && text.contains(part), "{part}: {text}");
    }
    world.on();
    let (done, text) = world.lands_now("d.txt");
    assert!(done, "{text}");
}

#[test]
fn nothing_is_pushed_when_the_address_or_the_yes_changes_during_the_check() {
    let world = World::new();
    git(&world.base, &["clone", "-q", "--bare", "hub", "other"]);
    let place = world.own_place();
    world.made("a.txt", "x\n");
    let config = |more: &str| format!("git -C \"$HOME/person\" config {more}");
    for change in [
        config("remote.origin.url ../other"),
        config("remote.origin.pushurl ../other"),
        config("url.../other.insteadOf ../hub"),
        config("url.../other.pushInsteadOf ../hub"),
        config("remote.$(cd \"$HOME/hub\" && pwd -P).url ../other"),
        "touch \"$PLACE/declined\"".to_owned(),
        "rm \"$PLACE/agreed\"".to_owned(),
    ] {
        world.is_as_at_the_start();
        world.during(&format!(
            "PLACE='{}'\n{change} && touch \"$HOME/ran\"\n",
            place.display()
        ));
        let (done, text) = world.land(&["HEAD"]);
        assert!(!done && world.has_run(), "{change}: {text}");
        assert_eq!(world.on_main(), ["base"], "{change}");
        let other = git(&world.base.join("other"), &["log", "--format=%s", "main"]);
        assert_eq!(other.trim(), "base", "{change}");
    }
}

#[test]
fn a_repository_fetched_here_and_pushed_there_is_not_offered() {
    let world = never_asked();
    let person = world.person();
    git(&world.base, &["clone", "-q", "--bare", "hub", "other"]);
    git(&person, &["config", "remote.origin.pushurl", "../other"]);
    for (done, text) in [world.lands_now("a.txt"), world.switches_on(&[])] {
        let why = "fetched from one repository and pushed to another";
        assert!(text.contains(why) && !text.contains(ASKS), "{done}: {text}");
    }
    assert!(!world.agreed() && !world.has_run());
}

#[test]
fn a_relative_address_is_the_same_one_from_every_folder() {
    let world = World::new();
    let far = world.base.join("far/away/one");
    let add = ["worktree", "add", "-q", "--detach", far.to_str().unwrap()];
    git(&world.person(), &add);
    fs::write(far.join("a.txt"), "x\n").unwrap();
    world.commit(&far, "a.txt", "a.txt");
    let mut land = world.command(support::langspan_executable(), &far);
    let (done, text) = said(land.args(["land", "HEAD"]));
    assert!(done, "{text}");
    assert_eq!(world.on_main(), ["a.txt", "base"]);
}

#[test]
fn a_remote_without_an_address_is_refused() {
    let world = never_asked();
    let person = world.person();
    git(&person, &["clone", "-q", "--bare", "../hub", "vendor/hub"]);
    let config = r#"{"version":1,"onto":"main","remote":"vendor/hub","gate":["true"]}"#;
    fs::write(person.join(".langspan/land.json"), config).unwrap();
    world.commit(&person, ".langspan/land.json", "gate");
    git(&person, &["push", "-q", "vendor/hub", "HEAD:main"]);
    let mut land = world.command(support::langspan_executable(), &person);
    let (done, text) = said(land.args(["land", "HEAD"]));
    assert!(!done && text.contains("has no address"), "{text}");
}

#[test]
fn a_corrected_check_file_counts_and_its_author_hears_what_is_missing_now() {
    for wrong in [
        r#"{"version":1,"onto":"main","gate":"true"}"#,
        r#"{"version":1,"onto":"develop","gate":["true"]}"#,
        r#"{"version":1,"onto":"main","gate":["false"]}"#,
    ] {
        let world = never_asked();
        git(&world.person(), &["rm", "-rq", ".langspan"]);
        world.project(&[]);
        world.line_on();
        let folder = world.folder("one");
        fs::write(folder.join("a.txt"), "x\n").unwrap();
        let text = world.commit(&folder, "a.txt", "a.txt");
        assert!(text.contains("names the command"), "{text}");
        let writes = |config: &str| {
            fs::create_dir_all(folder.join(".langspan")).unwrap();
            fs::write(folder.join(".langspan/land.json"), config).unwrap();
            world.commit(&folder, ".langspan/land.json", "gate")
        };
        writes(wrong);
        let text = writes(r#"{"version":1,"onto":"main","gate":["sh","check.sh"]}"#);
        assert!(text.contains("langspan_ask_to_land"), "{wrong}: {text}");
        assert!(text.contains("each push: sh check.sh \n"), "{text}");
        world.on();
        let (landed, text) = world.line(&world.person(), &["land"]);
        assert!(landed && world.has_run(), "{wrong}: {text}");
    }
}

#[test]
fn a_broken_check_file_on_main_is_repaired_by_a_commit_that_waits() {
    let world = World::new();
    world.on();
    world.during("touch \"$HOME/ran\"\n");
    let person = world.person();
    let good = fs::read(person.join(".langspan/land.json")).unwrap();
    fs::write(person.join(".langspan/land.json"), "{").unwrap();
    world.commit(&person, ".langspan/land.json", "broken");
    git(&person, &["push", "-q", "origin", "main"]);
    let folder = world.folder("one");
    let gate = folder.join(".langspan/land.json");
    fs::write(folder.join("a.txt"), "x\n").unwrap();
    let text = world.commit(&folder, "a.txt", "a.txt");
    assert!(text.contains("Commit a corrected file here"), "{text}");
    fs::write(&gate, good).unwrap();
    world.commit(&folder, ".langspan/land.json", "gate");
    let (landed, text) = world.line(&folder, &["land"]);
    assert!(landed, "{text}");
    assert_eq!(world.on_main()[..2], ["gate", "a.txt"]);
    assert!(world.has_run());
}

#[test]
fn the_target_is_the_one_in_the_file_and_no_piece_brings_its_own_check() {
    let world = never_asked();
    let person = world.person();
    git(&person, &["rm", "-rq", ".langspan"]);
    world.project(&[]);
    world.on();
    let folder = world.folder("one");
    let brings = |onto: &str| {
        let own = format!(r#"{{"version":1,"onto":"{onto}","gate":["true"]}}"#);
        fs::create_dir_all(folder.join(".langspan")).unwrap();
        fs::write(folder.join(".langspan/land.json"), own).unwrap();
        let text = world.commit(&folder, ".langspan/land.json", onto);
        text + &world.line(&world.person(), &["land"]).1
    };
    let text = brings("main");
    assert!(text.contains("each push: true \n"), "{text}");
    world.piece(&folder, "a.txt");
    let before = world.on_main();
    fs::create_dir_all(person.join(".langspan")).unwrap();
    let develop = r#"{"version":1,"onto":"develop","gate":["true"]}"#;
    fs::write(person.join(".langspan/land.json"), develop).unwrap();
    world.commit(&person, ".langspan/land.json", "develop");
    git(&person, &["push", "-q", "origin", "main"]);
    let (_, text) = world.line(&person, &["land"]);
    assert!(text.contains("names develop of origin"), "{text}");
    assert_eq!(world.on_main()[1..], before);
}

#[test]
fn the_yes_to_setup_covers_the_repository_it_runs_in() {
    let world = never_asked();
    let plan = said(&mut world.setup_here(&[])).1;
    for part in [
        &*format!("main of {}?", world.address()),
        "each push: sh check.sh \n",
    ] {
        assert!(plan.contains(part), "{part}: {plan}");
    }
    assert!(!world.lands_now("a.txt").0 && !world.has_run());
    let (_, done) = support::terminal::answered(&mut world.setup_here(&[]), "y\n");
    let (landed, text) = world.lands_now("b.txt");
    assert!(landed && world.has_run(), "{done}{text}");
    assert!(!said(&mut world.setup_here(&[])).1.contains(ASKS));
}

#[test]
fn no_flag_agrees_to_landing() {
    let world = never_asked();
    world.setup_here(&["--yes"]).output().unwrap();
    let (_, text) = said(&mut world.setup_here(&["--yes"]));
    assert!(!text.contains("would be"), "{text}");
    assert!(text.contains("in a terminal of your own"), "{text}");
    let settings = fs::read_to_string(world.base.join(".claude/settings.json")).unwrap();
    assert!(settings.contains("langspan") && !settings.contains("additionalDirectories"));
    let agreed = world.base.join("state/landing-agreed");
    assert!(!agreed.exists() && !world.agreed(), "{text}");

    fs::write(agreed, "").unwrap();
    let mut on = world.command(support::langspan_executable(), &world.person());
    let (on, text) = support::terminal::answered(on.args(["line", "on", "--yes"]), "");
    assert!(
        !on && !world.agreed() && !world.place().join("on").exists(),
        "{text}"
    );
    let mut on = world.command(support::langspan_executable(), &world.person());
    let (on, text) = said(on.args(["line", "on"]).stdin(Stdio::null()));
    assert!(!on && text.contains("Only the owner can"), "{text}");
}

#[test]
fn a_command_that_left_its_agent_switches_nothing() {
    const LEFT: &str = "echo $$ > \"$HOME/left\"; while kill -0 $1 2>/dev/null; do :; done; shift";
    let world = World::new();
    let said = world.base.join("said");
    for (words, was_on) in [(["line", "on"], false), (["line", "off"], true)] {
        for runs in [
            "exec \"$@\" > \"$HOME/said\" 2>&1",
            "\"$@\" > \"$HOME/said\" 2>&1; :",
        ] {
            if was_on && !world.is_on() {
                world.on();
            }
            fs::write(world.base.join("state/landing-agreed"), "").unwrap();
            let (_person, terminal) = support::terminal::pair(24, 80);
            let mut agent = world.command("/bin/sh", &world.person());
            agent.env_remove("LANGSPAN_TEST_HOST_PID").stdin(terminal);
            let leaves = "exec 4<&0; sh -c \"$0\" sh $$ \"$@\" <&4 &";
            agent.args(["-c", leaves, &format!("{LEFT}; {runs}")]);
            agent.arg(support::langspan_executable()).args(words);
            assert!(agent.status().unwrap().success());
            let left = world.base.join("left");
            let pid =
                support::wait_for("the command to leave", crate::line_by_itself::LIMIT, || {
                    let pid = fs::read_to_string(&left).map_err(|why| why.to_string())?;
                    pid.trim().parse().map_err(|_| pid.clone())
                });
            support::process_gone(pid);
            let text = fs::read_to_string(&said).unwrap();
            assert!(text.contains("Only the owner can"), "{runs}: {text}");
            assert_eq!(world.is_on(), was_on, "{runs}: {text}");
            fs::remove_file(left).unwrap();
        }
    }
}

#[derive(Clone)]
struct Person {
    says: Value,
    can_be_asked: bool,
    asked: Arc<Mutex<Vec<String>>>,
    meanwhile: Arc<dyn Fn() + Send + Sync>,
}

impl ClientHandler for Person {
    fn get_info(&self) -> ClientConfig {
        let mut info = ClientConfig::default();
        info.capabilities.elicitation = self.can_be_asked.then(Default::default);
        info
    }

    async fn create_elicitation(
        &self,
        request: ElicitRequestParams,
        _: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        let ElicitRequestParams::FormElicitationParams {
            message,
            requested_schema,
            ..
        } = request
        else {
            panic!("not a form")
        };
        assert_eq!(json!(requested_schema)["required"], json!(["agree"]));
        self.asked.lock().unwrap().push(message);
        (self.meanwhile)();
        Ok(serde_json::from_value(self.says.clone()).unwrap())
    }
}

struct Host<'a> {
    world: &'a World,
    person: Person,
    parents: &'static str,
    is_new: bool,
    read_in: &'static str,
    marker: Option<&'static str>,
}

impl<'a> Host<'a> {
    fn of(world: &'a World, says: Value) -> Self {
        let person = Person {
            says,
            can_be_asked: true,
            asked: Arc::default(),
            meanwhile: Arc::new(|| ()),
        };
        let (parents, is_new) = ("claude,claude,zsh,login", false);
        Self {
            world,
            person,
            parents,
            is_new,
            read_in: "0",
            marker: None,
        }
    }

    fn asks(&self, times: usize) -> Vec<Value> {
        let world = self.world;
        let mut server = world.command(support::langspan_executable(), &world.person());
        server.env("LANGSPAN_TEST_PARENTS", self.parents);
        server.env("LANGSPAN_TEST_READ_IN_MS", self.read_in);
        server.envs(self.marker.map(|name| (name, "1")));
        server.arg("mcp");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let server = TokioChildProcess::new(tokio::process::Command::from(server)).unwrap();
            let mode = match self.is_new {
                true => ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
                false => ClientLifecycleMode::Initialize,
            };
            let person = self.person.clone();
            let client = person.serve_with_lifecycle(server, mode).await.unwrap();
            let call = async |tool: &'static str, arguments: Value| {
                let call = CallToolRequestParams::new(tool)
                    .with_arguments(arguments.as_object().unwrap().clone());
                let reply = tokio::time::timeout(Duration::from_secs(60), client.call_tool(call));
                let reply = reply.await.unwrap().unwrap();
                reply
                    .structured_content
                    .unwrap_or_else(|| json!(reply.content))
            };
            let root = fs::canonicalize(world.person()).unwrap();
            let registers = json!({"request_id": "register", "workspace_id": "w", "root": root});
            call("langspan_workspace_register", registers).await;
            let mut all = Vec::new();
            for _ in 0..times {
                let asks = json!({"request_id": "ask", "workspace_id": "w"});
                all.push(call("langspan_ask_to_land", asks).await);
            }
            client.cancel().await.unwrap();
            all
        })
    }

    fn questions(&self) -> usize {
        self.person.asked.lock().unwrap().len()
    }
}

fn yes() -> Value {
    json!({"action": "accept", "content": {"agree": "Yes"}})
}

#[test]
fn the_persons_yes_in_their_tools_own_dialog_lets_the_work_land() {
    for is_new in [false, true] {
        let world = never_asked();
        let _daemon = world.coordinator();
        let mut host = Host::of(&world, yes());
        host.is_new = is_new;
        let answers = host.asks(2);
        assert_eq!(answers[0]["result"], "agreed", "{answers:?}");
        assert_eq!(answers[1]["result"], "agreed", "{answers:?}");
        let asked = host.person.asked.lock().unwrap().clone();
        assert!(asked.len() == 1 && asked[0].contains(ASKS), "{asked:?}");
        let (done, text) = world.lands_now("a.txt");
        assert!(done, "{text}");
    }
}

#[test]
fn a_no_is_kept_and_a_closed_dialog_is_not_shown_twice_in_a_session() {
    let world = never_asked();
    let _daemon = world.coordinator();
    let closed = Host::of(&world, json!({"action": "cancel"}));
    for answer in closed.asks(2) {
        assert_eq!(answer["result"], "not_answered", "{answer}");
    }
    assert_eq!(closed.questions(), 1);
    let mut unseen = Host::of(&world, json!({"action": "decline"}));
    unseen.read_in = "1000";
    assert_eq!(unseen.asks(1)[0]["result"], "not_answered");
    let empty = Host::of(&world, json!({"action": "accept"}));
    assert_eq!(empty.asks(1)[0]["result"], "not_answered");

    for (says, result) in [
        (json!({"action": "decline"}), "declined"),
        (yes(), "not_asked"),
    ] {
        let host = Host::of(&world, says);
        let answers = host.asks(1);
        assert_eq!(answers[0]["result"], result, "{answers:?}");
        assert_eq!(host.questions(), usize::from(result == "declined"));
        let message = answers[0]["message"].as_str().unwrap();
        assert!(message.contains("`langspan line on`"), "{message}");
    }
    let (done, text) = world.lands_now("a.txt");
    assert!(!done && text.contains("Do not ask again"), "{text}");
    assert!(text.contains("`langspan line on`"), "{text}");
    assert!(!world.has_run());
    assert!(world.switches_on(&[]).1.contains("agreed"));
    let (done, text) = world.lands_now("b.txt");
    assert!(done, "{text}");
}

#[test]
fn an_answer_counts_only_for_what_was_shown() {
    let world = never_asked();
    let _daemon = world.coordinator();
    git(&world.base, &["clone", "-q", "--bare", "hub", "other"]);
    let mut host = Host::of(&world, yes());
    let person = world.person();
    host.person.meanwhile = Arc::new(move || {
        git(&person, &["remote", "set-url", "origin", "../other"]);
    });
    let answers = host.asks(1);
    assert_eq!(answers[0]["result"], "not_stored", "{answers:?}");
    let (done, text) = world.lands_now("a.txt");
    assert!(!done && !world.has_run(), "{text}");
}

#[test]
fn nobody_is_asked_where_the_answer_would_not_be_the_persons() {
    let world = never_asked();
    let _daemon = world.coordinator();
    let mut silent = Host::of(&world, yes());
    silent.person.can_be_asked = false;
    let under = |parents| {
        let mut host = Host::of(&world, yes());
        host.parents = parents;
        host
    };
    let mut marked = under("claude,zsh,login");
    marked.marker = Some("CODEX_THREAD_ID");
    for host in [
        silent,
        marked,
        under("codex,codex,zsh,claude,zsh"),
        under("claude,codex,zsh,login"),
        under("python3,zsh,claude,zsh,login"),
        under("zsh,login"),
    ] {
        let answers = host.asks(1);
        assert_eq!(answers[0]["result"], "terminal", "{answers:?}");
        let message = answers[0]["message"].as_str().unwrap();
        assert!(message.contains("langspan line on"), "{message}");
        assert_eq!(host.questions(), 0);
    }
    assert!(!world.lands_now("a.txt").0 && !world.has_run());
}

#[test]
fn landing_waits_for_nobody_while_the_question_is_open() {
    let world = Arc::new(never_asked());
    let _daemon = world.coordinator();
    let landed = Arc::new(Mutex::new(None));
    let mut host = Host::of(&world, json!({"action": "decline"}));
    let (while_open, result) = (world.clone(), landed.clone());
    host.person.meanwhile = Arc::new(move || {
        let done = while_open.lands_now("a.txt");
        *result.lock().unwrap() = Some(done);
    });
    host.asks(1);
    let (_, text) = landed.lock().unwrap().take().unwrap();
    assert!(text.contains(ASKS), "{text}");
}

#[test]
fn the_last_answer_counts() {
    let world = Arc::new(never_asked());
    let _daemon = world.coordinator();
    let mut no = Host::of(&world, json!({"action": "decline"}));
    let person = world.clone();
    no.person.meanwhile = Arc::new(move || person.on());
    assert_eq!(no.asks(1)[0]["result"], "declined");
    let (done, text) = world.lands_now("a.txt");
    assert!(!done && !world.has_run(), "{text}");

    let place = support::line_place(&world.base.join("state"), &world.person());
    let declined = place.join("declined");
    assert!(!place.join("agreed").exists());
    fs::remove_file(&declined).unwrap();
    let mut yes = Host::of(&world, yes());
    yes.person.meanwhile = Arc::new(move || fs::write(&declined, "").unwrap());
    assert_eq!(yes.asks(1)[0]["result"], "agreed");
    let (done, text) = world.lands_now("b.txt");
    assert!(done, "{text}");
}

#[test]
fn a_check_too_long_for_the_dialog_is_shown_whole_in_the_terminal() {
    let world = never_asked();
    let _daemon = world.coordinator();
    let person = world.person();
    let words = "word ".repeat(300);
    let gate = json!({"version": 1, "onto": "main", "gate": ["sh", "-c", words]});
    fs::write(person.join(".langspan/land.json"), gate.to_string()).unwrap();
    world.commit(&person, ".langspan/land.json", "gate");
    git(&person, &["push", "-q", "origin", "HEAD:main"]);
    let host = Host::of(&world, yes());
    assert_eq!(host.asks(1)[0]["result"], "terminal");
    assert_eq!(host.questions(), 0);
    assert!(world.line_on().contains(&words));
}

#[test]
fn a_yes_counts_and_work_lands_in_a_worktree_of_a_bare_git_folder() {
    let world = never_asked();
    let person = world.person();
    fs::remove_dir_all(&person).unwrap();
    let project = world.base.join("proj");
    fs::create_dir(&project).unwrap();
    git(&project, &["clone", "-q", "--bare", "../hub", ".git"]);
    git(&project, &["worktree", "add", "-q", "main", "main"]);
    std::os::unix::fs::symlink(project.join("main"), &person).unwrap();
    developer(&person);
    let _daemon = world.coordinator();
    let (done, text) = world.lands_now("a.txt");
    assert!(!done && text.contains(ASKS), "{text}");
    let answers = Host::of(&world, yes()).asks(1);
    assert_eq!(answers[0]["result"], "agreed", "{answers:?}");
    let (done, text) = world.lands_now("b.txt");
    assert!(done, "{text}");
    assert_eq!(world.on_main()[0], "b.txt");
}
