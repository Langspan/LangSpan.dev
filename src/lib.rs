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
mod time;

// protocol
pub mod protocol;

// regions
pub mod regions;

// hosts
mod hosts;

// Infrastructure layer.

// fs
mod fs;

// git
pub mod git;
pub mod remote;

// process
pub mod process;

// ipc
pub mod ipc;

// store
pub mod store;

// graph
pub mod graph;

// shell
pub mod shell;

// tmux
#[cfg(unix)]
pub mod tmux;

// install
pub mod install;

// Application layer.

// ownership
pub mod journal;
pub mod ownership;

// checks
pub mod checks;
pub mod integrate;
pub mod landing;
pub mod rewrite;
pub mod test_output;

// briefing
pub mod briefing;

// person
pub mod dashboard;
pub mod dispatch;
pub mod person;
pub mod usage;
mod work_mix;

// hook
pub mod between_steps;
pub mod hook;
mod hook_workspace;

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
pub mod task_skills;

// Kept for src/journal.rs; remove when #1297 unfreezes it.
use fs::file_state;
// Kept for src/integrate.rs, src/journal.rs, src/landing/, src/remote.rs, src/rewrite.rs; remove when #1297 unfreezes them.
use fs::local;
// Kept for src/journal.rs, src/landing/, src/remote.rs, src/rewrite.rs; remove when #1297 unfreezes them.
use ids::sha256;
// Kept for src/integrate/ and src/landing/; remove when #1297 unfreezes them.
use ipc::client;
// Kept for src/landing/; remove when #1297 unfreezes it.
use ownership::commit;
use person::value;
