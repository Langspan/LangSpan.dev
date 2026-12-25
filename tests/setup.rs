#![cfg(unix)]
//! `langspan setup` and the on-demand start (issue #159), against a temporary
//! home, real hook processes and a real daemon.

#[path = "setup/codex_approval.rs"]
mod codex_approval;
#[path = "setup/guide.rs"]
mod guide;
mod support;

use langspan::ipc::client;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command as Process, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use support::older::{Answers, DAEMON, Older};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Base(PathBuf);

impl Base {
    fn new() -> Self {
        Self(Self::scratch())
    }
    fn scratch() -> PathBuf {
        let base = support::scratch_dir("ls-setup");
        let home = base.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join(".claude.json"), "{}\n").unwrap();
        fs::write(home.join(".claude/.claude.json"), "{}\n").unwrap();
        base
    }
    fn home(&self) -> PathBuf {
        self.0.join("home")
    }
    fn state_dir(&self) -> PathBuf {
        self.home().join(".local/state/langspan")
    }
    /// `langspan ARGS` in this home (`HOME`, not `--home`), with `PATH`
    /// starting at `bin` when given, and stdin not a terminal.
    fn run(&self, args: &[&str], bin: Option<&Path>) -> Output {
        self.command(args, bin).output().unwrap()
    }
    fn command(&self, args: &[&str], bin: Option<&Path>) -> Process {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.home())
            .args(args)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove(langspan::ipc::autostart::ENV)
            .stdin(Stdio::null());
        if let Some(bin) = bin {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut paths = vec![bin.to_path_buf()];
            paths.extend(std::env::split_paths(&path));
            command.env("PATH", std::env::join_paths(paths).unwrap());
        }
        command
    }
    /// Every file under the home, with its content.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
            entries.sort_by_key(|entry| entry.path());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    out.push((path.clone(), Vec::new()));
                    walk(&path, out);
                } else {
                    out.push((path.clone(), fs::read(&path).unwrap_or_default()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.home(), &mut out);
        out
    }
    /// The snapshot without the files a running coordinator keeps writing
    /// on its own (its stores and its log): what setup itself wrote.
    fn snapshot_of_setup(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let coordinator_owned = |path: &Path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("state.sqlite3")
                        || name.starts_with("graph.sqlite3")
                        || name.starts_with("lsh1-signs-")
                        || name == "daemon.log"
                })
        };
        self.snapshot()
            .into_iter()
            .filter(|(path, _)| !coordinator_owned(path))
            .collect()
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        for pid in daemons_for(&self.0) {
            let _ = rustix::process::kill_process(
                rustix::process::Pid::from_raw(pid).unwrap(),
                rustix::process::Signal::KILL,
            );
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The `langspan daemon` processes whose command line names a path under
/// `base`, read from `/proc` (Linux) or `ps` (elsewhere).
fn daemons_for(base: &Path) -> Vec<i32> {
    let base = base.to_string_lossy().into_owned();
    let listed = Process::new("ps")
        .args(["-ax", "-o", "pid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter(|line| line.contains(" daemon --state-dir ") && line.contains(&base))
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The last line setup printed to stdout.
fn last_line(output: &Output) -> String {
    line_from_end(output, 0)
}

/// The line `back` lines before the last that setup printed to stdout.
fn line_from_end(output: &Output, back: usize) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .nth(back)
        .unwrap_or_default()
        .to_owned()
}

const HOW_TO_WORK: &str =
    "Use your tools as always: LangSpan tells each agent what the others are changing.";

#[test]
fn install_apply_ends_on_how_to_work_and_a_dry_run_does_not() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let dry = base.run(&["install", "--home", &home], None);
    assert!(dry.status.success(), "{}", text(&dry));
    assert!(!text(&dry).contains(HOW_TO_WORK), "{}", text(&dry));
    let applied = base.run(&["install", "--home", &home, "--apply"], None);
    assert!(applied.status.success(), "{}", text(&applied));
    assert!(text(&applied).contains("Wrote "), "{}", text(&applied));
    assert_eq!(last_line(&applied), HOW_TO_WORK, "{}", text(&applied));
    let removed = base.run(&["uninstall", "--home", &home, "--apply"], None);
    assert!(!text(&removed).contains(HOW_TO_WORK), "{}", text(&removed));
}

#[test]
fn setup_without_a_terminal_or_yes_prints_the_plan_and_changes_nothing() {
    let base = Base::new();
    let before = base.snapshot();
    let output = base.run(&["setup", "--home", &base.home().to_string_lossy()], None);
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("State directory: "), "{shown}");
    assert!(shown.contains(".claude/settings.json"), "{shown}");
    assert!(!shown.contains("would become"), "{shown}");
    assert!(!shown.contains("\"hooks\""), "{shown}");
    assert!(shown.contains("skills/langspan/SKILL.md"), "{shown}");
    assert!(shown.contains("Coordinator:"), "{shown}");
    assert!(shown.contains("--verbose"), "{shown}");
    assert!(shown.lines().count() <= 24, "{shown}");
    assert!(
        shown.contains("Not run from a terminal and no --yes, so nothing was changed."),
        "{shown}"
    );
    assert!(
        !shown.contains("Run the same command with --apply"),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before, "setup changed the home: {shown}");
    assert!(daemons_for(&base.0).is_empty());
}

#[test]
fn setup_verbose_shows_each_file_once_in_full() {
    let base = Base::new();
    fs::create_dir(base.home().join(".codex")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let before = base.snapshot();
    let output = base.run(&["setup", "--home", &home, "--verbose"], None);
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(
        shown.contains(".claude/settings.json would become:"),
        "{shown}"
    );
    assert_eq!(
        shown.matches("<!-- langspan-managed:skill:v1 -->").count(),
        1,
        "{shown}"
    );
    assert!(
        shown.contains(".codex/AGENTS.md would get the same skill text as "),
        "{shown}"
    );
    let expected_task_skills = [
        "langspan-land",
        "langspan-recover",
        "langspan-shared-commit",
        "langspan-start",
    ];
    let copies = |name| 1 + usize::from(name == "langspan-start");
    for name in expected_task_skills {
        let heading = format!("skills/{name}/SKILL.md would become (");
        assert_eq!(
            shown.matches(&heading).count(),
            copies(name),
            "{name}: {shown}"
        );
        assert!(
            shown.contains(&format!("---\nname: {name}\n")),
            "{name}: {shown}"
        );
    }
    assert_eq!(
        shown
            .matches("<!-- langspan-managed:task-skill:v1 -->")
            .count(),
        expected_task_skills.map(copies).iter().sum::<usize>(),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before, "{shown}");
}

#[test]
fn setup_plans_the_status_line_without_being_asked() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let before = base.snapshot();
    let output = base.run(&["setup", "--home", &home, "--verbose"], None);
    let shown = text(&output);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("\"statusLine\""), "{shown}");
    assert!(
        shown.contains(" statusline # langspan-managed:claude-code:statusline:v1"),
        "{shown}"
    );
    assert_eq!(base.snapshot(), before, "{shown}");
}

