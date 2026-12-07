//! An agy swarm member joins at the first hook that delivers its briefing:
//! `SessionStart` or, when agy sends none, the first model call of a prompt
//! (issue #1347). Each event goes through the installed project command.
use super::groups::{deliver, recorded_events, reserve};
use super::*;

struct Member {
    f: Fixture,
    state: PathBuf,
    project: Value,
    invocation: Value,
}

impl Member {
    fn new() -> Self {
        let f = Fixture::new();
        f.captured_repository();
        let state = f.base.join("state");
        hooks(&state, &f.root(), "install", &["--apply"]);
        let project =
            serde_json::from_slice(&fs::read(f.root().join(".agents/hooks.json")).unwrap())
                .unwrap();
        reserve(&state, &f.root());
        let invocation = captured_event("pre-invocation.json", &f.root());
        Self {
            f,
            state,
            project,
            invocation,
        }
    }

    /// The project group's reply to `body` and whether it holds the brief.
    fn send(&self, name: &str, body: &Value) -> bool {
        let (reply, _) = deliver(
            &self.project[ANTIGRAVITY_PROJECT_GROUP],
            name,
            body,
            &self.f.root(),
        );
        reply.to_string().contains("agy-1")
    }

    fn joins(&self) -> Vec<Value> {
        recorded_events(&self.state)
            .into_iter()
            .filter(|e| {
                matches!(
                    e["type"].as_str(),
                    Some("swarm_member_rebound" | "swarm_member_joined" | "swarm_join_observed")
                )
            })
            .collect()
    }

    /// A tool call of the same conversation.
    fn tool_call(&self) -> Value {
        let mut post = captured_event("post-edit-file.json", &self.f.root());
        post["conversationId"] = self.invocation["conversationId"].clone();
        before(post)
    }
}

const ANTIGRAVITY_PROJECT_GROUP: &str = "langspan-project";

#[test]
fn the_first_invocation_binds_the_reserved_member_and_briefs_it_once() {
    let m = Member::new();
    assert!(m.send("PreInvocation", &m.invocation), "the brief");
    let joins = m.joins();
    assert_eq!(
        joins
            .iter()
            .map(|e| e["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["swarm_member_rebound", "swarm_join_observed"],
        "{joins:?}"
    );
    assert_eq!(joins[1]["host_event"], "PreInvocation");
    // The same delivery again, a later model call and the next prompt bind
    // nothing new and repeat no brief.
    let mut later = m.invocation.clone();
    later["invocationNum"] = 1.into();
    let mut next = m.invocation.clone();
    next["lastUserInput"] = "Now add a docstring to multiply.".into();
    next["initialNumSteps"] = 7.into();
    for body in [&m.invocation, &later, &next] {
        assert!(!m.send("PreInvocation", body), "{body}");
    }
    assert_eq!(m.joins(), joins);
}

#[test]
fn a_tool_call_before_the_first_invocation_does_not_bind() {
    let m = Member::new();
    m.send("PreToolUse", &m.tool_call());
    assert!(m.joins().is_empty(), "{:?}", m.joins());
    assert!(m.send("PreInvocation", &m.invocation), "the brief");
    assert_eq!(m.joins().len(), 2);
}

#[test]
fn a_second_conversation_in_the_pane_does_not_bind() {
    let m = Member::new();
    assert!(m.send("PreInvocation", &m.invocation));
    let joins = m.joins();
    let mut other = m.invocation.clone();
    other["conversationId"] = "00000000-0000-4000-8000-0000000000b2".into();
    assert!(!m.send("PreInvocation", &other));
    assert_eq!(m.joins(), joins);
}
