//! Properties of swarm membership and Antigravity's hook groups (issues
//! #1339 and #1347). The terminal bugs whose fix is private to the `langspan`
//! crate are in `terminal/`, each compiled into the library's tests from a
//! `#[cfg(test)] #[path]` module beside the code it checks.
//!
//! - However a user-level settings file names its groups, it never hides the
//!   project's LangSpan hooks from a host that keeps one group of each name
//!   (#1339).
//! - An Antigravity member joins at the first hook of its pane that delivers
//!   a brief, whichever of the two that is; no other hook, pane or later
//!   conversation takes the place (#1347).

use crate::generators as g;
use langspan::install::{
    Presence, Registration, UserRegistration, Vendor, is_managed_for, managed_hooks, plan_for,
    plan_user_for,
};
use langspan_core::{Command, Event, Outcome, State, SwarmMemberState, apply, decide};
use proptest::prelude::*;
use serde_json::{Map, Value, json};

fn config() -> ProptestConfig {
    g::config(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/properties/terminal.txt"
        ),
        256,
    )
}

const AGY: Vendor = Vendor::Antigravity;

/// Groups the owner wrote by hand, in either file.
fn own_groups() -> impl Strategy<Value = Map<String, Value>> {
    prop::collection::btree_map(
        prop::sample::select(vec!["format-on-save", "audit", "notify"]),
        prop::sample::select(vec!["PreToolUse", "PostToolUse", "PreInvocation"]),
        0..=3,
    )
    .prop_map(|groups| {
        groups
            .into_iter()
            .map(|(name, event)| {
                let entry = json!({"type": "command", "command": "true"});
                (name.to_owned(), json!({event: [{"hooks": [entry]}]}))
            })
            .collect()
    })
}

fn project_registration(state_dir: &str) -> Registration {
    Registration {
        executable: "/opt/bin/langspan".into(),
        state_dir: state_dir.into(),
        workspace_id: "work".into(),
        root: "/repos/work".into(),
        share_prompt: true,
        code_briefing: true,
        presence: Presence::default(),
        outline_reads: false,
        usage: false,
    }
}

fn user_registration(state_dir: &str) -> UserRegistration {
    UserRegistration {
        executable: "/opt/bin/langspan".into(),
        state_dir: state_dir.into(),
        share_prompt: true,
        presence: Presence::default(),
        outline_reads: false,
        usage: false,
    }
}

/// What Antigravity 1.5.25 loads: one group of each name, the user-level one
/// when both files have it (observed in issue #1339).
fn loaded(user: &Value, project: &Value) -> Value {
    let mut groups = project.as_object().unwrap().clone();
    for (name, group) in user.as_object().unwrap() {
        groups.insert(name.clone(), group.clone());
    }
    Value::Object(groups)
}

/// One hook event of a conversation that runs in some pane of the swarm.
#[derive(Debug, Clone)]
struct Hook {
    conversation: usize,
    event: &'static str,
    own_pane: bool,
}

const CONVERSATIONS: [&str; 2] = ["antigravity.first", "antigravity.second"];

fn hooks() -> impl Strategy<Value = Vec<Hook>> {
    let hook = (
        0..CONVERSATIONS.len(),
        prop::sample::select(vec![
            "SessionStart",
            "PreInvocation",
            "PreToolUse",
            "PostToolUse",
            "Stop",
        ]),
        prop::bool::weighted(0.8),
    )
        .prop_map(|(conversation, event, own_pane)| Hook {
            conversation,
            event,
            own_pane,
        });
    prop::collection::vec(hook, 1..12)
}

struct Swarm {
    state: State,
}

impl Swarm {
    /// A swarm with a Claude Code lead and one started, unjoined agy member
    /// in pane `%2`, and both conversations registered.
    fn new() -> Self {
        let mut state = State::default();
        apply(&mut state, &Event::Booted { generation: 1 }).unwrap();
        let mut swarm = Self { state };
        swarm.ok(json!({"op":"workspace_register","workspace_id":"w","root":"/work/w"}));
        swarm.ok(json!({"op":"swarm_start","swarm_id":"s1","workspace_id":"w","members":[
            {"name":"claude-1","host":"claude-code","session_id":"claude-code.lead","lead":true},
            {"name":"agy-2","host":"antigravity","session_id":"antigravity.reserved","lead":false}
        ]}));
        swarm.ok(json!({"op":"observe_swarm","swarm_id":"s1",
            "step":{"step":"started","member":"agy-2","pane_id":"%2","pid":2}}));
        for id in CONVERSATIONS {
            swarm.ok(json!({"op":"session_register","workspace_id":"w","session_id":id}));
        }
        swarm
    }

    fn run(&mut self, command: Value) -> Outcome {
        let command: Command = serde_json::from_value(command).unwrap();
        let decision = decide(&self.state, &command, "req", 1);
        for event in &decision.events {
            apply(&mut self.state, event).unwrap();
        }
        decision.outcome
    }

    fn ok(&mut self, command: Value) {
        let outcome = self.run(command);
        assert!(!matches!(outcome, Outcome::Error { .. }), "{outcome:?}");
    }

    /// The conversation joined as `agy-2`, if one is.
    fn joined(&mut self) -> Option<String> {
        let get = json!({"op":"swarm_get","workspace_id":"w","swarm_id":"s1"});
        let Outcome::Swarm { swarm } = self.run(get) else {
            panic!("the swarm is gone");
        };
        swarm
            .members
            .into_iter()
            .find(|m| m.reservation.name == "agy-2" && m.state == SwarmMemberState::Joined)
            .map(|m| m.reservation.session_id)
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_user_level_group_never_hides_the_projects_hooks(
        user_own in own_groups(),
        project_own in own_groups(),
        user_state in prop::sample::select(vec!["/state/a", "/state/b"]),
        project_state in prop::sample::select(vec!["/state/a", "/state/b"]),
        user_installed in any::<bool>(),
        reinstalled in any::<bool>(),
    ) {
        let mut user = Value::Object(user_own);
        if user_installed {
            let ours = user_registration(user_state);
            user = plan_user_for(AGY, Some(user), Some(&ours)).unwrap();
        }
        let ours = project_registration(project_state);
        let existing = Value::Object(project_own.clone());
        let mut project = plan_for(AGY, Some(existing), Some(&ours)).unwrap();
        if reinstalled {
            project = plan_for(AGY, Some(project), Some(&ours)).unwrap();
        }
        let hooks = managed_hooks(&loaded(&user, &project), |hook| is_managed_for(AGY, hook));
        prop_assert_eq!(hooks.len(), AGY.hook_events().len(), "{:?}", hooks);
        for (name, group) in project_own {
            prop_assert_eq!(project.get(&name), Some(&group), "the owner's group changed");
        }
    }

    #[test]
    fn an_agy_member_joins_at_the_first_hook_that_delivers_a_brief(hooks in hooks()) {
        let mut swarm = Swarm::new();
        let mut expected: Option<&str> = None;
        for hook in &hooks {
            let session = CONVERSATIONS[hook.conversation];
            swarm.run(json!({"op":"swarm_attach","swarm_id":"s1","member":"agy-2",
                "pane_id": if hook.own_pane { "%2" } else { "%3" },
                "session_id":session,"join_event":hook.event}));
            let delivers_a_brief = ["SessionStart", "PreInvocation"].contains(&hook.event);
            if expected.is_none() && hook.own_pane && delivers_a_brief {
                expected = Some(session);
            }
            let joined = swarm.joined();
            prop_assert_eq!(joined.as_deref(), expected, "after {:?}", hook);
        }
    }
}