#[test]
fn setup_with_no_host_says_so_in_one_sentence_before_any_plan() {
    let base = Base::new();
    fs::remove_dir_all(base.home().join(".claude")).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let output = base.run(&["setup", "--home", &home, "--yes"], None);
    let shown = text(&output);
    assert!(!output.status.success(), "{shown}");
    assert_eq!(shown.lines().count(), 1, "{shown}");
    assert!(shown.contains("No supported coding agent found"), "{shown}");
    assert!(shown.contains("--hosts"), "{shown}");
    assert!(daemons_for(&base.0).is_empty());
}

#[test]
fn setup_yes_starts_a_coordinator_and_a_second_run_changes_nothing() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let output = base.run(&["setup", "--home", &home, "--yes"], None);
    let shown = text(&output);
    assert!(shown.contains("Wrote "), "{shown}");
    assert!(shown.contains("starts it when it finds none"), "{shown}");
    assert!(
        shown.contains("Started a coordinator in the background"),
        "{shown}"
    );
    assert!(shown.contains("langspan doctor:"), "{shown}");
    assert!(!shown.contains("FIX"), "{shown}");
    assert!(shown.contains("Nothing needs attention."), "{shown}");
    let doctor = base.run(&["doctor", "--home", &home], None);
    assert!(doctor.status.success(), "{}", text(&doctor));
    assert_eq!(
        last_line(&output),
        "Next, Claude Code: start a new session in your repository.",
        "{shown}"
    );
    assert_eq!(line_from_end(&output, 1), HOW_TO_WORK, "{shown}");
    assert_eq!(shown.matches(HOW_TO_WORK).count(), 1, "{shown}");
    assert!(
        base.home()
            .join(".claude/skills/langspan/SKILL.md")
            .is_file()
    );
    let coordinator = daemons_for(&base.0);
    assert_eq!(coordinator.len(), 1, "{shown}");
    let before = base.snapshot_of_setup();
    let again = base.run(&["setup", "--home", &home, "--yes"], None);
    let shown = text(&again);
    assert!(again.status.success(), "{shown}");
    assert!(
        shown.contains("Already set up; nothing to change."),
        "{shown}"
    );
    assert!(!shown.contains("Wrote "), "{shown}");
    assert_eq!(
        last_line(&again),
        "Next, Claude Code: start a new session in your repository.",
        "{shown}"
    );
    assert_eq!(line_from_end(&again, 1), HOW_TO_WORK, "{shown}");
    assert_eq!(base.snapshot_of_setup(), before, "{shown}");
    assert_eq!(daemons_for(&base.0), coordinator, "{shown}");
}

#[test]
fn setup_replaces_a_running_coordinator_of_an_earlier_version() {
    let shown = setup_meets_a_coordinator(Some("0.1.0"), DAEMON, 15);
    assert!(shown.contains("Stopped the coordinator."), "{shown}");
}

#[test]
fn setup_stops_no_process_that_is_not_a_coordinator() {
    let shown = setup_meets_a_coordinator(Some("0.1.0"), ["-c", "read _", "other", "work"], 9);
    assert!(
        shown.contains("is not a `langspan daemon` of yours"),
        "{shown}"
    );
}

#[test]
fn setup_never_succeeds_beside_a_newer_coordinator() {
    let shown = setup_meets_a_coordinator(Some("99.0.0"), DAEMON, 9);
    let why = "a coordinator of version 99.0.0 answers";
    assert_eq!(shown.matches(why).count(), 2, "{shown}");
    assert!(!shown.contains("Already set up"), "{shown}");
}

#[test]
fn setup_never_succeeds_beside_a_coordinator_that_does_not_answer() {
    let shown = setup_meets_a_coordinator(None, DAEMON, 9);
    let why = "not working yet: no coordinator answers";
    assert_eq!(shown.matches(why).count(), 2, "{shown}");
    assert!(!shown.contains("Already set up"), "{shown}");
}

fn setup_meets_a_coordinator(
    version: Option<&'static str>,
    process: [&str; 4],
    ends_by_signal: i32,
) -> String {
    let shown = meets_a_coordinator(version, process, ends_by_signal, |base| {
        let home = base.home().to_string_lossy().into_owned();
        started_by_one_that_is_gone(
            &base.state_dir(),
            &format!(" {}", langspan::protocol::PROTOCOL_VERSION),
        );
        let output = base
            .command(&["setup", "--home", &home, "--yes"], None)
            .env(
                "LANGSPAN_TEST_CALL_MS",
                if version.is_some() { "5000" } else { "300" },
            )
            .output()
            .unwrap();
        (output.status.success(), text(&output))
    });
    assert!(
        version.is_none_or(|version| shown.contains(version)),
        "{shown}"
    );
    shown
}

