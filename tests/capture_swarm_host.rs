#![cfg(unix)]

#[path = "support/capture_swarm_host.rs"]
mod capture_swarm_host;
mod support;

#[test]
fn capture_hooks_defer_to_the_private_coordinator() {
    capture_swarm_host::deferral();
}

#[test]
fn agy_permission_capture_orders_hooks_against_operator_actions() {
    capture_swarm_host::permission();
}

#[test]
#[ignore = "runs as the fake agy for the permission capture"]
fn stand_in() {
    support::stand_in::serve(|_, args| capture_swarm_host::agy(&args));
}
