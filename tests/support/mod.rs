//! Shared by the integration tests: coordinator lifecycle, hook and CLI
//! runners, Git helpers, process checks, scratch directories and wait loops.

#![allow(dead_code, unused_imports)]

mod daemon;
mod exec;
mod git;
mod hooks;
#[cfg(unix)]
pub mod older;
mod process;
mod scratch;
#[cfg(unix)]
mod stuck;
mod waits;
mod world;

pub use daemon::*;
pub use exec::*;
pub use git::*;
pub use hooks::*;
pub use process::*;
pub use scratch::*;
pub use waits::*;
pub use world::*;

/// A briefing that gives the session its messages.
pub fn reads_messages(session: &str) -> langspan_core::Command {
    let brief = serde_json::json!({"op":"brief","session_id":session,"max_peers":4,"deliver":true});
    serde_json::from_value(brief).unwrap()
}
