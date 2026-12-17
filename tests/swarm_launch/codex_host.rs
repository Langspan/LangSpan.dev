use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn main_checkout() -> PathBuf {
    let out = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let common = String::from_utf8(out.stdout).unwrap();
    Path::new(common.trim()).parent().unwrap().to_owned()
}

fn hook_groups() -> serde_json::Map<String, Value> {
    let mut path = main_checkout().join(".codex/hooks.json");
    if !path.exists() {
        path = Path::new(&std::env::var_os("HOME").unwrap()).join(".codex/hooks.json");
    }
    let config: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    config["hooks"].as_object().unwrap().clone()
}

fn member(args: &[String]) -> i32 {
    let root = std::env::current_dir().unwrap();
    let command = json!([
        args,
        std::fs::canonicalize(&root).unwrap().to_str().unwrap(),
        std::env::var("LANGSPAN_SWARM").unwrap(),
        std::env::var("LANGSPAN_SWARM_MEMBER").unwrap()
    ]);
    std::fs::write(root.join("pane-command"), command.to_string()).unwrap();
    let hooks = hook_groups();
    let name = root.file_name().unwrap().to_str().unwrap();
    let session = if name == "work" { "replay" } else { name };
    let work = root.join("begin-assignment");
    let events: &[&str] = if work.is_file() {
        &["SessionStart"]
    } else {
        &["SessionStart", "PermissionRequest"]
    };
    for &event in events {
        let body = json!({"session_id": session, "cwd": root.to_str().unwrap(),
                          "hook_event_name": event, "source": "startup", "tool_name": "Bash",
                          "tool_input": {"command": "pwd"}});
        let groups = hooks.get(event).cloned().unwrap_or(json!([]));
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                let mut child = Command::new("/bin/sh")
                    .args(["-c", hook["command"].as_str().unwrap()])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(body.to_string().as_bytes())
                    .unwrap();
                let output = child.wait_with_output().unwrap();
                assert!(output.status.success(), "{event} hook: {output:?}");
                let stdout = String::from_utf8(output.stdout).unwrap();
                if event == "SessionStart" {
                    std::fs::write(root.join("start-reply"), &stdout).unwrap();
                }
                assert!(
                    event != "PermissionRequest" || ["", "{}"].contains(&stdout.trim()),
                    "The observer must leave the host's approval decision to the owner"
                );
            }
        }
    }
    let mut screen = crate::support::stand_in::output();
    if work.is_file() {
        let status = Command::new(work)
            .arg(format!("codex.{session}"))
            .arg(args.last().unwrap())
            .status()
            .unwrap();
        assert!(status.success(), "worker did not begin: {status}");
    }
    writeln!(screen, "Would you like to run the following command?").unwrap();
    screen.flush().unwrap();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).unwrap();
    0
}

fn inspect_hooks() -> i32 {
    let root = std::env::current_dir().unwrap();
    let events = hook_groups();
    let marker = root.join("inspection-mode");
    let mode = if marker.is_file() {
        std::fs::read_to_string(marker).unwrap()
    } else {
        "trusted".to_owned()
    };
    let mut rows = Vec::new();
    for (event, groups) in &events {
        let mut name = event[..1].to_lowercase();
        name.push_str(&event[1..]);
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                rows.push(json!({"eventName": name, "matcher": group.get("matcher"),
                                 "handlerType": "command", "command": hook["command"],
                                 "enabled": true, "trustStatus": mode}));
            }
        }
    }
    let mut out = crate::support::stand_in::output();
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let result = match request["method"].as_str() {
            Some("initialize") => json!({}),
            Some("hooks/list") => {
                let hooks = if mode == "off" {
                    json!([])
                } else {
                    json!(rows)
                };
                json!({"data": [{"cwd": root.to_str().unwrap(), "errors": [], "hooks": hooks}]})
            }
            _ => continue,
        };
        writeln!(out, "{}", json!({"id": request["id"], "result": result})).unwrap();
        out.flush().unwrap();
    }
    0
}

pub fn serve(args: Vec<String>) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["--no-daemon", "app-server", "--listen", "stdio://"] => inspect_hooks(),
        ["--version"] => {
            writeln!(crate::support::stand_in::output(), "codex-cli 9.9.9").unwrap();
            0
        }
        ["--no-daemon"] | ["--no-daemon", _] => member(&args),
        _ => {
            eprintln!("Unexpected Codex argv: {args:?}");
            1
        }
    }
}

pub fn install(bin: &Path) {
    crate::support::write_executable(
        bin.join("codex"),
        crate::support::stand_in::script("codex", &[("LANGSPAN_AUTOSTART", "off")]),
    );
}
