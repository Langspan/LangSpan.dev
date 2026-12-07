use super::*;
use serde_json::json;

const MARK: &str = " # langspan-managed:antigravity:user:v2";

fn refuses(label: &str, group: &str, command: impl FnOnce(&Fixture, &str) -> String) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    fake_agy(&f, "1.5.25");
    install_agy(&f);
    let event = "PreToolUse";
    let exe = env!("CARGO_BIN_EXE_langspan");
    let canonical = format!(
        "'{exe}' hook antigravity --event {event} --state-dir '{}'",
        f.state().display()
    );
    let entry = json!({"type":"command","command":command(&f, &canonical)});
    let path = f.home().join(".gemini/config/hooks.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let user = json!({group:{event:[{"matcher":"*","hooks":[{"type":"command","command":"true"},entry]}]}});
    fs::write(&path, user.to_string()).unwrap();
    let out = cli(&f)
        .args(["swarm", "start", "--lead", "antigravity", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "swarm started with {label}");
    let error = String::from_utf8_lossy(&out.stderr);
    for expected in [
        path.to_str().unwrap(),
        group,
        event,
        "langspan-project",
        "remove the entry",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    assert!(!f.tmux(&["list-sessions"]).status.success());
}

#[test]
fn hand_edited_marker() {
    refuses("a hand-edited marker", "langspan", |_, _| {
        format!("true{MARK}")
    });
}

#[test]
fn copied_project_command() {
    refuses("a copied project command", "langspan", |f, _| {
        let file = f.root().join(".agents/hooks.json");
        let project: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        project["langspan-project"]["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .into()
    });
}

#[test]
fn unmarked_under_another_name() {
    refuses("an unmarked LangSpan command", "personal", |_, _| {
        "langspan hook antigravity".into()
    });
}

#[test]
fn reordered_arguments() {
    refuses("reordered arguments", "langspan", |_, body| {
        format!(
            "{}{MARK}",
            body.replace(" --event PreToolUse", "") + " --event PreToolUse"
        )
    });
}

#[test]
fn current_marker_with_workspace() {
    refuses("an explicit workspace", "langspan", |_, body| {
        format!("{body} --workspace 'agy-team'{MARK}")
    });
}
