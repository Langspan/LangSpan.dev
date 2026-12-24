use super::*;
use serde_json::json;

const GROK_SESSION: &str = "0b7f3c1e-5a2d-4c9b-8e61-3f0d2a9c7b14";

impl Fixture {
    fn user_start(&self, caller: &[&str]) -> (String, Value) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/claude-code-2.1.336-swarm/session-start.json");
        let mut body: Value = serde_json::from_str(
            &fs::read_to_string(path)
                .unwrap()
                .replace("/work/demo", self.root().to_str().unwrap()),
        )
        .unwrap();
        body["session_id"] = GROK_SESSION.into();
        let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
        support::in_home(&mut command, &self.base.join("home"))
            .env("LANGSPAN_AUTOSTART", "off")
            .env("LANGSPAN_TEST_HOST_PID", "")
            .env_remove("CLAUDE_CODE_SESSION_ATTENDED")
            .env("LANGSPAN_SWARM", SWARM)
            .env("LANGSPAN_SWARM_MEMBER", "grok-2")
            .env("TMUX_PANE", "%2")
            .env_remove("GROK_HOOK_EVENT")
            .current_dir(self.root())
            .args(["hook", "claude-code", "--state-dir"])
            .arg(self.state())
            .args(caller);
        let output = support::hook_output(&mut command, &body);
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let log = String::from_utf8_lossy(&output.stderr).into_owned();
        (log, serde_json::from_str(&stdout).unwrap_or(Value::Null))
    }
}

#[test]
fn a_native_grok_member_joins_where_a_project_claude_hook_is_installed() {
    let f = Fixture::new(&FILES);
    let mut install = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut install, &f.base.join("home"))
        .env("LANGSPAN_AUTOSTART", "off")
        .args(["hooks", "install", "claude-code", "--workspace", WORKSPACE])
        .arg("--root")
        .arg(f.root())
        .arg("--state-dir")
        .arg(f.state())
        .arg("--apply");
    let installed = install.output().unwrap();
    assert!(installed.status.success(), "{installed:?}");
    let mut members = roster();
    members[1].name = "grok-2".into();
    members[1].host = "grok".into();
    members[1].session_id = "grok.20000000-0000-4000-8000-000000000000".into();
    f.start_with(members);
    let pane = json!({"op":"observe_swarm","swarm_id":SWARM,
        "step":{"step":"started","member":"grok-2","pane_id":"%2","pid":1}});
    assert!(!matches!(
        f.call("pane", serde_json::from_value(pane).unwrap()),
        Outcome::Error { .. }
    ));

    let (log, _) = f.user_start(&[]);
    assert!(log.contains("deferred_to_project"), "{log}");
    assert_eq!(f.joined(), 0, "the plain user hook still defers");

    let (log, reply) = f.user_start(&["--caller", "grok"]);
    let grok = format!("grok.{GROK_SESSION}");
    assert!(
        f.events().iter().any(|event| matches!(event,
            Event::SwarmMemberRebound { member, to, .. } if member == "grok-2" && *to == grok)),
        "{log}"
    );
    let context = context(&reply);
    assert!(
        context.starts_with(&format!("Your LangSpan session ID is grok.{GROK_SESSION}."))
            && context.contains("grok-2"),
        "{context}"
    );
}