fn meets_a_coordinator(
    version: Option<&'static str>,
    process: [&str; 4],
    ends_by_signal: i32,
    run: impl Fn(&Base) -> (bool, String),
) -> String {
    let base = Base::new();
    let state = state_of(&base);
    let older = Older::answers_at(&state, version, process);
    let mut shown = String::new();
    let runs = if ends_by_signal == 15 { 1 } else { 2 };
    for _ in 0..runs {
        let (worked, said) = run(&base);
        shown += &said;
        assert_eq!(worked, ends_by_signal == 15, "{shown}");
    }
    if ends_by_signal == 15 {
        let ask = langspan::protocol::Request::new("read", langspan_core::Command::Version);
        let answer = client::call(&state, &ask).unwrap().outcome;
        let langspan_core::Outcome::Version { version, .. } = answer else {
            panic!("no version: {shown}");
        };
        assert_eq!(version, env!("CARGO_PKG_VERSION"), "{shown}");
    }
    assert_eq!(older.ended_by(), Some(ends_by_signal), "{shown}");
    shown
}

fn started_by_one_that_is_gone(state: &Path, protocol: &str) {
    let mut gone = Process::new("true").spawn().unwrap();
    gone.wait().unwrap();
    let by_whom = format!("{}{protocol}", gone.id());
    support::older::started_on_demand_just_now(state, &by_whom);
}

fn state_of(base: &Base) -> PathBuf {
    let state = base.state_dir();
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    support::private_dir(&state);
    state
}

const ENDS_WHEN_LET: &str = "trap 'while [ ! -e \"$1\" ] && kill -0 $PPID; do sleep 0.1; done; trap - TERM; kill -TERM $$' TERM; while kill -0 $PPID; do sleep 0.1; done";

struct Upgraded {
    older: Older,
    state: PathBuf,
    may_end: PathBuf,
    base: Base,
}

impl Upgraded {
    fn beside_an_older_coordinator() -> Self {
        Self::beside_one_that(Answers::AtOnce)
    }

    fn beside_one_that(answers: Answers) -> Self {
        let base = Base::new();
        let state = state_of(&base);
        let may_end = base.0.join("may-end");
        let repo = base.0.join("repo");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(base.0.join("bin")).unwrap();
        support::git(&repo, &["init", "--quiet"]);
        let gate = may_end.to_str().unwrap();
        let process = ["-c", ENDS_WHEN_LET, "langspan daemon", gate];
        let older = Older::that(answers, &state, Some("0.1.0"), process);
        Self {
            older,
            state,
            may_end,
            base,
        }
    }

    fn edits(&self, env: &[(&str, &str)]) -> String {
        let (base, bin) = (&self.base.0, self.base.0.join("bin"));
        run_hook_with(env, base, &self.state, 4000, &bin).1
    }

    fn lets_it_end(&self) {
        fs::write(&self.may_end, "").unwrap();
    }

    /// `command` runs while a new coordinator waits for the older one to end.
    fn meanwhile(&self, command: &str, yes: &str) -> String {
        let said = self.edits(&[]);
        assert!(said.contains("is being replaced"), "{said}");
        let home = self.base.home().to_string_lossy().into_owned();
        let output = std::thread::scope(|scope| {
            let run = scope.spawn(|| self.base.run(&[command, "--home", &home, yes], None));
            support::holds_for("the older one", Duration::from_millis(700), || {
                self.older.runs()
            });
            self.lets_it_end();
            run.join().unwrap()
        });
        assert!(output.status.success(), "{}", text(&output));
        text(&output)
    }
}

#[test]
fn an_older_coordinator_that_leaves_questions_unanswered_is_replaced_all_the_same() {
    let upgraded = Upgraded::beside_one_that(Answers::WhoItIsOnlyAtTheFourthQuestion);
    upgraded.lets_it_end();
    let said = upgraded.edits(&[]);
    assert!(said.contains("is being replaced"), "{said}");
    support::older::replaced(&upgraded.state);
    assert_eq!(upgraded.older.ended_by(), Some(15));
}

#[test]
fn after_an_uninstall_during_a_replacement_no_coordinator_runs() {
    let upgraded = Upgraded::beside_an_older_coordinator();
    let said = upgraded.meanwhile("uninstall", "--apply");
    assert!(said.contains("Stopped the coordinator."), "{said}");
    support::holds_for("no coordinator", Duration::from_secs(1), || {
        daemons_for(&upgraded.base.0).is_empty()
    });
    assert_eq!(upgraded.older.ended_by(), Some(15));
}

#[test]
fn after_a_setup_during_a_replacement_one_coordinator_of_this_version_runs() {
    let upgraded = Upgraded::beside_an_older_coordinator();
    let said = upgraded.meanwhile("setup", "--yes");
    let (version, pid) = support::older::replaced(&upgraded.state);
    assert_eq!(version, env!("CARGO_PKG_VERSION"), "{said}");
    let one = [i32::try_from(pid).unwrap()];
    support::wait_until("only one", Duration::from_secs(60), || {
        daemons_for(&upgraded.base.0) == one
    });
    assert_eq!(upgraded.older.ended_by(), Some(15));
}

#[test]
fn a_hook_during_the_handover_hears_of_it_and_not_to_run_setup() {
    let upgraded = Upgraded::beside_one_that(Answers::ButNotWhoItIs);
    let ours = format!("1 {}", langspan::protocol::PROTOCOL_VERSION);
    support::older::started_on_demand_just_now(&upgraded.state, &ours);
    let said = upgraded.edits(&[]);
    assert!(said.contains("is being replaced"), "{said}");
    assert!(!said.contains("langspan setup"), "{said}");
}

