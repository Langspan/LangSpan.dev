#![cfg(unix)]

#[path = "support/fixture_name.rs"]
mod fixture_name;
mod support;

#[path = "ownership/catch_up.rs"]
mod catch_up;
#[path = "ownership/check_mine.rs"]
mod check_mine;
#[path = "ownership/commit_guard.rs"]
mod commit_guard;
#[path = "ownership/commit_revert.rs"]
mod commit_revert;
#[path = "ownership/git_hook.rs"]
mod git_hook;
#[path = "ownership/git_observer.rs"]
mod git_observer;
#[path = "ownership/line_ownership.rs"]
mod line_ownership;
#[path = "ownership/main_moved.rs"]
mod main_moved;
#[path = "ownership/network_git.rs"]
mod network_git;
#[path = "ownership/own_folder_looks.rs"]
mod own_folder_looks;
#[path = "ownership/push_hook.rs"]
mod push_hook;
#[path = "ownership/regions.rs"]
mod regions;
#[path = "ownership/rename_holds.rs"]
mod rename_holds;
#[path = "ownership/repository_shapes.rs"]
mod repository_shapes;
