//! The Win32 calls LangSpan needs on Windows, behind a safe API
//! ([ADR 0055](https://github.com/Langspan/LangSpan.dev/blob/main/docs/adr/0055-windows.md)).
//!
//! LangSpan's other crates forbid `unsafe` code. On Unix, `rustix` provides
//! the system calls they need as safe functions. Nothing comparable covers
//! them on Windows, so this crate does that job there:
//!
//! - `interrupt_time_ms`: the sleep-inclusive monotonic clock behind
//!   `langspan::time::clock`.
//! - `create_private_directory`, `open_private_file`, `create_private_file`,
//!   `open_no_follow` and `is_owner_only`: owner-only files and directories, the Windows
//!   counterpart of modes 0700 and 0600.
//! - `file_id` and `file_id_at` report a file's volume, index and hard-link count.
//!   `available_bytes` reports the space the caller can use on that volume.
//! - `Job`: a job object that ends a check's processes together, the
//!   counterpart of a process group.
//! - `sample_process`: the process probe, which knows a process by its ID and
//!   creation time; `terminate_process` ends one of the user's processes.
//! - `pipe_name`, `PipeListener`, `connect_pipe`, `connect_pipe_async` and
//!   `PipeStream`: the coordinator's owner-only named pipe, the counterpart of
//!   `daemon.sock`.
//! - `fill_random`: the system's random bytes, the counterpart of
//!   `/dev/urandom`.
//! - `local_zone`: the system's time zone as a POSIX `TZ` rule, the
//!   counterpart of `/etc/localtime`.
//!
//! (Plain names, not links: on other platforms the crate is empty, so a link
//! would have no target there.)
//!
//! Each `unsafe` block is one documented Win32 call, or one read of memory a
//! call returned that is bounded by a size the API reported, and has a
//! `SAFETY` comment. No raw pointer or handle leaves the crate. On other
//! platforms the crate is empty (only the ACL parsing and the zone rule are built
//! there, for their tests), and `langspan` depends on it only on Windows.

#[cfg(any(windows, test))]
mod acl;
#[cfg(windows)]
mod clock;
#[cfg(windows)]
mod file_id;
#[cfg(windows)]
mod job;
#[cfg(windows)]
mod owner_only;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod pipe_client;
#[cfg(windows)]
mod probe;
#[cfg(windows)]
mod random;
#[cfg(windows)]
mod token;
#[cfg(any(windows, test))]
mod zone;

#[cfg(windows)]
pub use clock::interrupt_time_ms;
#[cfg(windows)]
pub use file_id::{FileId, available_bytes, file_id, file_id_at};
#[cfg(windows)]
pub use job::Job;
#[cfg(windows)]
pub use owner_only::{
    create_private_directory, create_private_file, is_owner_only, open_no_follow, open_private_file,
};
#[cfg(windows)]
pub use pipe::{PipeListener, pipe_name};
#[cfg(windows)]
pub use pipe_client::{PipeStream, connect_pipe, connect_pipe_async};
#[cfg(windows)]
pub use probe::{ProcessSample, sample_process, terminate_process};
#[cfg(windows)]
pub use random::fill_random;
#[cfg(windows)]
pub use zone::local_zone;
