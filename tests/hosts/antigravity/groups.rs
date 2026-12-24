use super::*;
use langspan::protocol::Request;
use langspan_core::{Command, Outcome};

fn call(state: &Path, key: &str, op: Value) -> Outcome {
    let request = Request::new(key, serde_json::from_value(op).unwrap());
    let result = langspan::ipc::client::call(state, &request)
        .unwrap()
        .outcome;
    assert!(!matches!(result, Outcome::Error { .. }), "{result:?}");
    result
}

pub(super) fn reserve(state: &Path, root: &Path) {
    reserve_with(
        state,
        root,
        json!([{"name":"agy-1","host":"antigravity","session_id":"antigravity.reserved","lead":true}]),
    );
}

fn reserve_worker(state: &Path, root: &Path) {
    reserve_with(
        state,
        root,
        json!([
            {"name":"claude-1","host":"claude-code","session_id":"claude-code.lead","lead":true},
            {"name":"agy-1","host":"antigravity","session_id":"antigravity.reserved","lead":false},
        ]),
    );
}

fn reserve_with(state: &Path, root: &Path, members: Value) {
    call(
        state,
        "workspace",
        json!({"op":"workspace_register","workspace_id":"work","root":root}),
    );
    call(
        state,
        "start",
        json!({"op":"swarm_start","workspace_id":"work","swarm_id":"s1","members":members}),
    );
    call(
        state,
        "pane",
        json!({"op":"observe_swarm","swarm_id":"s1","step":{
        "step":"started","member":"agy-1","pane_id":"%1","pid":1}}),
    );
}

pub(super) fn recorded_events(state: &Path) -> Vec<Value> {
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

pub(super) fn deliver(group: &Value, name: &str, body: &Value, root: &Path) -> (Value, String) {
    let entry = &group[name][0];
    let command = entry.get("hooks").map_or(entry, |hooks| &hooks[0])["command"]
        .as_str()
        .unwrap();
    let mut shell = Process::new("/bin/sh");
    shell
        .arg("-c")
        .arg(command)
        .current_dir(root.join(".agents"))
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_SWARM", "s1")
        .env("LANGSPAN_SWARM_MEMBER", "agy-1")
        .env("TMUX_PANE", "%1");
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
    reserve_worker(&state, &f.root());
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
            briefs += usize::from(reply.to_string().contains("agy-1"));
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
        "swarm_join_observed",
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
    assert_eq!(briefs, 1, "one swarm brief");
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
                    "operation_observed"
                        | "session_registered"
                        | "swarm_join_observed"
                        | "lease_granted"
                        | "context_added"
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

#[test]
fn legacy_group_does_not_cover_event() {
    uncovered_project(|settings, _| {
        settings["langspan"] = settings
            .as_object_mut()
            .unwrap()
            .remove("langspan-project")
            .unwrap();
    });
}

#[test]
fn disabled_legacy_group_is_pruned_on_migrate_and_remove() {
    let f = Fixture::new();
    let root = f.root();
    let state = f.base.join("state");
    let file = root.join(".agents/hooks.json");
    hooks(&state, &root, "install", &["--apply"]);
    let installed: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut legacy = json!({"langspan": installed["langspan-project"], "owner":{"enabled":false}});
    legacy["langspan"]["enabled"] = json!(false);
    for action in ["install", "remove"] {
        fs::write(&file, legacy.to_string()).unwrap();
        hooks(&state, &root, action, &["--apply"]);
        let remaining: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(
            remaining.get("langspan").is_none(),
            "{action} left {}",
            remaining["langspan"]
        );
        assert_eq!(remaining["owner"], json!({"enabled":false}));
        if action == "install" {
            assert_eq!(remaining["langspan-project"]["enabled"], false);
        }
    }
}

#[test]
fn legacy_project_group_migrates_and_either_group_can_be_removed() {
    let f = Fixture::new();
    let root = f.root();
    let state = f.base.join("state");
    let file = root.join(".agents/hooks.json");
    hooks(&state, &root, "install", &["--apply"]);
    let installed: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let group = installed.as_object().unwrap().values().next().unwrap();
    let legacy = json!({"langspan":group, "owner":{"enabled":false}});
    fs::write(&file, legacy.to_string()).unwrap();
    hooks(&state, &root, "install", &["--apply"]);
    let updated: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(
        updated.get("langspan-project").is_some(),
        "reinstall kept the legacy group"
    );
    assert!(updated.get("langspan").is_none());
    for settings in [updated, legacy] {
        fs::write(&file, settings.to_string()).unwrap();
        hooks(&state, &root, "remove", &["--apply"]);
        let remaining: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(remaining, json!({"owner":{"enabled":false}}));
    }
}
