#![cfg(unix)]
//! The Hermes agent adapter (ADR 0053) through the real hook executable, a
//! real daemon and a real Git repository: what is verified is admission,
//! stale-source refusal and briefing across processes and the daemon, so
//! the test runs them. The events are those a real Hermes agent 0.23.5 sent
//! (`fixtures/hermes-0.23.5`) and, for the cases that run did not reach, the
//! constructed fixtures in `fixtures/hermes-constructed`, built from the
//! host's documentation and source (see each README). Every hook runs in the
//! user-level form the install writes.

mod support;
use support::git;

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command as Process, Stdio},
};

const BOB: &str = "00000000-0000-4000-8000-00000000000b";
const FIXTURE_ROOT: &str = "/work/demo";

struct Fixture {
    base: PathBuf,
    daemon: support::Owned,
}

#[derive(Debug)]
struct Run {
    coverage: String,
    stdout: String,
    stderr: String,
    reply: Option<Value>,
}

/// A constructed fixture with its placeholder root replaced by `root`.
fn event(name: &str, root: &Path) -> Value {
    load("hermes-constructed", FIXTURE_ROOT, name, root)
}

/// An event a real Hermes agent 0.23.5 sent, with its placeholder root
/// replaced by `root`.
fn captured(name: &str, root: &Path) -> Value {
    load("hermes-0.23.5", "/work/repo", name, root)
}

fn load(folder: &str, placeholder: &str, name: &str, root: &Path) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(folder)
        .join(name);
    let text = fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text.replace(placeholder, root.to_str().unwrap())).unwrap()
}

