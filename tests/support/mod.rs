//! Shared by the integration tests: coordinator lifecycle, hook and CLI
//! runners, Git helpers, process checks, scratch directories and wait loops.

#![allow(dead_code, unused_imports)]

mod daemon;
mod exec;
mod git;
mod hooks;
mod process;
mod scratch;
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
