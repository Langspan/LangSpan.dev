use super::*;
use langspan::protocol::Request;
use langspan_core::{Command, Outcome};

fn recorded_events(state: &Path) -> Vec<Value> {
    let request = Request::new(
        "events",
        Command::Events {
            after: 0,
            limit: 1000,
        },
    );
    let Outcome::Events { events } = langspan::ipc::client::call(state, &request)
        .unwrap()
        .outcome
    else {
        panic!("expected events");
    };
    events
        .into_iter()
        .map(|record| serde_json::to_value(record.event).unwrap())
        .collect()
}

fn deliver(group: &Value, name: &str, body: &Value, root: &Path) -> (Value, String) {
    let entry = &group[name][0];
    let command = entry.get("hooks").map_or(entry, |hooks| &hooks[0])["command"]
        .as_str()
        .unwrap();
    let mut shell = Process::new("/bin/sh");
    shell
        .arg("-c")
        .arg(command)
        .current_dir(root.join(".agents"))
        .env("LANGSPAN_AUTOSTART", "off");
    let out = support::hook_output(&mut shell, body);
    assert!(out.status.success(), "{out:?}");
    (
        serde_json::from_slice(&out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn both_groups(separate: bool) {
    let f = Fixture::new();
    f.captured_repository();
    let state = f.base.join("state");
    let other = if separate {
        f.base.join("other")
    } else {
        state.clone()
    };
    let _daemon = separate.then(|| support::coordinator(&other));
    let home = f.base.join("home");
    hooks(&state, &f.root(), "install", &["--apply"]);
    langspan(
        &other,
        &[
            "install",
            "--home",
            home.to_str().unwrap(),
            "--hosts",
            "antigravity",
            "--apply",
        ],
    );
    let read =
        |path: PathBuf| -> Value { serde_json::from_slice(&fs::read(path).unwrap()).unwrap() };
    let project = read(f.root().join(".agents/hooks.json"));
    let user = read(home.join(".gemini/config/hooks.json"));
    let mut loaded = project.as_object().unwrap().clone();
    loaded.extend(user.as_object().unwrap().clone());
    let start = captured_event("session-start.json", &f.root());
    let mut post = captured_event("post-edit-file.json", &f.root());
    post["conversationId"] = start["conversationId"].clone();
    let mut briefs = 0;
    let mut placed_bytes = 0;
    for (name, body) in [
        ("SessionStart", start),
        ("PreToolUse", before(post.clone())),
        ("PostToolUse", post),
    ] {
        if name == "PostToolUse" {
            fs::write(
                f.root().join("main.py"),
                MAIN.replace("add(2, 3)", "add(2, 4)"),
            )
            .unwrap();
        }
        for (group_name, group) in &loaded {
            let (reply, diagnostic) = deliver(group, name, &body, &f.root());
            if group_name == "langspan" {
                assert!(diagnostic.contains("deferred_to_project"), "{diagnostic}");
                assert_eq!(
                    reply,
                    if name == "PreToolUse" {
                        json!({"decision":"allow"})
                    } else {
                        json!({})
                    }
                );
            }
            briefs += usize::from(reply.to_string().contains("Your LangSpan session"));
            if let Some(context) = reply
                .pointer("/injectSteps/0/systemMessage/systemMessage")
                .and_then(Value::as_str)
            {
                placed_bytes += context.len();
            }
        }
    }
    let events = recorded_events(&state);
    for kind in [
        "session_registered",
        "operation_observed",
        "lease_granted",
        "lease_completed",
    ] {
        assert_eq!(
            events.iter().filter(|e| e["type"] == kind).count(),
            1,
            "{kind}: {events:?}"
        );
    }
    assert_eq!(briefs, 1, "one session ID");
    assert!(placed_bytes > 0);
    let context: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "context_added")
        .map(|e| (e["turn"].as_bool().unwrap(), e["bytes"].as_u64().unwrap()))
        .collect();
    assert_eq!(context, [(true, 0), (false, placed_bytes as u64)]);
    if separate {
        let events = recorded_events(&other);
        assert!(
            !events.iter().any(|e| matches!(
                e["type"].as_str(),
                Some(
                    "operation_observed" | "session_registered" | "lease_granted" | "context_added"
                )
            )),
            "{events:?}"
        );
    }
}

#[test]
fn both_groups_record_one_delivery_on_the_same_coordinator() {
    both_groups(false);
}

#[test]
fn both_groups_deliver_only_to_their_own_coordinator() {
    both_groups(true);
}

fn uncovered_project(change: impl FnOnce(&mut Value, &Fixture)) {
    let f = Fixture::new();
    let state = f.base.join("state");
    hooks(&state, &f.root(), "install", &["--apply"]);
    let file = f.root().join(".agents/hooks.json");
    let mut settings = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    change(&mut settings, &f);
    fs::write(file, settings.to_string()).unwrap();
    let (coverage, _) = user_hook(&state, "PreToolUse", &event("pre-replace.json", &f.root()));
    assert!(coverage.starts_with("admitted:"), "{coverage}");
    assert!(
        recorded_events(&state)
            .iter()
            .any(|e| e["type"] == "lease_granted")
    );
}

#[test]
fn other_root_does_not_cover_event() {
    uncovered_project(|settings, f| {
        let command = &mut settings["langspan-project"]["PreToolUse"][0]["hooks"][0]["command"];
        *command = json!(
            command
                .as_str()
                .unwrap()
                .replace(f.root().to_str().unwrap(), "/other-root")
        );
    });
}

#[test]
fn stale_executable_does_not_cover_event() {
    uncovered_project(|settings, _| {
        let command = &mut settings["langspan-project"]["PreToolUse"][0]["hooks"][0]["command"];
        *command = json!(
            command
                .as_str()
                .unwrap()
                .replace(env!("CARGO_BIN_EXE_langspan"), "/old/langspan")
        );
    });
}

#[test]
fn unmatched_tool_does_not_cover_event() {
    uncovered_project(|settings, _| {
        settings["langspan-project"]["PreToolUse"][0]["matcher"] = json!("read_file")
    });
}