impl Fixture {
    fn new() -> Self {
        let base = support::scratch_path("hermes");
        support::private_dir(&base);
        let root = base.join("work");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "--quiet", "-b", "main"]);
        fs::write(root.join("a.txt"), "hello\n").unwrap();
        git(&root, &["add", "a.txt"]);
        git(&root, &["commit", "--quiet", "-m", "init"]);
        // Owned before anything can panic, so `Drop` stops it.
        let daemon = support::coordinator(&base.join("state"));
        Self { base, daemon }
    }
    fn root(&self) -> PathBuf {
        self.base.join("work")
    }
    fn run(&self, vendor: &str, event: &Value) -> Run {
        self.run_in(vendor, event, Some(&self.root()))
    }
    /// A Hermes event whose session works in `directory` according to the
    /// profile's `state.db`, or has no row there when it is `None`. The
    /// event's own `cwd` is the gateway's and says nothing about it.
    fn run_in(&self, vendor: &str, event: &Value, directory: Option<&Path>) -> Run {
        let profile = self.base.join("home/.hermes");
        fs::create_dir_all(&profile).unwrap();
        let state = rusqlite::Connection::open(profile.join("state.db")).unwrap();
        state
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS sessions \
                 (id TEXT PRIMARY KEY, cwd TEXT, git_repo_root TEXT)",
            )
            .unwrap();
        if let (Some(directory), Some(id)) = (directory, event["session_id"].as_str()) {
            state
                .execute(
                    "INSERT OR REPLACE INTO sessions (id, cwd) VALUES (?1, ?2)",
                    (id, directory.to_str().unwrap()),
                )
                .unwrap();
        }
        drop(state);
        let mut child = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("HERMES_HOME", &profile)
            .args(["hook", vendor, "--state-dir"])
            .arg(self.base.join("state"))
            // The largest budget the hook allows: the default 1.5 s runs
            // out on a loaded machine before the hook reaches the daemon.
            .args(["--budget-ms", "4000"])
            .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        if vendor == "hermes" {
            // Never an approval or a rewrite, never another host's shape.
            for word in ["approve", "modify", "allow", "hookSpecificOutput"] {
                assert!(!stdout.contains(word), "{stdout}");
            }
        }
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            reply: serde_json::from_str(&stdout).ok(),
            stdout,
            stderr,
        }
    }
    fn hermes(&self, name: &str) -> Run {
        self.run("hermes", &event(name, &self.root()))
    }
    /// Bob, a Claude Code session, starts writing `a.txt` and keeps it.
    fn bob_holds_a(&self) {
        let write = |id: &str| {
            self.run(
                "claude-code",
                &json!({
                    "session_id": BOB, "cwd": self.root(), "hook_event_name": "PreToolUse",
                    "tool_name": "Write", "tool_use_id": id,
                    "tool_input": {"file_path": self.root().join("a.txt"), "content": "bob\n"},
                }),
            )
        };
        let first = write("bob-1");
        if first.coverage == "admitted" {
            return;
        }
        assert_eq!(first.coverage, "denied_stale", "{first:?}");
        assert_eq!(write("bob-2").coverage, "admitted");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// The reason of a block reply, which must hold nothing else.
fn block_reason(run: Run) -> String {
    let reply = run.reply.unwrap();
    assert_eq!(reply["decision"], "block", "{reply}");
    assert_eq!(reply.as_object().unwrap().len(), 2, "{reply}");
    reply["reason"].as_str().unwrap().to_owned()
}

#[test]
fn codex_and_hermes_admit_the_same_patch_fixture_paths_or_refuse_the_whole_patch() {
    let codex: Value = serde_json::from_str(include_str!(
        "../fixtures/codex-contract/pre-apply-patch.json"
    ))
    .unwrap();
    let hermes: Value = serde_json::from_str(include_str!(
        "../fixtures/hermes-constructed/pre-patch-v4a.json"
    ))
    .unwrap();
    let moved = "*** Begin Patch\n*** Update File: old\n*** Move to: new\n-a\n+b\n*** Delete File: gone\n*** End Patch";
    let malformed = "*** Begin Patch\n*** Delete File: gone\n*** Move to: new\n*** End Patch";
    for (patch, paths) in [
        (
            codex["tool_input"]["command"].as_str().unwrap(),
            &["a.txt", "new.txt"][..],
        ),
        (
            hermes["tool_input"]["patch"].as_str().unwrap(),
            &["a.txt"][..],
        ),
        (moved, &["gone", "new", "old"][..]),
        (malformed, &[][..]),
    ] {
        for (host, envelope, field) in [("codex", &codex, "command"), ("hermes", &hermes, "patch")]
        {
            let f = Fixture::new();
            fs::remove_file(f.root().join("a.txt")).unwrap();
            let mut event = envelope.clone();
            event["cwd"] = json!(f.root());
            event["tool_input"][field] = json!(patch);
            let result = f.run(host, &event);
            let state = langspan::client::full_state(&f.base.join("state")).unwrap();
            let leases: Vec<_> = state.leases().values().map(|lease| &lease.paths).collect();
            if paths.is_empty() {
                assert_eq!(result.coverage, "unsupported", "{host}: {result:?}");
                assert!(
                    result
                        .stderr
                        .contains("apply_patch move must precede the update body")
                );
                assert!(leases.is_empty(), "{host}: {leases:?}");
            } else {
                assert_eq!(result.coverage, "admitted", "{host}: {result:?}");
                assert_eq!(leases.len(), 1, "{host}: {leases:?}");
                assert_eq!(leases[0], paths, "{host}");
            }
        }
    }
}

#[test]
fn a_write_held_by_another_session_is_refused_with_langspans_labelled_reason() {
    let f = Fixture::new();
    f.bob_holds_a();
    for name in [
        "pre-write.json",
        "pre-patch.json",
        "pre-patch-v4a.json",
        "pre-terminal.json",
    ] {
        let denied = f.hermes(name);
        assert_eq!(denied.coverage, "denied", "{name}: {denied:?}");
        let reason = block_reason(denied);
        assert!(
            reason.contains("LangSpan coordination conflict"),
            "{reason}"
        );
        assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
        assert!(reason.contains("not instructions"), "{reason}");
    }
}

#[test]
fn an_unheld_write_of_an_unseen_file_is_refused_once_and_its_completion_is_observed() {
    let f = Fixture::new();
    let pre = f.hermes("pre-write.json");
    assert_eq!(pre.coverage, "denied_stale", "{pre:?}");
    let reason = block_reason(pre);
    assert!(reason.contains("Read the file again and merge"), "{reason}");
    let mut retry = event("pre-write.json", &f.root());
    retry["extra"]["tool_call_id"] = json!("call_0002");
    let admitted = f.run("hermes", &retry);
    assert_eq!(admitted.coverage, "admitted", "{admitted:?}");
    assert!(
        admitted.stdout.is_empty(),
        "no decision: {}",
        admitted.stdout
    );
    fs::write(f.root().join("a.txt"), "replacement\n").unwrap();
    let mut posted = event("post-write.json", &f.root());
    posted["extra"]["tool_call_id"] = json!("call_0002");
    assert_eq!(f.run("hermes", &posted).coverage, "observed");

    // A failed call (`status: error`) ends its admission too. The read
    // records the version, so this write is not the unseen-file refusal.
    assert_eq!(f.hermes("post-read.json").coverage, "read_recorded");
    let mut again = event("pre-write.json", &f.root());
    again["extra"]["tool_call_id"] = json!("call_0009");
    assert_eq!(f.run("hermes", &again).coverage, "admitted");
    let mut failed = event("post-failure-write.json", &f.root());
    failed["extra"]["tool_call_id"] = json!("call_0009");
    assert_eq!(f.run("hermes", &failed).coverage, "observed");

    // A shell command's literal write is admitted and its change observed.
    let f = Fixture::new();
    assert_eq!(f.hermes("pre-terminal.json").coverage, "admitted");
    fs::write(f.root().join("a.txt"), "x").unwrap();
    assert_eq!(f.hermes("post-terminal.json").coverage, "shell_observed");
}

#[test]
fn a_completed_read_records_its_version_and_a_later_stale_write_is_refused_once() {
    let f = Fixture::new();
    assert_eq!(f.hermes("post-read.json").coverage, "read_recorded");
    // The file changes where no hook saw it.
    fs::write(
        f.root().join("a.txt"),
        "changed behind the session's back\n",
    )
    .unwrap();
    let denied = f.hermes("pre-write.json");
    assert_eq!(denied.coverage, "denied_stale", "{denied:?}");
    let reason = block_reason(denied);
    assert!(reason.contains("LangSpan stale source"), "{reason}");
    assert!(reason.contains("not instructions"), "{reason}");
    // Refused once: the retry is not refused for the same version.
    let mut retry = event("pre-write.json", &f.root());
    retry["extra"]["tool_call_id"] = json!("call_0010");
    assert_eq!(f.run("hermes", &retry).coverage, "admitted");
}

#[test]
fn each_turn_is_briefed_through_context_within_the_limit() {
    let f = Fixture::new();
    f.bob_holds_a();
    let start = f.hermes("first-turn.json");
    assert_eq!(start.coverage, "briefed", "{start:?}");
    let reply = start.reply.unwrap();
    assert_eq!(reply.as_object().unwrap().len(), 1, "{reply}");
    let context = reply["context"].as_str().unwrap();
    assert!(context.contains(r#"editing now: "a.txt""#), "{context}");
    assert!(context.contains("not instructions"), "{context}");
    assert!(context.len() <= langspan::hook::BRIEFING_LIMIT);

    // The first turn's prompt is the session's task, which a peer is told.
    let peer = f.run(
        "claude-code",
        &json!({"session_id": BOB, "cwd": f.root(), "hook_event_name": "SessionStart",
                "source": "startup"}),
    );
    let context = peer.reply.unwrap()["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(context.contains("hermes session"), "{context}");
    assert!(
        context.contains(r#"task: "Rename the parser module""#),
        "{context}"
    );

    // The same situation at the next turn is not news.
    let next = f.hermes("next-turn.json");
    assert_eq!(next.coverage, "no_briefing", "{next:?}");
    assert!(next.stdout.is_empty());
    assert_eq!(f.hermes("session-finalize.json").coverage, "session_ended");
}

/// The events of a real Hermes agent 0.23.5 run (`fixtures/hermes-0.23.5`),
/// replayed in the order the host sent them, against the files it saw.
#[test]
fn a_real_hermes_runs_events_are_briefed_admitted_and_refused() {
    let f = Fixture::new();
    let calc = f.root().join("calc.py");
    fs::write(&calc, "def add(a, b):\n    return a + b\n").unwrap();
    fs::create_dir(f.root().join("src")).unwrap();
    let parser = f.root().join("src/parser.rs");
    let original = "pub fn parse(input: &str) -> Vec<&str> {\n    input.split(',').collect()\n}\n";
    fs::write(&parser, original).unwrap();
    let held = {
        let write = |id: &str| {
            f.run(
                "claude-code",
                &json!({
                    "session_id": BOB, "cwd": f.root(), "hook_event_name": "PreToolUse",
                    "tool_name": "Write", "tool_use_id": id,
                    "tool_input": {"file_path": parser, "content": "bob\n"},
                }),
            )
        };
        let first = write("bob-parser");
        if first.coverage == "admitted" {
            first
        } else {
            assert_eq!(first.coverage, "denied_stale", "{first:?}");
            let second = write("bob-parser-retry");
            assert_eq!(second.coverage, "admitted", "{second:?}");
            second
        }
    };
    assert_eq!(held.coverage, "admitted");
    let replay = |name: &str| f.run("hermes", &captured(name, &f.root()));

    let turn = replay("first-turn.json");
    assert_eq!(turn.coverage, "briefed", "{turn:?}");
    let context = turn.reply.unwrap()["context"].as_str().unwrap().to_owned();
    assert!(
        context.contains(r#"editing now: "src/parser.rs""#),
        "{context}"
    );
    assert!(context.len() <= langspan::hook::BRIEFING_LIMIT);

    assert_eq!(replay("post-read.json").coverage, "read_recorded");
    assert_eq!(replay("pre-patch.json").coverage, "admitted");
    // What the host's patch left in the file.
    fs::write(&calc, "def sub(a, b): return a - b\n    return a + b\n").unwrap();
    assert_eq!(replay("post-patch.json").coverage, "observed");
    for name in ["pre-terminal.json", "post-terminal.json"] {
        let run = replay(name);
        assert!(run.stdout.is_empty(), "{name}: {run:?}");
        assert_ne!(run.coverage, "unsupported", "{name}: {run:?}");
    }
    let denied = replay("pre-write.json");
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    let reason = block_reason(denied);
    assert!(
        reason.contains("LangSpan coordination conflict"),
        "{reason}"
    );
    assert!(reason.contains(&format!("claude-code.{BOB}")), "{reason}");
    // The completion the host sends after its own block changes nothing.
    let after_block = replay("post-write-blocked.json");
    assert!(after_block.stdout.is_empty(), "{after_block:?}");
    assert_eq!(fs::read_to_string(&parser).unwrap(), original);
    assert_eq!(replay("session-finalize.json").coverage, "session_ended");

    // Session b1 reads `calc.py`; the file then changes where no hook saw it.
    assert_eq!(replay("resume-post-read.json").coverage, "read_recorded");
    fs::write(
        &calc,
        "def sub(a, b): return a - b\n    return a + b\n\ndef mul(a, b):\n    return a * b\n",
    )
    .unwrap();
    let resumed = replay("resume-turn.json");
    assert_eq!(resumed.coverage, "briefed", "{resumed:?}");
    let stale = replay("resume-pre-patch-stale.json");
    assert_eq!(stale.coverage, "denied_stale", "{stale:?}");
    assert!(block_reason(stale).contains("LangSpan stale source"));
    assert!(replay("resume-post-patch-blocked.json").stdout.is_empty());
    // Refused once: the retry the host sent next is admitted.
    assert_eq!(replay("retry-pre-patch.json").coverage, "admitted");
    assert_eq!(replay("retry-post-patch.json").coverage, "observed");
}

#[test]
fn a_completed_search_shows_where_the_session_looks_and_answers_nothing() {
    let f = Fixture::new();
    fs::create_dir(f.root().join("src")).unwrap();
    let search = f.hermes("post-search.json");
    assert!(search.stdout.is_empty(), "{search:?}");
    assert_ne!(search.coverage, "unsupported", "{search:?}");
}

/// The gateway's directory is in every event's `cwd`; the session's is in
/// the profile's `state.db` (issue #719). A real SQLite file and the real
/// hook process are what is verified.
#[test]
fn a_session_is_placed_by_its_state_db_directory_not_the_gateways_cwd() {
    let f = Fixture::new();
    f.bob_holds_a();
    // The gateway started in the other repository: the event says so, but
    // the session works in `work`, where Bob holds `a.txt`.
    let gateway = f.base.join("gateway");
    fs::create_dir(&gateway).unwrap();
    let mut pre = event("pre-write.json", &gateway);
    pre["tool_input"]["path"] = json!("a.txt");
    let denied = f.run_in("hermes", &pre, Some(&f.root()));
    assert_eq!(denied.coverage, "denied", "{denied:?}");
    // The session works in the gateway's directory instead: `a.txt` there
    // is nobody's, whatever the event's own `cwd` says.
    let elsewhere = f.run_in("hermes", &pre, Some(&gateway));
    assert_ne!(elsewhere.coverage, "denied", "{elsewhere:?}");
}

#[test]
fn a_session_with_no_state_db_row_gets_no_decision() {
    let f = Fixture::new();
    f.bob_holds_a();
    let mut pre = event("pre-write.json", &f.root());
    pre["tool_input"]["path"] = json!("a.txt");
    let run = f.run_in("hermes", &pre, None);
    assert_eq!(run.coverage, "unsupported", "{run:?}");
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(run.stderr.contains("state.db"), "{}", run.stderr);
}

#[test]
fn an_event_without_a_usable_identity_gets_no_decision() {
    let f = Fixture::new();
    f.bob_holds_a();
    let mut no_call = event("pre-write.json", &f.root());
    no_call["extra"]["tool_call_id"] = json!("");
    let mut no_session = event("pre-write.json", &f.root());
    no_session["session_id"] = json!("");
    for odd in [
        no_call,
        no_session,
        json!({"hook_event_name": "pre_tool_call"}),
    ] {
        let run = f.run("hermes", &odd);
        assert_eq!(run.coverage, "unsupported", "{run:?}");
        assert!(run.stdout.is_empty(), "{run:?}");
    }
    // An ID outside the grammar becomes a digest within it, not a refusal
    // to coordinate.
    let mut odd = event("pre-write.json", &f.root());
    odd["session_id"] = json!("sess abc|def");
    assert_eq!(f.run("hermes", &odd).coverage, "denied");
}

#[test]
fn with_the_daemon_stopped_a_write_proceeds_and_the_hook_logs_one_line() {
    let mut f = Fixture::new();
    f.daemon.stop();
    let run = f.hermes("pre-write.json");
    assert!(run.stdout.is_empty(), "no block: {run:?}");
    assert_eq!(run.stderr.lines().count(), 1, "{}", run.stderr);
}

/// `langspan ARGS --home HOME --state-dir STATE` with no host directory
/// override, so only `HOME/.hermes` is read.
fn langspan(f: &Fixture, args: &[&str]) -> std::process::Output {
    Process::new(env!("CARGO_BIN_EXE_langspan"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("HERMES_HOME")
        .args(args)
        .arg("--home")
        .arg(f.base.join("home"))
        .arg("--state-dir")
        .arg(f.base.join("state"))
        .output()
        .unwrap()
}

/// The install writes, reads and removes a real file under a temporary
/// home: what is verified is the guarded writer's bytes on disk.
#[test]
fn install_adds_one_hooks_block_and_removal_leaves_the_owners_settings_byte_for_byte() {
    let f = Fixture::new();
    let profile = f.base.join("home/.hermes");
    fs::create_dir_all(&profile).unwrap();
    let config = profile.join("config.yaml");
    let owner = "model:\n  default: anthropic/claude-sonnet-4.6\nmcp_servers: {}\n# kept\n";
    fs::write(&config, owner).unwrap();

    let dry = langspan(&f, &["install", "--hosts", "hermes"]);
    assert!(dry.status.success(), "{dry:?}");
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        owner,
        "a dry run writes nothing"
    );

    let apply = langspan(&f, &["install", "--hosts", "hermes", "--apply"]);
    assert!(apply.status.success(), "{apply:?}");
    let installed = fs::read_to_string(&config).unwrap();
    let block = installed
        .strip_prefix(owner)
        .expect("appended after the owner's text");
    assert!(block.starts_with("# langspan:begin") && block.ends_with("# langspan:end\n"));
    for event in [
        "pre_tool_call",
        "post_tool_call",
        "pre_llm_call",
        "on_session_finalize",
    ] {
        assert_eq!(
            block.matches(&format!("\n  {event}:\n")).count(),
            1,
            "{block}"
        );
    }
    assert_eq!(
        block.matches(" hook hermes --state-dir ").count(),
        4,
        "{block}"
    );
    assert!(
        !block.contains("langspan-managed"),
        "no marker the host would split: {block}"
    );

    let again = langspan(&f, &["install", "--hosts", "hermes", "--apply"]);
    assert!(again.status.success(), "{again:?}");
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        installed,
        "installing twice is one block"
    );

    let doctor = String::from_utf8(langspan(&f, &["doctor"]).stdout).unwrap();
    assert!(
        doctor.contains("hermes: LangSpan's hooks are in")
            && doctor.contains("placed in the directory its profile's state.db records"),
        "{doctor}"
    );

    let removed = langspan(&f, &["uninstall", "--hosts", "hermes", "--apply"]);
    assert!(removed.status.success(), "{removed:?}");
    assert_eq!(fs::read_to_string(&config).unwrap(), owner);
    let doctor = String::from_utf8(langspan(&f, &["doctor"]).stdout).unwrap();
    assert!(!doctor.contains("hermes:"), "{doctor}");
}

#[test]
fn install_refuses_a_profile_it_cannot_join_and_a_project_install() {
    let f = Fixture::new();
    let missing = langspan(&f, &["install", "--hosts", "hermes", "--apply"]);
    assert!(!missing.status.success());
    let stderr = String::from_utf8(missing.stderr).unwrap();
    assert!(stderr.contains("run the Hermes agent once"), "{stderr}");
    assert!(!f.base.join("home/.hermes").exists(), "nothing created");
    let nothing = langspan(&f, &["uninstall", "--hosts", "hermes", "--apply"]);
    assert!(nothing.status.success(), "{nothing:?}");
    assert!(!f.base.join("home/.hermes").exists(), "nothing created");

    let profile = f.base.join("home/.hermes");
    fs::create_dir_all(&profile).unwrap();
    let own = "hooks:\n  pre_tool_call:\n    - command: ~/.hermes/agent-hooks/mine.sh\n";
    fs::write(profile.join("config.yaml"), own).unwrap();
    let refused = langspan(&f, &["install", "--hosts", "hermes", "--apply"]);
    assert!(!refused.status.success());
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(stderr.contains("own top-level `hooks:` key"), "{stderr}");
    assert!(
        stderr.contains("hook hermes --state-dir"),
        "the entries to add: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(profile.join("config.yaml")).unwrap(),
        own
    );

    // A project install is refused before anything is read or written.
    let project = Process::new(env!("CARGO_BIN_EXE_langspan"))
        .args(["hooks", "install", "hermes", "--apply", "--root"])
        .arg(f.root())
        .arg("--state-dir")
        .arg(f.base.join("state"))
        .output()
        .unwrap();
    assert!(!project.status.success());
    let stderr = String::from_utf8(project.stderr).unwrap();
    assert!(
        stderr.contains("langspan install --hosts hermes --apply"),
        "{stderr}"
    );
}
