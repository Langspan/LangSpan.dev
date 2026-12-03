//! `langspan run plan` (ADR 0063) against a real coordinator, with a stand-in
//! `claude` on PATH that records how it was called and answers as Claude
//! Code's JSON output does. No model runs.
#![cfg(unix)]

mod support;

use std::{fs, os::unix::fs::PermissionsExt, process::Command};

const CLAUDE: &str = r#"#!/bin/sh
for arg in "$@"; do printf '%s\n' "$arg"; done > "$RUN_PLAN_RECORD/args"
pwd -P > "$RUN_PLAN_RECORD/cwd"
cat > "$RUN_PLAN_RECORD/prompt"
cat <<'JSON'
{"type":"result","subtype":"success","result":"Here is the plan.\n{\"pieces\":[{\"title\":\"Backoff in retry()\",\"prompt\":\"Add exponential backoff.\",\"files\":[\"src/retry.rs\"]},{\"title\":\"Cap at 5 s\",\"prompt\":\"Cap the wait at 5 s.\",\"files\":[\"src/retry.rs\",\"tests/retry.rs\"]},{\"title\":\"README limit\",\"prompt\":\"Document the limit.\",\"files\":[\"README.md\"]}]}"}
JSON
"#;

#[test]
fn a_planner_drafts_pieces_and_langspan_joins_those_that_share_files() {
    let base = support::scratch_path("run-plan");
    fs::create_dir_all(&base).unwrap();
    let state = base.join("state");
    support::private_dir(&state);
    let (bin, record, root) = (base.join("bin"), base.join("record"), base.join("api"));
    for dir in [&bin, &record, &root] {
        fs::create_dir_all(dir).unwrap();
    }
    let claude = bin.join("claude");
    fs::write(&claude, CLAUDE).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    let _daemon = support::coordinator(&state);
    let register = langspan::protocol::Request::new(
        "register",
        langspan_core::Command::WorkspaceRegister {
            workspace_id: "api".into(),
            root: fs::canonicalize(&root).unwrap().display().to_string(),
        },
    );
    langspan::client::call(&state, &register).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |json: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .args(["--state-dir", state.to_str().unwrap(), "run", "plan", "api"])
            .args(["--task", "Add backoff to retry, cap it, document it"])
            .args(["--root", root.to_str().unwrap()])
            .env("PATH", &path)
            .env("RUN_PLAN_RECORD", &record)
            .env("LANGSPAN_AUTOSTART", "off");
        if json {
            command.arg("--json");
        }
        command.output().unwrap()
    };
    let out = run(false);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("3 pieces in 2 groups"), "{text}");
    assert!(text.contains("Saved the plan: "), "{text}");
    let args = fs::read_to_string(record.join("args")).unwrap();
    assert!(args.contains("-p\n--permission-mode\nplan\n"), "{args}");
    assert!(args.contains("--setting-sources\nuser\n"), "{args}");
    assert!(
        fs::read_to_string(record.join("prompt"))
            .unwrap()
            .contains("The task:\nAdd backoff")
    );
    assert_eq!(
        fs::read_to_string(record.join("cwd")).unwrap().trim(),
        fs::canonicalize(&root).unwrap().to_str().unwrap()
    );

    let out = run(true);
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["pieces"].as_array().unwrap().len(), 3);
    let groups = &value["check"]["groups"];
    assert_eq!(groups, &serde_json::json!([["1", "2"], ["3"]]), "{value}");
    let saved = value["plan"].as_str().unwrap();
    let mode = fs::metadata(saved).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let _ = fs::remove_dir_all(&base);
}
