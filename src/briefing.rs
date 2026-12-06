//! Briefings: peer work, the trail and what changed, as text within byte budgets.
pub(crate) mod blame;
pub(crate) mod closing;
pub(crate) mod context;
mod contracts;
pub(crate) mod inflight;
mod limited;
pub(crate) mod output;
pub(crate) mod preview;
pub mod recent;
pub(crate) mod render;
pub mod since;
pub(crate) mod trail;
mod typed;
pub(crate) mod worktree;

pub use crate::text::CONTEXT_BYTES as BRIEFING_LIMIT;
