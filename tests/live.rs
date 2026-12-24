#![cfg(unix)]

#[path = "support/claude_pty.rs"]
mod claude_pty;
#[allow(dead_code)]
mod support;

#[path = "live/antigravity_whole_file_write.rs"]
mod antigravity_whole_file_write;
#[path = "live/claude_activity.rs"]
mod claude_activity;
#[path = "live/claude_decision_hold.rs"]
mod claude_decision_hold;
#[path = "live/claude_doctor.rs"]
mod claude_doctor;
#[path = "live/claude_headless.rs"]
mod claude_headless;
#[path = "live/claude_heredoc.rs"]
mod claude_heredoc;
#[path = "live/claude_interface_calls.rs"]
mod claude_interface_calls;
#[path = "live/claude_land_skill.rs"]
mod claude_land_skill;
#[path = "live/claude_languages.rs"]
mod claude_languages;
#[path = "live/claude_message_paths.rs"]
mod claude_message_paths;
#[path = "live/claude_plan_work.rs"]
mod claude_plan_work;
#[path = "live/claude_push.rs"]
mod claude_push;
#[path = "live/claude_revert_hold.rs"]
mod claude_revert_hold;
#[path = "live/claude_sender.rs"]
mod claude_sender;
#[path = "live/claude_skill_general.rs"]
mod claude_skill_general;
#[path = "live/claude_swarm.rs"]
mod claude_swarm;
#[path = "live/claude_tripwire.rs"]
mod claude_tripwire;
#[path = "live/claude_typed_intents.rs"]
mod claude_typed_intents;
#[path = "live/release_install.rs"]
mod release_install;

#[test]
#[ignore = "leads the Claude Code terminal session for the tests here"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("no {role} stand-in here"));
}
