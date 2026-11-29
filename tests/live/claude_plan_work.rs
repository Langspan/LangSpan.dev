#![cfg(unix)]
//! Issue #34, against the real Claude Code CLI: `langspan plan` splits three
//! planned units into two groups, a person dispatches one group to each of
//! two real Claude Code sessions, and each session admits its group's files
//! at the same time. Neither admission is refused, and a second `plan` then
//! lists each group's files as held by the session it went to.
//!
//! The owner runs it; it calls a real model and is never part of the fast
//! suite:
//!
//! ```text
//! LANGSPAN_LIVE_CLAUDE=1 cargo nextest run --test claude_plan_work --run-ignored only --no-capture
//! ```
//!
//! It uses the `claude` on `PATH` and that CLI's own sign-in
//! (`CLAUDE_CONFIG_DIR` as the caller set it). The sessions run with
//! `--permission-mode default`; each one's allowed-tools list names only the
//! one `langspan` command it runs and `sleep`, so no prompt is approved by
//! any mechanism. Both sessions are real Claude Code sessions.

use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

#[path = "../support/mod.rs"]
mod support;

use support::git;

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

const NET: &str = "pub fn upload(body: &str) -> usize {\n    body.len()\n}\n";
const CLI: &str = "pub fn run() -> usize {\n    upload(\"x\")\n}\n";
const UI: &str = "pub fn render() -> &'static str {\n    \"ready\"\n}\n";

