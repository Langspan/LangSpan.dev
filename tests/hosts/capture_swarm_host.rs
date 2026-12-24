#![cfg(unix)]

#[path = "../support/capture_swarm_host.rs"]
mod host;

pub(crate) use host::agy;

#[test]
fn capture_hooks_defer_to_the_private_coordinator() {
    host::deferral();
}

#[test]
fn agy_permission_capture_orders_hooks_against_operator_actions() {
    host::permission();
}
