//! LangSpan adapters. The domain crate has no dependency on these modules.
//!
//! One block per target namespace, bottom layer first (docs/architecture.md#module-map).
//! A block lists today's top-level modules that move into that namespace.

#![warn(unreachable_pub)]

pub type Error = Box<dyn std::error::Error + Send + Sync>;

// Utility layer.

// text
pub mod text;

// ids
mod ids;

// time
mod clock;
mod local_day;
mod zone;

// protocol
pub mod protocol;

// regions
mod breaks;
pub mod regions;

// hosts
mod hosts;

// Infrastructure layer.

// fs
mod fs;

// git
pub mod git;
pub mod observer;
pub mod remote;
mod sha1;

// process
pub mod process;

// ipc
pub mod autostart;
pub mod client;

// store
pub mod store;
use client::setup_connection;

// graph
pub mod graph;
pub mod index_file;

// shell
pub mod shell;

// tmux
#[cfg(unix)]
pub mod tmux;

// install
mod binary_version;
pub mod guidance;
pub mod install;
mod service;
pub mod user_install;

// Application layer.

// ownership
pub mod adopt;
mod formatter;
mod issue_areas;
pub mod journal;
mod lines;
mod ownership;
mod reformat;

// checks
pub mod auto_check;
pub mod definitions;
pub mod integrate;
pub mod landing;
pub mod rewrite;
pub mod test_output;

// briefing
mod briefing;

// person
pub mod briefing_stats;
mod collisions;
pub mod count;
pub mod dashboard;
pub mod dispatch;
pub mod git_trouble;
pub mod notify;
mod report;
pub mod status_line;
pub mod today;
pub mod tokens;
pub mod usage;
mod value;

// hook
pub mod antigravity;
pub mod between_steps;
pub mod claude_code;
pub mod codex;
pub mod cursor;
pub mod gemini_removed;
pub mod hermes;
pub mod hook;
mod spool;
mod wait;

// refactor
pub mod refactor;

// swarm
pub mod swarm;

// Interface layer.

// daemon
pub mod daemon;

// mcp
pub mod mcp;

// cli
pub mod cli;
pub mod demo;
pub mod skill;
pub mod task_skills;

// Compatibility aliases: old paths kept until importers are repointed.
pub use briefing::recent;
pub use briefing::since;
use briefing::trail;
use fs::file_state;
use fs::input;
use fs::local;
use hosts::tool_names;
use hosts::vendor;
use ids::registration;
use ids::sha256;
pub use ownership::commit;