#[test]
fn a_typed_command_replaces_no_coordinator_and_names_setup() {
    let upgraded = Upgraded::beside_an_older_coordinator();
    upgraded.lets_it_end();
    let status = text(&upgraded.base.run(&["status"], None));
    assert!(status.contains("run `langspan setup`"), "{status}");
    let daemon = text(&upgraded.base.run(&["daemon"], None));
    assert!(daemon.contains("another daemon may own"), "{daemon}");
    assert!(daemons_for(&upgraded.base.0).is_empty(), "{status}");
    assert_eq!(upgraded.older.ended_by(), Some(9), "{status}{daemon}");
}

#[test]
fn an_edit_never_waits_for_the_older_coordinator_to_end_and_the_next_one_is_admitted() {
    let upgraded = Upgraded::beside_an_older_coordinator();
    for _ in 0..2 {
        let said = upgraded.edits(&[]);
        assert!(said.contains("\"unavailable\""), "{said}");
        assert!(upgraded.older.runs(), "{said}");
    }
    upgraded.lets_it_end();
    support::older::replaced(&upgraded.state);
    let said = upgraded.edits(&[]);
    assert!(said.contains("\"admitted\""), "{said}");
    assert_eq!(upgraded.older.ended_by(), Some(15));
}

#[test]
fn two_hooks_at_once_leave_one_coordinator_in_the_place_of_the_older_one() {
    let upgraded = Upgraded::beside_an_older_coordinator();
    upgraded.lets_it_end();
    let both = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                both.wait();
                upgraded.edits(&[]);
            });
        }
    });
    let (_, pid) = support::older::replaced(&upgraded.state);
    let one = [i32::try_from(pid).unwrap()];
    support::wait_until("only one", Duration::from_secs(60), || {
        daemons_for(&upgraded.base.0) == one
    });
    let said = upgraded.edits(&[]);
    assert!(said.contains("\"admitted\""), "{said}");
    assert_eq!(support::older::replaced(&upgraded.state).1, pid);
    assert_eq!(upgraded.older.ended_by(), Some(15));
}

#[test]
fn a_start_that_an_older_program_lost_holds_no_hook_of_this_build_back() {
    let base = Base::new();
    let state = state_of(&base);
    let (repo, bin) = (base.0.join("repo"), base.0.join("bin"));
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&bin).unwrap();
    support::git(&repo, &["init", "--quiet"]);
    started_by_one_that_is_gone(&state, "");
    let said = run_hook(&base.0, &state, 4000, &bin).1;
    assert!(said.contains("\"admitted\""), "{said}");
}

#[test]
fn a_hook_that_may_start_no_coordinator_ends_none() {
    let upgraded = Upgraded::beside_an_older_coordinator();
    upgraded.lets_it_end();
    let said = upgraded.edits(&[(langspan::ipc::autostart::ENV, "off")]);
    assert!(said.contains("\"unavailable\""), "{said}");
    assert!(daemons_for(&upgraded.base.0).is_empty(), "{said}");
    assert_eq!(upgraded.older.ended_by(), Some(9), "{said}");
}

fn setup_with_a_store_of_format(base: &Base, format: i64) -> (bool, String, PathBuf) {
    let state = base.home().join(".local/state/langspan");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    support::private_dir(&state);
    let store = state.join("state.sqlite3");
    let sql = format!("CREATE TABLE events (x); PRAGMA user_version = {format};");
    rusqlite::Connection::open(&store)
        .unwrap()
        .execute_batch(&sql)
        .unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o600)).unwrap();
    let home = base.home().to_string_lossy().into_owned();
    let output = base.run(&["setup", "--home", &home, "--yes"], None);
    (output.status.success(), text(&output), state)
}

#[test]
fn setup_starts_over_an_older_store_and_says_once_where_it_is() {
    let base = Base::new();
    let (success, shown, state) = setup_with_a_store_of_format(&base, 4);
    let aside = state.join("state.sqlite3.format-4");
    assert!(success && aside.is_file(), "{shown}");
    let news = format!("the old one is in {}", aside.display());
    assert_eq!(shown.matches(&news).count(), 1, "{shown}");
    let state = state.to_string_lossy();
    let status = text(&base.run(&["--state-dir", &state, "status"], None));
    assert_eq!(
        status.matches(&news).count(),
        1,
        "nobody saw it yet: {status}"
    );
}

#[test]
fn setup_waits_for_a_start_that_takes_longer_than_an_agent_would() {
    let base = Base::new();
    let state = state_of(&base);
    let starting = support::held_daemon_lock(&state);
    let home = base.home().to_string_lossy().into_owned();
    let output = std::thread::scope(|scope| {
        let run = scope.spawn(|| base.run(&["setup", "--home", &home, "--yes"], None));
        support::wait_until("setup to start one", Duration::from_secs(20), || {
            state.join("autostart.lock").exists()
        });
        support::holds_for("setup", Duration::from_millis(5_500), || !run.is_finished());
        starting.unlock().unwrap();
        run.join().unwrap()
    });
    assert!(output.status.success(), "{}", text(&output));
}

#[test]
fn setup_fails_with_the_reason_when_the_coordinator_did_not_start() {
    let base = Base::new();
    let (success, shown, _) = setup_with_a_store_of_format(&base, 99);
    assert!(!success, "{shown}");
    let reason = "No coordinator answers yet, so nothing is coordinated: open coordination store: unsupported SQLite schema version 99";
    assert!(shown.contains(reason), "{shown}");
    assert!(!shown.contains("start a new session"), "{shown}");
}

