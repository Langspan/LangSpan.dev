//! Read in memory or by one short program: no test here starts a coordinator.

#[path = "support/golden.rs"]
mod golden;
mod support;

#[path = "quick/adr_numbers.rs"]
mod adr_numbers;
#[path = "quick/cla.rs"]
mod cla;
#[path = "quick/claims.rs"]
mod claims;
#[path = "quick/cli.rs"]
mod cli;
#[path = "quick/cli_golden.rs"]
mod cli_golden;
#[path = "quick/command_vectors.rs"]
mod command_vectors;
#[path = "quick/content_check.rs"]
mod content_check;
#[path = "quick/cursor_events.rs"]
mod cursor_events;
#[path = "quick/doctor_codex_trust.rs"]
mod doctor_codex_trust;
#[path = "quick/doctor_library.rs"]
mod doctor_library;
#[path = "quick/event_chain.rs"]
mod event_chain;
#[path = "quick/event_replay.rs"]
mod event_replay;
#[path = "quick/file_durability.rs"]
mod file_durability;
#[path = "quick/formal_model_sources.rs"]
mod formal_model_sources;
#[path = "quick/git_output.rs"]
mod git_output;
#[path = "quick/homebrew_formula.rs"]
mod homebrew_formula;
#[path = "quick/hook_deadline.rs"]
mod hook_deadline;
#[path = "quick/host_table.rs"]
mod host_table;
#[path = "quick/installer_regressions.rs"]
mod installer_regressions;
#[path = "quick/outcome_vectors.rs"]
mod outcome_vectors;
#[path = "quick/parser_properties.rs"]
mod parser_properties;
#[path = "quick/process_rules.rs"]
mod process_rules;
#[path = "quick/protocol.rs"]
mod protocol;
#[path = "quick/readme_and_agent_docs.rs"]
mod readme_and_agent_docs;
#[path = "quick/skill_rules.rs"]
mod skill_rules;
#[path = "quick/store.rs"]
mod store;
#[path = "quick/store_invariants.rs"]
mod store_invariants;
#[path = "quick/tool_count_in_docs.rs"]
mod tool_count_in_docs;
#[path = "quick/versions_in_docs.rs"]
mod versions_in_docs;
#[path = "quick/writing_style.rs"]
mod writing_style;
