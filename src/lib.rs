//! LangSpan adapters. The domain crate has no dependency on these modules.
//!
//! One block per target namespace, bottom layer first (docs/architecture.md#module-map).
//! A block lists today's top-level modules that move into that namespace.

#![warn(unreachable_pub)]

pub type Error = Box<dyn std::error::Error + Send + Sync>;

pub mod text;

mod ids;

mod time;

pub mod protocol;

pub mod regions;

mod hosts;

mod fs;

pub mod git;

pub mod process;

pub mod ipc;

pub mod store;

pub mod graph;

pub mod shell;

#[cfg(unix)]
pub mod tmux;

pub mod install;

pub mod ownership;

pub mod checks;

pub mod briefing;

pub mod dashboard;
pub mod dispatch;
pub mod person;
pub mod usage;
mod work_mix;

pub mod hook;
mod hook_workspace;

pub mod refactor;

pub mod swarm;

pub mod daemon;

pub mod mcp;

pub mod tui;

pub mod cli;
