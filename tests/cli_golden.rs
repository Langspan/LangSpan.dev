//! The CLI's help, its usage errors and its options, checked through the
//! binary for what they must do rather than their wording (issue #323): the
//! help reads the same however it is asked for and names every command, a
//! usage error exits 1 with one structured error before the coordinator is
//! asked anything, and each driver `main` dispatches to is reached. The
//! binary's own unit test `every_option_against_every_command_matches_the_table`
//! checks every option against every command in-process.

#[path = "cli_golden/docs.rs"]
mod docs;
#[allow(dead_code)]
#[path = "../src/cli/run/option_table.rs"]
mod option_table;
mod support;

use option_table::COMMANDS;

use std::{
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

/// A directory of the test's own, removed when it is dropped. Under `/tmp`,
/// not the platform's temporary directory: macOS's is long enough that a
/// state directory under it does not fit a Unix socket path, and the
/// output would differ from Linux.
struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        #[cfg(unix)]
        let root = PathBuf::from("/tmp");
        // A named pipe's name doesn't depend on the path's length.
        #[cfg(not(unix))]
        let root = std::env::temp_dir();
        let path = root.join(format!("lsg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the binary in `dir` with `dir/owner` as its home (as in
/// `option_table::prepare`), no coordinator autostart, `state` as its state
/// directory and stdin closed; kills it after 30 seconds.
fn run_with(
    dir: &Path,
    state: &Path,
    args: &[String],
    env: &[(&str, std::ffi::OsString)],
) -> Option<Output> {
    let home = dir.join("owner");
    std::fs::create_dir_all(&home).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, &home)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_DIR", state)
        .envs(env.iter().map(|(key, value)| (*key, value)))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Owned::spawn(&mut command);
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.child().try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Some(child.wait_with_output())
}

fn run(dir: &Path, state: &Path, args: &[String]) -> Output {
    let output = run_with(dir, state, args, &[]);
    assert!(output.is_some(), "`langspan {args:?}` ran past 30 s");
    output.unwrap()
}

fn shown(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.len() > 80 {
                format!("<{} bytes>", arg.len())
            } else if arg.is_empty() || arg.contains([' ', '"', '{']) {
                format!("'{arg}'")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn help() -> String {
    let scratch = Scratch::new("help");
    let output = run(&scratch.0, &scratch.0.join("state"), &["--help".into()]);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn help_names_what_replaced_live_and_the_swarm_controls() {
    let text = help();
    let live = text.split_once("\n  live ").unwrap().1;
    let mut lines = live.lines();
    let summary = lines.next().unwrap();
    assert!(summary.contains("retirement notice"), "{summary}");
    assert!(lines.next().unwrap().contains("langspan watch"));
    assert!(text.contains("swarm view [SWARM] [--follow | --member NAME]"));
    assert!(text.contains("swarm end [SWARM] [--yes]"));
}

#[test]
fn help_reads_the_same_however_asked_and_names_every_command() {
    let text = help();
    assert!(
        text.starts_with("LangSpan — local cooperative coordination") && text.ends_with('\n'),
        "{text}"
    );
    let usage: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_lowercase()))
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    for form in COMMANDS {
        let first = form.split_whitespace().next().unwrap();
        assert!(
            usage.contains(&first),
            "no usage line for `langspan {form}`"
        );
    }
    let scratch = Scratch::new("help-forms");
    for args in [&["--help"][..], &["-h"], &["status", "--help"]] {
        let args: Vec<String> = args.iter().map(|arg| (*arg).into()).collect();
        let output = run(&scratch.0, &scratch.0.join("state"), &args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), text, "{args:?}");
    }
}

/// One command line per usage error the CLI reports before it asks the
/// coordinator anything.
const USAGE_ERRORS: &[&[&str]] = &[
    &["frobnicate"],
    &["swarm", "start"],
    &["swarm", "start", "--headless"],
    &[
        "swarm",
        "start",
        "--headless",
        "--lead",
        "s1",
        "--with",
        "codex",
    ],
    &["swarm", "join"],
    &["swarm", "join", "--session", "s1"],
    &["swarm", "add"],
    &["swarm", "add", "--session", "s1"],
    &["swarm", "add", "--session", "s1", "--host", "claude-code"],
    &["swarm", "attach", "--json"],
    &["swarm", "attach", "s1", "s2"],
    &["swarm", "view", "--json"],
    &["task", "add", "title", "--session", "s1"],
    &["task", "list"],
    &["task", "block", "t1", "--session", "s1"],
    &["task", "verify", "t1", "--session", "s1"],
    &["admit"],
    &["adopt"],
    &["--version", "extra"],
    &["status", "--bogus"],
    &["status", "--limit"],
    &["status", "--symbol"],
    &["status", "--tag"],
    &["events", "--limit", "1", "--limit", "2"],
    &["status", "--all", "--all"],
    &["status", "--symbol", "name"],
    &["remember", "w", "text", "--symbol", "a", "--symbol", "b"],
    &["status", "--tag", "t"],
    &["recap", "w", "--tag", "a", "--tag", "b"],
    &["status", "--home", "elsewhere"],
    &["status", "--apply"],
    &["status", "--limit", "5"],
    &["setup", "--apply"],
    &["setup", "--json"],
    &["setup", "--skill"],
    &["demo", "--json"],
    &["demo", "--state-dir", "elsewhere"],
    &["demo", "--limit", "5"],
    &["dashboard", "--listen", "nowhere"],
    &["dashboard", "--allow-host", "https://bad.invalid"],
    &["dashboard", "--json"],
    &["mcp", "--tools", "some"],
    &["mcp", "--tools", "hooked"],
    &["mcp", "--host", "elsewhere"],
    &["admit", "s1", "a.rs"],
    &["workspace", "remove", "w", "--apply"],
    &[
        "admit",
        "s1",
        "a.rs",
        "--ttl-ms",
        "soon",
        "--request-id",
        "r1",
    ],
    &["session", "attach-pid", "s1", "one", "--request-id", "r1"],
    &["brief", "s1", "--max-peers", "many"],
    &["brief", "s1", "--max-peers", "99999999999"],
    &["events", "--after", "start"],
    &["events", "--limit", "all"],
    &["changes", "w", "--after", "start"],
    &["graph", "history", "w", "name", "--before", "then"],
    &["graph", "impact", "w", "a.rs", "--depth", "99999999999"],
    &["graph", "export", "w"],
    &["graph", "import", "w"],
    &["remote", "enable", "w", "--request-id", "r1"],
    &[
        "remote",
        "enable",
        "w",
        "--name",
        "n",
        "--share-task",
        "maybe",
        "--request-id",
        "r1",
    ],
    &[
        "policy",
        "set",
        "w",
        "nothing",
        "refuse",
        "--request-id",
        "r1",
    ],
    &[
        "policy",
        "set",
        "w",
        "conflict",
        "maybe",
        "--request-id",
        "r1",
    ],
    &[
        "policy",
        "set",
        "w",
        "conflict",
        "wait",
        "--wait-ms",
        "long",
        "--request-id",
        "r1",
    ],
    &["today", "--since", "yesterday"],
    &["report", "w", "--since", "yesterday"],
    &["count", "--month", "May"],
    &["compact", "--keep-days", "99999999999"],
    &["notify", "maybe"],
    &["notify", "on", "--sound", "loud"],
    &["statusline", "--deadline-ms", "1"],
    &["check", "auto", "w", "--off", "--name", "n"],
    &["check", "flaky", "w", "--forget", "t1"],
    &["integrate", "check", "w", "--name", "n", "b", "--", "true"],
    &[
        "land", "w", "--onto", "main", "--name", "n", "b", "--wait-s", "9999", "--json",
    ],
    &["land-cancel", "w", "--onto", "main"],
    &["commit", "--mine", "--json"],
    &["commit"],
    &["install", "--hosts", "nothing"],
    &["install", "--hosts", "claude-code", "--statusline", "maybe"],
    &["install", "--mcp-tools", "some"],
    &["install", "--presence-minutes", "99"],
    &["guidance", "--format", "html"],
    &["guidance", "install"],
    &["guidance", "install", "--root", "."],
    &[
        "hooks",
        "install",
        "nothing",
        "--workspace",
        "w",
        "--root",
        ".",
    ],
    &["hooks", "install", "claude-code", "--root", "."],
    &["hook", "nothing"],
    &["hook", "antigravity"],
    &["hook", "antigravity", "--event", "Nothing"],
    &["hook", "claude-code", "--event", "PreToolUse"],
    &["hook", "claude-code", "--workspace", "w"],
    &["hook", "codex", "--mode", "between-steps"],
    &["hook", "claude-code", "--ttl-ms", "0"],
    &["hook", "claude-code", "--presence", "maybe"],
    &["hook", "claude-code", "--bogus"],
    &["hook", "claude-code", "--limit", "5"],
    &["request", "not json"],
];

/// Each usage error exits 1 with nothing on stdout but a hook's reply to
/// its host, and one structured error on stderr whose message names a word
/// of the command line, an option it needs or a placeholder (`PID`), or
/// points to the help. It is found before the coordinator is asked anything.
#[test]
fn usage_errors_exit_1_with_one_error_naming_what_is_wrong() {
    let scratch = Scratch::new("usage");
    let state = scratch.0.join("state");
    support::private_dir(&state);
    #[cfg(unix)]
    let mut cases: Vec<Vec<String>> = USAGE_ERRORS
        .iter()
        .map(|args| args.iter().map(|arg| (*arg).into()).collect())
        .collect();
    #[cfg(not(unix))]
    let cases: Vec<Vec<String>> = USAGE_ERRORS
        .iter()
        .map(|args| args.iter().map(|arg| (*arg).into()).collect())
        .collect();
    // Unix only: Windows CreateProcessW caps a command line at 32,767 UTF-16
    // code units (os error 206), so a 64 KiB argv cannot be spawned there.
    #[cfg(unix)]
    cases.push(vec![
        "request".into(),
        "x".repeat(langspan::protocol::MAX_FRAME_BYTES),
    ]);
    for args in &cases {
        let output = run(&scratch.0, &state, args);
        let shown = shown(args);
        assert_eq!(output.status.code(), Some(1), "`langspan {shown}`");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        if args[0] == "hook" {
            let reply = serde_json::from_str::<serde_json::Value>(&stdout);
            assert!(
                stdout.is_empty() || reply.is_ok(),
                "`langspan {shown}`: {stdout}"
            );
        } else {
            assert!(stdout.is_empty(), "`langspan {shown}` printed {stdout}");
        }
        let lines: Vec<serde_json::Value> = stderr
            .lines()
            .map(|line| {
                serde_json::from_str(line)
                    .unwrap_or_else(|e| panic!("`langspan {shown}`: not a log line ({e}): {line}"))
            })
            .collect();
        assert_eq!(lines.len(), 1, "`langspan {shown}`: {stderr}");
        assert_eq!(lines[0]["level"], "error", "`langspan {shown}`: {stderr}");
        let message = lines[0]["message"].as_str().unwrap_or_default();
        assert!(
            !message.contains("coordinat"),
            "`langspan {shown}` reached the coordinator: {message}"
        );
        if args[0] == "request" {
            assert!(!message.is_empty(), "`langspan {shown}`");
            continue;
        }
        let named = |arg: &String| arg.len() > 1 && message.contains(arg.as_str());
        let names_it = args.iter().any(named)
            || message.contains("--")
            || message.contains("PID")
            || message.contains("langspan --help");
        assert!(names_it, "`langspan {shown}` names nothing: {message}");
    }
}

/// Every form of the removed `dispatch` command, old options included, exits
/// 1 with the same sentence and leaves the state directory as it was.
#[test]
fn dispatch_says_it_was_removed_and_what_replaces_it() {
    let scratch = Scratch::new("dispatch-removed");
    let state = scratch.0.join("state");
    let elsewhere = scratch.0.join("elsewhere").display().to_string();
    for args in [
        vec!["dispatch"],
        vec!["dispatch", "status", "--json"],
        vec!["--json", "--state-dir", &elsewhere, "dispatch", "status"],
        vec!["dispatch", "run", "--queue", "q", "--max", "2", "--once"],
        vec!["dispatch", "retry", "7"],
        vec!["dispatch", "worker-commit", "enable", "--branch", "work"],
        vec!["dispatch", "worker-commit", "request", "-m", "text"],
    ] {
        let args: Vec<String> = args.into_iter().map(Into::into).collect();
        let output = run(&scratch.0, &state, &args);
        let shown = shown(&args);
        assert_eq!(output.status.code(), Some(1), "`langspan {shown}`");
        assert!(output.stdout.is_empty(), "`langspan {shown}`: {output:?}");
        let line: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(
            line["message"],
            "`langspan dispatch` was removed; `langspan swarm start` runs several agents at once.",
            "`langspan {shown}`"
        );
        assert!(!state.exists() && !Path::new(&elsewhere).exists());
    }
}

/// One command form for each driver `main` and `run` dispatch to.
const FAMILIES: &[&str] = &[
    "swarm start --lead claude-code",
    "swarm start --headless --lead s1",
    "swarm join --session s1 --request-id r1",
    "swarm end --session s1 --summary text --request-id r1",
    "swarm add --session s1 --host claude-code --request-id r1",
    "swarm attach",
    "swarm stop",
    "swarm stop s1",
    "swarm view",
    "task add title --session s1 --request-id r1",
    "task list --session s1",
    "setup",
    "demo",
    "daemon",
    "mcp",
    "dashboard --json",
    "workspace add w ROOT --request-id r1",
    "check run w --name n -- true",
    "check auto w",
    "check flaky w",
    "integrate check w --onto main --name n b -- true",
    "land-cancel w --onto main --request-id r1",
    "commit --mine -m text",
    "adopt s2",
    "status --mine",
    "doctor",
    "hosts",
    "guidance install --root ROOT --file AGENTS.md",
    "notify status",
    "statusline",
    "count",
    "request REQUEST",
    "hook claude-code",
    "hooks install claude-code --workspace w --root ROOT",
    "install",
    "uninstall",
];

/// What `form` with `option` did through the binary.
fn result_of(form: &str, option: Option<(&str, Option<&str>)>, dir: &Path) -> option_table::Line {
    option_table::prepare(form, dir);
    let args = option_table::command_line(form, option, dir);
    let output = run(dir, &dir.join("state"), &args);
    option_table::result_of(
        output.status.code().unwrap_or(-1),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// The binary reaches each driver the in-process table checks: alone, its
/// command line keeps the table's rules and is not refused as an unknown
/// command, `--help` prints the help, and an option no command takes is
/// refused by name. Started as a process because `main`'s wiring, exit
/// code and stderr are the subject.
#[test]
fn the_binary_reaches_each_driver_and_keeps_the_table_rules() {
    let scratch = Scratch::new("families");
    std::thread::scope(|scope| {
        const WORKERS: usize = 4;
        for worker in 0..WORKERS {
            let scratch = &scratch.0;
            scope.spawn(move || {
                for (index, form) in FAMILIES.iter().enumerate().skip(worker).step_by(WORKERS) {
                    let dir = scratch.join(index.to_string());
                    assert!(COMMANDS.contains(form), "{form} is not in the table");
                    let alone = result_of(form, None, &dir.join("alone"));
                    if let Some(why) = option_table::broken(form, None, &alone) {
                        panic!("langspan {form}: {why}");
                    }
                    assert!(
                        !alone.stderr.contains("unknown or incomplete command"),
                        "langspan {form} did not reach its driver: {}",
                        alone.stderr
                    );
                    let help = result_of(form, Some(("--help", None)), &dir.join("help"));
                    if let Some(why) = option_table::broken(form, Some("--help"), &help) {
                        panic!("langspan {form} --help: {why}");
                    }
                    let bogus = result_of(form, Some(("--bogus", None)), &dir.join("bogus"));
                    let refused = bogus.code == 1 && bogus.stderr.contains("--bogus");
                    assert!(refused, "{form} --bogus: {}", bogus.stderr);
                }
            });
        }
    });
}
