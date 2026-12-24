//! A property of Antigravity's hook groups (issue #1339). The terminal bugs whose fix is private to the `langspan`
//! crate are in `terminal/`, each compiled into the library's tests from a
//! `#[cfg(test)] #[path]` module beside the code it checks.
//!
//! - However a user-level settings file names its groups, it never hides the
//!   project's LangSpan hooks from a host that keeps one group of each name
//!   (#1339).

use crate::generators as g;
use langspan::install::{
    Presence, Registration, UserRegistration, Vendor, is_managed_for, managed_hooks, plan_for,
    plan_user_for,
};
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
    }
}

fn user_registration(state_dir: &str) -> UserRegistration {
    UserRegistration {
        executable: "/opt/bin/langspan".into(),
        state_dir: state_dir.into(),
        share_prompt: true,
        presence: Presence::default(),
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
}