#[test]
fn setup_refuses_a_state_directory_too_long_for_the_socket_and_changes_nothing() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    let long = base.0.join("s".repeat(120));
    let before = base.snapshot();
    let output = base.run(
        &[
            "setup",
            "--home",
            &home,
            "--state-dir",
            &long.to_string_lossy(),
            "--yes",
        ],
        None,
    );
    let shown = text(&output);
    assert!(!output.status.success(), "{shown}");
    assert!(shown.contains("too long for a Unix socket"), "{shown}");
    assert!(!shown.contains("Wrote "), "{shown}");
    assert!(!shown.contains("Started a coordinator"), "{shown}");
    assert_eq!(base.snapshot(), before, "{shown}");
    assert!(!long.exists());
    assert!(daemons_for(&base.0).is_empty());
}

#[test]
fn setup_refuses_apply_and_json() {
    let base = Base::new();
    let home = base.home().to_string_lossy().into_owned();
    for extra in ["--apply", "--json"] {
        let output = base.run(&["setup", "--home", &home, extra], None);
        assert!(!output.status.success(), "{extra}: {}", text(&output));
    }
}

/// One Claude Code `PreToolUse` hook for an edit under the home, as the host
/// runs it: user-level, with `budget_ms`. Returns its run time and stderr.
fn run_hook(base: &Path, state_dir: &Path, budget_ms: u64, bin: &Path) -> (Duration, String) {
    run_hook_with(&[], base, state_dir, budget_ms, bin)
}

fn run_hook_with(
    env: &[(&str, &str)],
    base: &Path,
    state_dir: &Path,
    budget_ms: u64,
    bin: &Path,
) -> (Duration, String) {
    let root = base.join("repo");
    fs::create_dir_all(&root).unwrap();
    let event = json!({
        "session_id": "00000000-0000-4000-8000-0000000000d1",
        "transcript_path": "/dev/null",
        "cwd": root,
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "tool_input": {"file_path": root.join("a.txt"), "old_string": "a", "new_string": "b"},
        "tool_use_id": format!("toolu_{}", NEXT.fetch_add(1, Ordering::Relaxed)),
    });
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &base.join("home"))
        .args(["hook", "claude-code", "--state-dir"])
        .arg(state_dir)
        .args(["--budget-ms", &budget_ms.to_string()])
        .env_remove("XDG_CONFIG_HOME")
        .env_remove(langspan::ipc::autostart::ENV)
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(
                    &std::env::var_os("PATH").unwrap_or_default(),
                )),
            )
            .unwrap(),
        )
        .envs(env.iter().copied())
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let took = started.elapsed();
    assert!(output.status.success(), "{}", text(&output));
    (took, String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn two_hooks_with_no_coordinator_start_exactly_one_within_their_budget() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let bin = base.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let repo = base.0.join("repo");
    fs::create_dir_all(&repo).unwrap();
    support::git(&repo, &["init", "--quiet"]);
    let budget_ms = 1500;
    let results: Vec<(Duration, String)> = std::thread::scope(|scope| {
        let hooks: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| run_hook(&base.0, &state_dir, budget_ms, &bin)))
            .collect();
        hooks.into_iter().map(|hook| hook.join().unwrap()).collect()
    });
    for (took, stderr) in &results {
        assert!(
            *took < Duration::from_millis(budget_ms + 1500),
            "took {took:?}: {stderr}"
        );
    }
    let started = results
        .iter()
        .filter(|(_, stderr)| stderr.contains("\"event\":\"coordinator_started\""))
        .count();
    assert_eq!(started, 1, "{results:?}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !client::accepts(&state_dir, Instant::now() + Duration::from_millis(200)) {
        assert!(
            Instant::now() < deadline,
            "the started coordinator never accepted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(daemons_for(&base.0).len(), 1);
    let log = fs::read_to_string(state_dir.join("daemon.log")).unwrap();
    assert_eq!(
        log.matches("coordinator_started_on_demand").count(),
        1,
        "{log}"
    );
    let (_, stderr) = run_hook(&base.0, &state_dir, budget_ms, &bin);
    assert!(!stderr.contains("coordinator_"), "{stderr}");
    assert_eq!(daemons_for(&base.0).len(), 1);
}

#[test]
fn an_edit_after_a_second_kill_is_checked_and_a_failed_start_is_not_repeated() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let bin = base.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let root = base.0.join("repo");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "a\n").unwrap();
    support::git(&root, &["init", "--quiet"]);
    let hook = || run_hook(&base.0, &state_dir, 4000, &bin).1;
    let kill = || {
        for pid in daemons_for(&base.0) {
            let pid = rustix::process::Pid::from_raw(pid).unwrap();
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
        let limit = Duration::from_secs(10);
        support::wait_until("the coordinator to end", limit, || {
            !client::accepts(&state_dir, Instant::now() + limit)
        });
    };
    for kills in 0..3 {
        let said = hook();
        assert!(said.contains("coordinator_started"), "{kills}: {said}");
        assert!(
            said.contains("\"coverage\":\"admitted\""),
            "{kills}: {said}"
        );
        kill();
    }
    fs::remove_file(state_dir.join("state.sqlite3")).unwrap();
    fs::create_dir(state_dir.join("state.sqlite3")).unwrap();
    let first = run_hook(&base.0, &state_dir, 1500, &bin).1;
    assert!(first.contains("\"ready\":false"), "{first}");
    let next = run_hook(&base.0, &state_dir, 1500, &bin).1;
    assert!(next.contains("started_recently"), "{next}");
}

fn ending(
    state_dir: &Path,
    mut serve: impl FnMut(&[u8]) -> Option<String> + Send + 'static,
) -> JoinHandle<()> {
    let socket = state_dir.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    std::thread::spawn(move || {
        loop {
            let mut request = Vec::new();
            let mut client = BufReader::new(listener.accept().unwrap().0);
            client.read_until(b'\n', &mut request).unwrap();
            if request.is_empty() {
                continue;
            }
            let Some(answer) = serve(&request) else {
                return;
            };
            client.get_mut().write_all(answer.as_bytes()).unwrap();
        }
    })
}

