#![cfg(unix)]
//! Issue #92, against the real Claude Code CLI: with the hooks installed with
//! `--usage on`, each `claude -p` turn's Stop records the turn's token counts
//! as `usage_recorded`, a resumed turn's Stop reads only what it added, the
//! two events add up to the whole transcript's sum, and no stored file holds
//! the prompt's marker text.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_usage --run-ignored only
//! ```
//!
//! It uses the `claude` on `PATH` and the sign-in of the folder
//! `CLAUDE_CONFIG_DIR` names (or `~/.claude`), whose `projects` folder holds
//! the transcript. The prompts need no tool, so nothing asks for permission.

#[path = "../support/mod.rs"]
mod support;

use langspan_core::{Command as Request, Event, Outcome, TokenCounts};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Planted in the first prompt, and asked for in its reply (in two parts, so
/// the prompt does not hold it); each must reach the transcript and nothing
/// else. The install has `--prompt-summary off`: a prompt's first line is
/// otherwise kept as the session's task, by design and apart from usage.
const MARKERS: [&str; 2] = ["QUOKKA-MARKER-92", "PANGOLIN92"];

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// One headless turn in `root`, resuming `session` when given; its result
/// line.
fn turn(root: &Path, prompt: &str, session: Option<&str>) -> Value {
    let mut command = Command::new("claude");
    command
        .current_dir(root)
        .args(["-p", prompt, "--output-format", "stream-json", "--verbose"])
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdin(Stdio::null());
    if let Some(session) = session {
        command.args(["--resume", session]);
    }
    let stdout = run(&mut command);
    let result = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| event["type"] == "result")
        .unwrap_or_else(|| panic!("no result line in {stdout}"));
    assert_eq!(result["is_error"], false, "{result:#}");
    result
}

/// The transcript Claude Code wrote for `session`.
fn transcript(session: &str) -> PathBuf {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude"));
    let name = format!("{session}.jsonl");
    fs::read_dir(config.join("projects"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|project| project.path().join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("no transcript {name} under {}", config.display()))
}

fn usage_events(state: &Path) -> Vec<(String, Option<String>, TokenCounts)> {
    let page = langspan::protocol::Request::new(
        "read",
        Request::Events {
            after: 0,
            limit: 1000,
        },
    );
    match langspan::ipc::client::call(state, &page).unwrap().outcome {
        Outcome::Events { events } => events
            .into_iter()
            .filter_map(|recorded| match recorded.event {
                Event::UsageRecorded {
                    session_id,
                    model,
                    tokens,
                    ..
                } => Some((session_id, model, tokens)),
                _ => None,
            })
            .collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn each_stop_records_only_the_tokens_its_turn_added() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-usage-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("README.md"), "live check\n").unwrap();
    support::git(&root, &["init", "-q", "-b", "main"]);
    support::git(&root, &["add", "README.md"]);
    support::git(&root, &["commit", "-qm", "init"]);
    run(Command::new(env!("CARGO_BIN_EXE_langspan"))
        .arg("--state-dir")
        .arg(&state)
        .args(["hooks", "install", "claude-code", "--workspace", "live"])
        .args(["--usage", "on", "--prompt-summary", "off", "--root"])
        .arg(&root)
        .arg("--apply"));
    let settings = fs::read_to_string(root.join(".claude/settings.local.json")).unwrap();
    assert!(settings.contains("--usage on"), "{settings}");

    let first = turn(
        &root,
        &format!(
            "Reply with only the word PANGOLIN followed by 92, joined. (Ignore this tag: {}.)",
            MARKERS[0]
        ),
        None,
    );
    let session = first["session_id"].as_str().unwrap().to_owned();
    let after_first = usage_events(&state);
    let second = turn(&root, "Reply with the single word: again", Some(&session));
    assert_eq!(second["session_id"], session.as_str());
    let events = usage_events(&state);

    let path = transcript(&session);
    let text = fs::read_to_string(&path).unwrap();
    for marker in MARKERS {
        assert!(text.contains(marker), "{marker} is not in the transcript");
    }
    let whole = langspan::usage::read_new(&path, 0, 64 << 20).unwrap();
    let sum = events
        .iter()
        .fold(TokenCounts::default(), |sum, event| sum.plus(event.2));
    eprintln!("first result usage: {}", first["usage"]);
    eprintln!("second result usage: {}", second["usage"]);
    eprintln!("events: {events:?}");
    eprintln!("whole transcript: {whole:?}");

    let own = format!("claude-code.{session}");
    assert_eq!(after_first.len(), 1, "{after_first:?}");
    assert_eq!(events.len(), 2, "{events:?}");
    let own_with_model =
        |(id, model, _): &(String, Option<String>, TokenCounts)| *id == own && model.is_some();
    assert!(events.iter().all(own_with_model));
    let (first_now, first_then) = (events.first(), after_first.first());
    assert_eq!(first_now, first_then, "the first record changed");
    assert!(events.iter().all(|(_, _, tokens)| tokens.output > 0));
    assert_eq!(
        sum,
        TokenCounts {
            input: whole.input_tokens,
            output: whole.output_tokens,
            cache_write: whole.cache_write_tokens,
            cache_read: whole.cache_read_tokens,
        },
        "the two stops do not add up to the whole transcript"
    );
    // Issue #62: `recap` shows the same tokens the host reports for the two
    // turns, and the model.
    let recap: Value = serde_json::from_str(&run(Command::new(env!("CARGO_BIN_EXE_langspan"))
        .arg("--state-dir")
        .arg(&state)
        .args(["recap", "live", "--json"])))
    .unwrap();
    let sessions = recap["outcome"]["recap"]["sessions"].as_array().unwrap();
    let mine = sessions.iter().find(|s| s["session_id"] == own.as_str());
    let shown = &mine.unwrap_or_else(|| panic!("{recap:#}"))["usage"];
    let host =
        |key: &str| first["usage"][key].as_u64().unwrap() + second["usage"][key].as_u64().unwrap();
    eprintln!("recap usage: {shown}");
    assert_eq!(shown["turns"], 2, "{shown}");
    assert!(shown["model"].as_str().is_some(), "{shown}");
    assert_eq!(shown["tokens"]["input"], host("input_tokens"), "{shown}");
    assert_eq!(shown["tokens"]["output"], host("output_tokens"), "{shown}");
    assert_eq!(
        shown["tokens"]["cache_write"],
        host("cache_creation_input_tokens"),
        "{shown}"
    );
    assert_eq!(
        shown["tokens"]["cache_read"],
        host("cache_read_input_tokens"),
        "{shown}"
    );
    let mut pending = vec![state.clone()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.is_file() && !path.ends_with("daemon.sock") {
                let bytes = fs::read(&path).unwrap();
                for marker in MARKERS {
                    assert!(
                        !bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                        "{marker} is in {}",
                        path.display()
                    );
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&base);
}
