use super::*;
use serde_json::json;

const MARK: &str = " # langspan-managed:antigravity:user:v2";

fn launch(
    f: &Fixture,
    group: &str,
    event: &str,
    command: impl FnOnce(&Fixture, &str) -> String,
) -> std::process::Output {
    fake_agy(f, "1.5.25");
    install_agy(f);
    let exe = env!("CARGO_BIN_EXE_langspan");
    let canonical = format!(
        "'{exe}' hook antigravity --event {event} --state-dir '{}'",
        f.state().display()
    );
    let entry = json!({"type":"command","command":command(f, &canonical)});
    let path = f.home().join(".gemini/config/hooks.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let user = json!({group:{event:[{"matcher":"*","hooks":[{"type":"command","command":"true"},entry]}]}});
    fs::write(&path, user.to_string()).unwrap();
    cli(f)
        .args(["swarm", "start", "--lead", "antigravity", "--json"])
        .output()
        .unwrap()
}

fn refuses(label: &str, group: &str, command: impl FnOnce(&Fixture, &str) -> String) {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let event = "PreToolUse";
    let out = launch(&f, group, event, command);
    let path = f.home().join(".gemini/config/hooks.json");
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
fn renamed_binary() {
    refuses("a renamed binary", "personal", |f, _| {
        format!(
            "langspan-0.53 hook --event PreToolUse --state-dir '{}' antigravity",
            f.state().display()
        )
    });
}

fn shell_invocation(prefix: &str) {
    for args in [
        "hook antigravity --event PreToolUse",
        "hook --event PreToolUse antigravity",
    ] {
        refuses(prefix, "personal", |f, _| {
            format!("{prefix} {args} --state-dir '{}'", f.state().display())
        });
    }
}

#[test]
fn shell_variable() {
    shell_invocation(r#"BIN=langspan; "$BIN""#);
}

#[test]
fn escaped_binary() {
    shell_invocation(r"\langspan");
}

#[test]
fn relative_legacy_state() {
    refuses("a relative v1 state directory", "personal", |f, body| {
        format!(
            "{} # langspan-managed:antigravity:user:v1",
            body.replace(f.state().to_str().unwrap(), "state")
        )
    });
}

#[test]
fn unrelated_command_launches() {
    if !require_tmux() {
        return;
    }
    let f = Fixture::new();
    let out = launch(&f, "personal", "PreToolUse", |_, _| "echo ready".into());
    assert!(out.status.success(), "{out:?}");
    assert!(f.tmux(&["list-sessions"]).status.success());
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
