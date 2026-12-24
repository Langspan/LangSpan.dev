//! The tests of the core's rules, one program: a test file is a module here, so
//! one link serves them all. `decision_golden` stays a program of its own:
//! `scripts/frozen-decision-oracle.sh` puts back its older text and runs only it.

#[path = "support/logged.rs"]
mod logged;
#[path = "support/records.rs"]
mod records;

#[path = "core/adoption.rs"]
mod adoption;
#[path = "core/anchored_notes.rs"]
mod anchored_notes;
#[path = "core/architecture.rs"]
mod architecture;
#[path = "core/auto_checks.rs"]
mod auto_checks;
#[path = "core/between_steps.rs"]
mod between_steps;
#[path = "core/briefing.rs"]
mod briefing;
#[path = "core/briefing_changes.rs"]
mod briefing_changes;
#[path = "core/build_errors.rs"]
mod build_errors;
#[path = "core/call_breaks.rs"]
mod call_breaks;
#[path = "core/changes.rs"]
mod changes;
#[path = "core/checkout_runs.rs"]
mod checkout_runs;
#[path = "core/checks.rs"]
mod checks;
#[path = "core/collisions.rs"]
mod collisions;
#[path = "core/conflict_table.rs"]
mod conflict_table;
#[path = "core/coordination.rs"]
mod coordination;
#[path = "core/coordination_policy.rs"]
mod coordination_policy;
#[path = "core/count.rs"]
mod count;
#[path = "core/dashboard.rs"]
mod dashboard;
#[path = "core/disk_observation.rs"]
mod disk_observation;
#[path = "core/elsewhere.rs"]
mod elsewhere;
#[path = "core/embedding.rs"]
mod embedding;
#[path = "core/error_codes.rs"]
mod error_codes;
#[path = "core/event_vectors.rs"]
mod event_vectors;
#[path = "core/failure_classes.rs"]
mod failure_classes;
#[path = "core/flaky_tests.rs"]
mod flaky_tests;
#[path = "core/graph_context.rs"]
mod graph_context;
#[path = "core/hook_liveness.rs"]
mod hook_liveness;
#[path = "core/host_stops.rs"]
mod host_stops;
#[path = "core/hosts.rs"]
mod hosts;
#[path = "core/ids.rs"]
mod ids;
#[path = "core/intent_contracts.rs"]
mod intent_contracts;
#[path = "core/intent_overlaps.rs"]
mod intent_overlaps;
#[path = "core/interface_counts.rs"]
mod interface_counts;
#[path = "core/interface_hold.rs"]
mod interface_hold;
#[path = "core/interface_hold_model.rs"]
mod interface_hold_model;
#[path = "core/journal_compat.rs"]
mod journal_compat;
#[path = "core/line_ownership.rs"]
mod line_ownership;
#[path = "core/liveness.rs"]
mod liveness;
#[path = "core/message_to_paths.rs"]
mod message_to_paths;
#[path = "core/messages.rs"]
mod messages;
#[path = "core/mutants_kill.rs"]
mod mutants_kill;
#[path = "core/observation.rs"]
mod observation;
#[path = "core/outline_reads.rs"]
mod outline_reads;
#[path = "core/plan_work.rs"]
mod plan_work;
#[path = "core/properties.rs"]
mod properties;
#[path = "core/recall.rs"]
mod recall;
#[path = "core/recap.rs"]
mod recap;
#[path = "core/refused.rs"]
mod refused;
#[path = "core/regions.rs"]
mod regions;
#[path = "core/remote.rs"]
mod remote;
#[path = "core/remote_messages.rs"]
mod remote_messages;
#[path = "core/removed_features.rs"]
mod removed_features;
#[path = "core/renames.rs"]
mod renames;
#[path = "core/replay.rs"]
mod replay;
#[path = "core/report.rs"]
mod report;
#[path = "core/reservations.rs"]
mod reservations;
#[path = "core/scan_projection.rs"]
mod scan_projection;
#[path = "core/source_versions.rs"]
mod source_versions;
#[path = "core/standing_decisions.rs"]
mod standing_decisions;
#[path = "core/standing_decisions_store.rs"]
mod standing_decisions_store;
#[path = "core/state_snapshot.rs"]
mod state_snapshot;
#[path = "core/state_summary.rs"]
mod state_summary;
#[path = "core/status.rs"]
mod status;
#[path = "core/status_line.rs"]
mod status_line;
#[path = "core/subscriptions.rs"]
mod subscriptions;
#[path = "core/swarms.rs"]
mod swarms;
#[path = "core/task_ledger.rs"]
mod task_ledger;
#[path = "core/today.rs"]
mod today;
#[path = "core/tolerant_responses.rs"]
mod tolerant_responses;
#[path = "core/tool_identity.rs"]
mod tool_identity;
#[path = "core/tripwire.rs"]
mod tripwire;
#[path = "core/turns.rs"]
mod turns;
#[path = "core/typed_intents.rs"]
mod typed_intents;
#[path = "core/uncoordinated.rs"]
mod uncoordinated;
#[path = "core/usage.rs"]
mod usage;
#[path = "core/versioned_keys.rs"]
mod versioned_keys;
#[path = "core/wcp_schema.rs"]
mod wcp_schema;
#[path = "core/whole_file_write.rs"]
mod whole_file_write;
#[path = "core/wider_checks.rs"]
mod wider_checks;
#[path = "core/workspace_lifecycle.rs"]
mod workspace_lifecycle;
#[path = "core/workspace_links.rs"]
mod workspace_links;
#[path = "core/write_check.rs"]
mod write_check;