#[test]
fn a_command_that_meets_an_ending_coordinator_starts_the_next_one() {
    let base = Base::new();
    let state_dir = base.state_dir();
    langspan::ipc::autostart::prepare_state_dir(&state_dir).unwrap();
    let socket = state_dir.join("daemon.sock");
    let ended = ending(&state_dir, move |_| {
        fs::remove_file(&socket).unwrap();
        None
    });
    let status = base.run(&["status"], None);
    assert!(status.status.success(), "{}", text(&status));
    ended.join().unwrap();
    assert_eq!(daemons_for(&base.0).len(), 1);
}

#[test]
fn a_write_stored_just_before_the_coordinator_ended_is_not_done_twice() {
    let base = Base::new();
    let root = base.0.join("repo");
    fs::create_dir_all(&root).unwrap();
    support::git(&root, &["init", "--quiet"]);
    let register = ["workspace", "add", "work", &root.to_string_lossy()];
    let register = [&register[..], &["--request-id", "add"]].concat();
    let registered = base.run(&register, None);
    assert!(registered.status.success(), "{}", text(&registered));
    let state_dir = base.state_dir();
    let (socket, aside) = (state_dir.join("daemon.sock"), state_dir.join("aside.sock"));
    fs::rename(&socket, &aside).unwrap();
    let ended = ending(&state_dir, move |request| {
        let mut coordinator = UnixStream::connect(&aside).unwrap();
        coordinator.write_all(request).unwrap();
        let mut answer = String::new();
        BufReader::new(coordinator).read_line(&mut answer).unwrap();
        if !answer.contains("message_sent") {
            return Some(answer);
        }
        fs::rename(&aside, &socket).unwrap();
        None
    });
    let message = json!({"op": "send_message", "workspace_id": "work", "text": "hello",
        "from": null, "to": null, "paths": []});
    let request = json!({"version": 12, "request_id": "m1", "command": message}).to_string();
    let sent = base.run(&["request", &request, "--json"], None);
    assert!(sent.status.success(), "{}", text(&sent));
    ended.join().unwrap();
    assert!(text(&sent).contains("\"replayed\":true"), "{}", text(&sent));
    let events = text(&base.run(&["events", "--json"], None));
    assert_eq!(events.matches("message_sent").count(), 1, "{events}");
}

