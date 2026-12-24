#![cfg(unix)]

mod support;

#[path = "swarm/swarm_control.rs"]
mod swarm_control;
#[path = "swarm/swarm_hook.rs"]
mod swarm_hook;
#[path = "swarm/tmux.rs"]
mod tmux;

#[test]
#[ignore = "leads the real binary's terminal session"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}
