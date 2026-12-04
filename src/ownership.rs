//! Whose lines are whose in a shared checkout, and the commits that take only one session's.
pub(crate) mod attribution;
pub mod commit;
pub(crate) mod commit_diff;
pub(crate) mod commit_mine;
mod commit_notice;
mod git_hook;
pub(crate) mod reverts;
pub(crate) mod status_mine;
