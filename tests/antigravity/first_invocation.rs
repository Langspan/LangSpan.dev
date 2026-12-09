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

    fn reply_holds_the_brief(&self, name: &str, body: &Value) -> bool {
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

    fn tool_call_of_the_same_conversation(&self) -> Value {
        let mut post = captured_event("post-edit-file.json", &self.f.root());
        post["conversationId"] = self.invocation["conversationId"].clone();
        before(post)
    }
}

const ANTIGRAVITY_PROJECT_GROUP: &str = "langspan-project";

#[test]
fn the_first_invocation_binds_the_reserved_member_and_briefs_it_once() {
    let m = Member::new();
    assert!(m.reply_holds_the_brief("PreInvocation", &m.invocation));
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
    let repeated_delivery = m.invocation.clone();
    let mut later_model_call = m.invocation.clone();
    later_model_call["invocationNum"] = 1.into();
    let mut next_prompt = m.invocation.clone();
    next_prompt["lastUserInput"] = "Now add a docstring to multiply.".into();
    next_prompt["initialNumSteps"] = 7.into();
    for body in [&repeated_delivery, &later_model_call, &next_prompt] {
        assert!(!m.reply_holds_the_brief("PreInvocation", body), "{body}");
    }
    assert_eq!(m.joins(), joins);
}

#[test]
fn a_tool_call_before_the_first_invocation_does_not_bind() {
    let m = Member::new();
    m.reply_holds_the_brief("PreToolUse", &m.tool_call_of_the_same_conversation());
    assert!(m.joins().is_empty(), "{:?}", m.joins());
    assert!(m.reply_holds_the_brief("PreInvocation", &m.invocation));
    assert_eq!(m.joins().len(), 2);
}

#[test]
fn a_second_conversation_in_the_pane_does_not_bind() {
    let m = Member::new();
    assert!(m.reply_holds_the_brief("PreInvocation", &m.invocation));
    let joins = m.joins();
    let mut other = m.invocation.clone();
    other["conversationId"] = "00000000-0000-4000-8000-0000000000b2".into();
    assert!(!m.reply_holds_the_brief("PreInvocation", &other));
    assert_eq!(m.joins(), joins);
}
