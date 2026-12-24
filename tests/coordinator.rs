#[cfg(unix)]
#[path = "support/golden.rs"]
mod golden;
#[cfg(unix)]
#[path = "support/json_schema.rs"]
mod json_schema;
#[allow(dead_code)]
mod support;
#[cfg(unix)]
#[path = "support/transports.rs"]
mod transports;

#[path = "coordinator/adopt.rs"]
mod adopt;
#[path = "coordinator/anchored_notes.rs"]
mod anchored_notes;
#[path = "coordinator/cli_coverage.rs"]
mod cli_coverage;
#[path = "coordinator/conformance_suite.rs"]
mod conformance_suite;
#[path = "coordinator/coordination_policy.rs"]
mod coordination_policy;
#[path = "coordinator/coordinator_lifetime.rs"]
mod coordinator_lifetime;
#[path = "coordinator/daemon.rs"]
mod daemon;
#[path = "coordinator/daemon_contract.rs"]
mod daemon_contract;
#[path = "coordinator/decisions.rs"]
mod decisions;
#[path = "coordinator/doctor_build_report.rs"]
mod doctor_build_report;
#[path = "coordinator/doctor_stale_copy.rs"]
mod doctor_stale_copy;
#[path = "coordinator/doctor_state_dir_split.rs"]
mod doctor_state_dir_split;
#[path = "coordinator/event_log_coordinator.rs"]
mod event_log_coordinator;
#[path = "coordinator/hot_path_bench.rs"]
mod hot_path_bench;
#[path = "coordinator/messages.rs"]
mod messages;
#[path = "coordinator/no_network.rs"]
mod no_network;
#[path = "coordinator/notify.rs"]
mod notify;
#[path = "coordinator/operations.rs"]
mod operations;
#[path = "coordinator/owner_grants.rs"]
mod owner_grants;
#[path = "coordinator/recall.rs"]
mod recall;
#[path = "coordinator/redteam_cli.rs"]
mod redteam_cli;
#[path = "coordinator/refused_roots.rs"]
mod refused_roots;
#[path = "coordinator/retention.rs"]
mod retention;
#[path = "coordinator/sender.rs"]
mod sender;
#[path = "coordinator/status_history.rs"]
mod status_history;
#[path = "coordinator/storage_faults.rs"]
mod storage_faults;
#[path = "coordinator/store_scan_integration.rs"]
mod store_scan_integration;
#[path = "coordinator/subscriptions.rs"]
mod subscriptions;
#[path = "coordinator/transport_conformance.rs"]
mod transport_conformance;
#[path = "coordinator/typed_intents.rs"]
mod typed_intents;
#[path = "coordinator/wcp_conformance.rs"]
mod wcp_conformance;
#[path = "coordinator/wcp_jsonrpc.rs"]
mod wcp_jsonrpc;
#[path = "coordinator/workspace_lifecycle.rs"]
mod workspace_lifecycle;

#[cfg(unix)]
#[test]
#[ignore = "leads the real binary's terminal session"]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}
