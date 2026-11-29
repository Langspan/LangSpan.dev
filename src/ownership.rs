//! Whose lines are whose in a shared checkout, and the commits that take only one session's.
mod attribution;
pub mod commit;
mod commit_diff;
mod commit_mine;
mod git_hook;
mod reverts;
mod status_mine;