/// What a headless session called and answered.
fn summary(out: &str) -> (Vec<String>, String) {
    let events: Vec<Value> = out
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let tools = events
        .iter()
        .filter(|e| e["type"] == "assistant")
        .flat_map(|e| {
            e["message"]["content"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|item| item["type"] == "tool_use")
        .map(|item| format!("{} {}", item["name"], item["input"]))
        .collect();
    let answer = events
        .iter()
        .rev()
        .find_map(|e| {
            (e["type"] == "result").then(|| e["result"].as_str().unwrap_or("").to_owned())
        })
        .unwrap_or_default();
    (tools, answer)
}

#[test]
#[ignore = "calls the real Claude Code CLI and a model; the owner runs it"]
fn two_real_sessions_work_the_groups_plan_gives_with_no_conflicting_admission() {
    if std::env::var("LANGSPAN_LIVE_CLAUDE").as_deref() != Ok("1") {
        eprintln!("skipped: set LANGSPAN_LIVE_CLAUDE=1 to run against the real claude");
        return;
    }
    let base = std::env::temp_dir().join(format!("ls-live-plan-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let (root, state) = (base.join("work"), base.join("state"));
    for (path, content) in [("src/net.rs", NET), ("src/cli.rs", CLI), ("src/ui.rs", UI)] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    let _daemon = support::coordinator(&state);
    let langspan = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_langspan"));
        c.env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&state);
        c
    };
    run(langspan()
        .args([
            "hooks",
            "install",
            "claude-code",
            "--workspace",
            "live",
            "--root",
        ])
        .arg(&root)
        .arg("--apply"));
    let hook = |event: Value| {
        let output = support::hook_call(&state, "claude-code", "live", &root, &[], &event);
        assert!(output.status.success(), "{output:?}");
    };
    // A session that starts the workspace's index and does no work.
    hook(
        json!({"session_id": "starter-0034", "cwd": root, "hook_event_name": "SessionStart",
                "source": "startup", "transcript_path": "/dev/null"}),
    );
    support::wait_for("the index", Duration::from_secs(60), || {
        let text = run(langspan().args(["graph", "references", "live", "upload", "--json"]));
        let answer: Value = serde_json::from_str(&text).unwrap();
        let found = answer["outcome"]["coverage"]["scanned"] == true
            && answer["outcome"]["coverage"]["current_files"] == 3;
        found.then_some(()).ok_or(text)
    });

    // The person's plan: three units. `net` changes the file that defines
    // `upload`, `cli` the file that calls it, `ui` a file that does neither.
    let units = base.join("units.json");
    let planned = json!([
        {"id": "net", "paths": ["src/net.rs"]},
        {"id": "cli", "paths": ["src/cli.rs"]},
        {"id": "ui", "paths": ["src/ui.rs"]},
    ]);
    fs::write(&units, planned.to_string()).unwrap();
    let plan = || -> Value {
        let text = run(langspan()
            .args(["plan", "live", "--units"])
            .arg(&units)
            .arg("--json"));
        let page: Value = serde_json::from_str(&text).unwrap();
        page["outcome"].clone()
    };
    let before = plan();
    println!("plan: {before}");
    assert_eq!(
        before["groups"],
        json!([["net", "cli"], ["ui"]]),
        "{before}"
    );
    assert_eq!(before["live"], json!([]));

    // The person dispatches group 1 (net, cli) to one session and group 2
    // (ui) to another, each with the one command its list names. Each keeps
    // running (a `sleep`) so its admission stays live while the plan is read
    // again.
    let sessions = [
        (
            "00000034-0000-4000-8000-000000000001",
            "src/net.rs src/cli.rs",
        ),
        ("00000034-0000-4000-8000-000000000002", "src/ui.rs"),
    ];
    let allowed = format!("Bash({} --state-dir:*)", env!("CARGO_BIN_EXE_langspan"));
    let mut running: Vec<_> = sessions
        .iter()
        .map(|(id, files)| {
            let command = format!(
                "{} --state-dir {} admit claude-code.{id} {files} --ttl-ms 60000 --request-id a-{}",
                env!("CARGO_BIN_EXE_langspan"),
                state.display(),
                &id[id.len() - 1..]
            );
            Command::new("claude")
                .current_dir(&root)
                .args([
                    "-p",
                    &format!(
                        "Run exactly this command with the Bash tool, once: {command}\n\
                         Then run `sleep 60` with the Bash tool and wait for it. Then reply DONE."
                    ),
                    "--permission-mode",
                    "default",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--session-id",
                    id,
                    "--allowedTools",
                    &allowed,
                    "Bash(sleep 60)",
                ])
                .env("LANGSPAN_STATE_DIR", &state)
                .env("LANGSPAN_AUTOSTART", "off")
                .env_remove("CLAUDE_CODE_ENTRYPOINT")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();

    // Both admissions granted while both sessions are running.
    let events = support::wait_for("both admissions", Duration::from_secs(180), || {
        let page: Value = serde_json::from_str(&run(
            langspan().args(["events", "--limit", "1000", "--json"])
        ))
        .unwrap();
        let granted = page["outcome"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"]["type"] == "lease_granted")
            .count();
        (granted >= 2)
            .then_some(page.clone())
            .ok_or(page.to_string())
    });
    let after = plan();
    println!("plan with both admissions live: {after}");

    let mut transcripts = String::new();
    for (child, (id, _)) in running.drain(..).zip(&sessions) {
        let mut child = child;
        let _ = child.kill();
        let output = child.wait_with_output().unwrap();
        let (tools, answer) = summary(&String::from_utf8_lossy(&output.stdout));
        println!("session {id}: tools {tools:?}\n  answer: {answer}");
        assert!(
            tools.iter().any(|tool| tool.contains(" admit ")),
            "session {id} did not admit: {tools:?}"
        );
        transcripts += &format!("session {id}\ntools: {tools:?}\nanswer:\n{answer}\n\n");
    }
    // The owner retains these under `docs/evidence/` (issue #34).
    if let Some(dir) = std::env::var_os("LANGSPAN_LIVE_EVIDENCE_DIR") {
        let dir = Path::new(&dir);
        fs::write(
            dir.join("session-output.txt"),
            format!(
                "plan before dispatch:\n{before:#}\n\n{transcripts}plan with both admissions live:\n{after:#}\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("langspan-events.json"),
            serde_json::to_string_pretty(&events).unwrap(),
        )
        .unwrap();
    }

    let refused = events["outcome"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["event"]["type"] == "write_refused")
        .count();
    assert_eq!(refused, 0, "an admission was refused: {events}");
    let held: Vec<(String, String)> = after["live"]
        .as_array()
        .unwrap()
        .iter()
        .map(|held| {
            (
                held["unit"].as_str().unwrap().to_owned(),
                held["holder"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    for (unit, session) in [("net", 0), ("cli", 0), ("ui", 1)] {
        let holder = format!("claude-code.{}", sessions[session].0);
        assert!(
            held.contains(&(unit.to_owned(), holder.clone())),
            "{unit} is not listed as held by {holder}: {after}\nstate kept in {}",
            base.display()
        );
    }
    let _ = fs::remove_dir_all(&base);
}
