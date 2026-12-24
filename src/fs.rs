//! Owner-only files, bounded reads of workspace files and of host input.
pub(crate) mod file_state;
pub(crate) mod identity;
pub(crate) mod input;
pub(crate) mod local;
pub(crate) mod settings_file;
#[cfg(unix)]
pub(crate) mod swarm_call;

#[cfg(test)]
#[path = "../tests/properties/landing_repo.rs"]
pub(crate) mod landing_repo;

#[cfg(test)]
#[path = "../tests/properties/core_scratch.rs"]
pub(crate) mod core_scratch;

#[cfg(all(test, unix))]
#[path = "../tests/support/linked_exec.rs"]
pub(crate) mod linked_exec;
