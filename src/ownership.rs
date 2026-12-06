//! Whose lines are whose in a shared checkout, and the commits that take only one session's.
pub(crate) mod attribution;
pub mod commit;
pub(crate) mod commit_diff;
pub(crate) mod commit_mine;
mod commit_notice;
mod git_hook;
mod liveness;
mod overwrites;
pub(crate) use overwrites::overwritten;
pub(crate) mod reverts;
pub(crate) mod rewrite_hold;
mod shell_credit;
pub(crate) mod status_mine;
pub(crate) use shell_credit::{Candidate, reformat_authors};
mod trail;
pub(crate) mod uncommitted;
pub(crate) mod worktree;
#[cfg(test)]
pub(crate) use trail::ranges;
pub(crate) use trail::trail_facts;