#[test]
fn a_start_under_way_is_waited_for_and_one_that_ended_is_not() {
    use langspan::ipc::autostart::{Outcome, ensure};
    let base = Base::new();
    let start = |state: &str, program: &Path, wait| {
        let home = base.home();
        let until = Instant::now() + Duration::from_millis(wait);
        ensure(&base.0.join(state), program, Some(&home), until)
    };
    let slow = base.0.join("slow.sh");
    let begins = format!(
        "#!/bin/sh\n[ \"$1\" != daemon ] || sleep 1\nexec {} \"$@\"\n",
        env!("CARGO_BIN_EXE_langspan")
    );
    support::write_executable(&slow, &begins);
    let checked_by_macos = Process::new(&slow).arg("--version").output().unwrap();
    assert!(checked_by_macos.status.success());
    let first = start("slow", &slow, 100);
    assert!(
        matches!(first, Outcome::Started { ready: false, .. }),
        "{first:?}"
    );
    assert_eq!(start("slow", &slow, 20_000), Outcome::Running);
    assert_eq!(daemons_for(&base.0).len(), 1);

    let asked = Instant::now();
    let broken = Path::new("/usr/bin/false");
    let ended = start("broken", broken, 20_000);
    assert!(
        matches!(ended, Outcome::Started { ready: false, .. }),
        "{ended:?}"
    );
    assert_eq!(
        start("broken", broken, 20_000),
        Outcome::Skipped("started_recently")
    );
    assert!(asked.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_start_waits_only_as_long_as_another_process_holds_the_lock() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let bin = base.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(base.0.join("repo")).unwrap();
    fs::write(base.0.join("repo/a.txt"), "a\n").unwrap();
    support::git(&base.0.join("repo"), &["init", "--quiet"]);
    langspan::ipc::autostart::prepare_state_dir(&state_dir).unwrap();
    let open = |name: &str| {
        let mut options = fs::File::options();
        options.create(true).truncate(false).write(true).mode(0o600);
        options.open(state_dir.join(name)).unwrap()
    };
    let stopping = open("daemon.lock");
    stopping.try_lock().unwrap();
    let (_, first) = run_hook(&base.0, &state_dir, 1000, &bin);
    assert!(!first.contains("\"admitted\""), "{first}");
    std::thread::scope(|scope| {
        let next = scope.spawn(|| run_hook(&base.0, &state_dir, 4000, &bin).1);
        let starting = open("autostart.lock");
        support::wait_until("a caller to start one", Duration::from_secs(10), || {
            let free = starting.try_lock().is_ok() && starting.unlock().is_ok();
            !free || next.is_finished()
        });
        stopping.unlock().unwrap();
        let next = next.join().unwrap();
        assert!(next.contains("coordinator_started"), "{next}");
        assert!(next.contains("\"coverage\":\"admitted\""), "{next}");
    });
    assert_eq!(daemons_for(&base.0).len(), 1);
}

#[test]
fn a_hook_starts_the_coordinator_with_the_search_path_of_setup_and_never_from_inside_a_sandbox() {
    let base = Base::new();
    let home = base.home();
    let state_dir = home.join(".local/state/langspan");
    let repo = base.0.join("repo");
    fs::create_dir_all(&repo).unwrap();
    support::git(&repo, &["init", "--quiet"]);
    let (of_setup, of_hook) = (base.0.join("setup-bin"), base.0.join("hook-bin"));
    let set_up = base.run(
        &["setup", "--home", &home.to_string_lossy(), "--yes"],
        Some(&of_setup),
    );
    assert!(set_up.status.success(), "{}", text(&set_up));
    let end = || {
        for pid in daemons_for(&base.0) {
            let pid = rustix::process::Pid::from_raw(pid).unwrap();
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
        let limit = Duration::from_secs(10);
        support::wait_until("the coordinator to end", limit, || {
            !client::accepts(&state_dir, Instant::now() + Duration::from_secs(1))
        });
    };
    end();
    for sandbox in [
        "CODEX_SANDBOX",
        "CODEX_SANDBOX_NETWORK_DISABLED",
        "SANDBOX_RUNTIME",
    ] {
        let said = run_hook_with(&[(sandbox, "1")], &base.0, &state_dir, 4000, &of_hook).1;
        assert!(said.contains("inside_a_sandbox"), "{sandbox}: {said}");
        assert!(daemons_for(&base.0).is_empty(), "{sandbox}");
    }
    let said = run_hook(&base.0, &state_dir, 4000, &of_hook).1;
    assert!(said.contains("coordinator_started"), "{said}");
    let started = daemons_for(&base.0);
    let shown = Process::new("ps")
        .args(["eww", "-o", "command=", "-p", &started[0].to_string()])
        .output()
        .unwrap();
    let shown = text(&shown);
    let path = shown.split(' ').find(|word| word.starts_with("PATH="));
    let path = path.unwrap_or_else(|| panic!("{shown}"));
    assert!(path.contains("/setup-bin:"), "{path}");
    assert!(!path.contains("/hook-bin"), "{path}");
}

/// Stands in for a coordinator at the moment it ends: it takes the hook's
/// request, then is gone without an answer.
#[test]
fn an_edit_that_meets_an_ending_coordinator_is_checked_by_the_next_one() {
    let base = Base::new();
    let root = base.0.canonicalize().unwrap();
    support::git(&root, &["init", "--quiet"]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    let state_dir = root.join("state");
    langspan::ipc::autostart::prepare_state_dir(&state_dir).unwrap();
    let ending = ending(&state_dir, |_| None);
    let said = run_hook(&root, &state_dir, 4000, &root.join("bin")).1;
    ending.join().unwrap();
    assert!(said.contains("coordinator_started"), "{said}");
    assert!(said.contains(r#""coverage":"admitted""#), "{said}");
}

#[test]
fn an_edit_whose_coordinator_is_killed_after_it_registered_is_checked_by_the_next_one() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::{fs::PermissionsExt, net::UnixListener, net::UnixStream};
    let base = Base::new();
    let root = base.0.canonicalize().unwrap();
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    support::git(&repo, &["init", "--quiet"]);
    fs::write(repo.join("a.txt"), "a\n").unwrap();
    let state_dir = root.join("state");
    let hook = || run_hook(&root, &state_dir, 4000, &root.join("bin")).1;
    let said = hook();
    assert!(said.contains(r#""coverage":"admitted""#), "{said}");
    let [daemon] = daemons_for(&root)[..] else {
        panic!("one coordinator");
    };
    let (socket, real) = (state_dir.join("daemon.sock"), state_dir.join("real.sock"));
    fs::rename(&socket, &real).unwrap();
    let relay = UnixListener::bind(&socket).unwrap();
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    let frame = |stream: &UnixStream| {
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    };
    let killing = std::thread::spawn(move || {
        loop {
            let (mut client, _) = relay.accept().unwrap();
            let asked = frame(&client);
            if asked.contains(r#""op":"admit_tool""#) {
                let pid = rustix::process::Pid::from_raw(daemon).unwrap();
                rustix::process::kill_process(pid, rustix::process::Signal::KILL).unwrap();
                fs::remove_file(&socket).unwrap();
                return;
            }
            if !asked.is_empty() {
                let mut coordinator = UnixStream::connect(&real).unwrap();
                coordinator.write_all(asked.as_bytes()).unwrap();
                client.write_all(frame(&coordinator).as_bytes()).unwrap();
            }
        }
    });
    let said = hook();
    killing.join().unwrap();
    assert!(said.contains("coordinator_started"), "{said}");
    assert!(said.contains(r#""coverage":"admitted""#), "{said}");
}

#[test]
fn a_coordinator_keeps_none_of_the_files_of_the_hook_that_started_it() {
    let base = Base::new();
    let mut hook = base.command(&["status"], None);
    let hooked = hook
        .get_args()
        .map(|arg| arg.to_owned())
        .collect::<Vec<_>>();
    let mut shell = Process::new("/bin/sh");
    let envs = hook
        .get_envs()
        .map(|(name, value)| (name.to_owned(), value.map(|v| v.to_owned())));
    for (name, value) in envs.collect::<Vec<_>>() {
        match value {
            Some(value) => shell.env(name, value),
            None => shell.env_remove(name),
        };
    }
    shell
        .args(["-c", "exec 9>&1; exec >/dev/null 2>&1; exec \"$0\" \"$@\""])
        .arg(hook.get_program())
        .args(hooked)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    hook.stdin(Stdio::null());
    let mut held = shell.spawn().unwrap().stdout.take().unwrap();
    let (tell, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        std::io::Read::read_to_end(&mut held, &mut Vec::new()).unwrap();
        let _ = tell.send(());
    });
    assert!(ended.recv_timeout(Duration::from_secs(15)).is_ok());
    assert_eq!(daemons_for(&base.0).len(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn a_throttled_caller_starts_a_coordinator_of_normal_priority_or_doctor_says_so() {
    let says = "runs at background priority";
    for (throttle, is_lifted) in [(&["-b"][..], true), (&["-c", "background"], false)] {
        let base = Base::new();
        let status = base.command(&["status"], None);
        let mut throttled = Process::new("/usr/sbin/taskpolicy");
        throttled.args(throttle).arg(status.get_program());
        for (name, value) in status.get_envs() {
            match value {
                Some(value) => throttled.env(name, value),
                None => throttled.env_remove(name),
            };
        }
        let output = throttled.args(status.get_args()).output().unwrap();
        assert!(output.status.success(), "{}", text(&output));
        let [pid] = daemons_for(&base.0)[..] else {
            panic!("one coordinator");
        };
        let listed = Process::new("/bin/ps")
            .args(["-M", "-o", "pri=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let listed = text(&listed);
        let priorities = listed.lines().filter_map(|line| {
            let last = line.split_whitespace().next_back()?;
            last.trim_end_matches(char::is_alphabetic)
                .parse::<u32>()
                .ok()
        });
        let throttled = priorities.filter(|priority| *priority <= 4).count();
        assert_eq!(throttled == 0, is_lifted, "{throttle:?}: {listed}");
        let doctor = text(&base.run(&["doctor"], None));
        assert_eq!(doctor.contains(says), !is_lifted, "{doctor}");
    }
}

#[test]
fn an_mcp_call_that_finds_no_coordinator_starts_one_and_is_answered() {
    let base = Base::new();
    let state_dir = base.state_dir();
    let mut mcp = support::Owned::spawn(
        base.command(&["mcp"], None)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    );
    let mut input = mcp.child().stdin.take().unwrap();
    let mut output = std::io::BufReader::new(mcp.child().stdout.take().unwrap()).lines();
    let mut say = |message: Value| writeln!(input, "{message}").unwrap();
    say(
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }}),
    );
    output.next().unwrap().unwrap();
    say(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let until = Instant::now() + Duration::from_secs(10);
    assert!(langspan::ipc::autostart::stop(&state_dir, until).unwrap());
    say(
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
            "name":"langspan_workspace_register",
            "arguments":{"request_id":"r1","workspace_id":"w1","root":base.home()}
        }}),
    );
    let answer = output.next().unwrap().unwrap();
    assert!(answer.contains(r#""isError":false"#), "{answer}");
    assert_eq!(daemons_for(&base.0).len(), 1);
}

#[test]
fn setup_with_the_on_demand_start_off_says_who_must_start_the_coordinator() {
    let base = Base::new();
    let mut setup = base.command(&["setup", "--yes"], None);
    let said = text(
        &setup
            .env(langspan::ipc::autostart::ENV, "off")
            .output()
            .unwrap(),
    );
    assert!(
        said.contains("LANGSPAN_AUTOSTART is off: start `langspan daemon"),
        "{said}"
    );
    assert!(!said.contains("starts it when it finds none"), "{said}");
}

#[test]
fn the_on_demand_start_can_be_turned_off() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    fs::create_dir_all(base.0.join("repo")).unwrap();
    support::git(&base.0.join("repo"), &["init", "--quiet"]);
    let off = [(langspan::ipc::autostart::ENV, "off")];
    let said = run_hook_with(&off, &base.0, &state_dir, 1500, &base.0.join("bin")).1;
    assert!(said.contains(r#""coverage":"unavailable""#), "{said}");
    assert!(!state_dir.join("daemon.log").exists());
    assert!(daemons_for(&base.0).is_empty());
}

/// `langspan mcp` with the shorter tool list still starts a missing
/// coordinator, and a tool-list option it refuses starts nothing.
#[test]
fn mcp_with_a_tool_list_starts_a_coordinator_and_a_refused_one_does_not() {
    let base = Base::new();
    let state_dir = base.0.join("state");
    let mcp = |args: &[&str]| {
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &base.home())
            .arg("mcp")
            .args(args)
            .arg("--state-dir")
            .arg(&state_dir)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove(langspan::ipc::autostart::ENV)
            .current_dir(&base.0)
            .stdin(Stdio::null());
        command.output().unwrap()
    };
    let refused = mcp(&["--tools"]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(!state_dir.join("daemon.log").exists());
    assert!(daemons_for(&base.0).is_empty());

    let served = mcp(&[]);
    assert!(
        text(&served).contains("\"event\":\"coordinator_started\""),
        "{}",
        text(&served)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !client::accepts(&state_dir, Instant::now() + Duration::from_millis(200)) {
        assert!(
            Instant::now() < deadline,
            "the started coordinator never accepted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(daemons_for(&base.0).len(), 1);
}

/// `setup --home DIR` from a process whose `HOME` is another directory: the
/// coordinator it starts checks hosts in `DIR`, not in `HOME`.
#[test]
fn setup_with_an_explicit_home_starts_a_coordinator_that_checks_that_home() {
    use langspan::protocol::Request;
    use langspan_core::{Command, Outcome};
    let base = Base::new();
    let other = base.0.join("other");
    fs::create_dir(&other).unwrap();
    let home = base.home();
    let state_dir = home.join(".local/state/langspan");
    fs::create_dir_all(&state_dir).unwrap();
    fs::set_permissions(&state_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let config = state_dir.join("config.json");
    fs::write(&config, r#"{"host_check_ms": 200}"#).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &other)
        .args(["setup", "--home"])
        .arg(&home)
        .arg("--yes")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove(langspan::ipc::autostart::ENV)
        .stdin(Stdio::null());
    let output = command.output().unwrap();
    let shown = text(&output);
    assert!(
        shown.contains("Started a coordinator in the background"),
        "{shown}"
    );
    fs::create_dir_all(home.join(".gemini/antigravity")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let response = client::call(&state_dir, &Request::new("read", Command::Status));
        if let Ok(response) = response
            && let Outcome::Status { state, .. } = response.outcome
            && state.uninstalled_hosts().contains_key("antigravity")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the coordinator never saw Antigravity in {}",
            home.display()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
