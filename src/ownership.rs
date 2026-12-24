//! Whose lines are whose in a shared checkout, and the commits that take only one session's.
pub mod adopt;
pub(crate) mod attribution;
pub(crate) mod check_mine;
pub mod commit;
pub(crate) mod commit_diff;
pub(crate) mod commit_mine;
mod commit_notice;
pub mod commit_shared;
pub(crate) mod formatter;
mod git_hook;
mod head_files;
pub mod journal;
pub(crate) mod lines;
pub(crate) mod liveness;
mod overwrites;
mod placement;
pub(crate) mod reformat;
pub(crate) use overwrites::overwritten;
pub(crate) mod reverts;
pub(crate) mod rewrite_hold;
mod shell_credit;
pub(crate) mod status_mine;
mod trail;
pub(crate) mod uncommitted;
pub(crate) mod worktree;
#[cfg(test)]
pub(crate) use trail::ranges;
pub(crate) use trail::trail_facts;
