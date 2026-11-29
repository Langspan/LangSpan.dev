//! The Win32 calls LangSpan needs on Windows, behind a safe API
//! ([ADR 0055](https://github.com/Langspan/LangSpan.dev/blob/main/docs/adr/0055-windows.md)).
//!
//! LangSpan's other crates forbid `unsafe` code. On Unix, `rustix` provides
//! the system calls they need as safe functions. Nothing comparable covers
//! them on Windows, so this crate does that job there:
//!
//! - `interrupt_time_ms`: the sleep-inclusive monotonic clock behind
//!   `langspan::clock`.
//!
//! (A plain name, not a link: on other platforms the crate is empty, so a
//! link would have no target there.)
//!
//! Each `unsafe` block is one documented Win32 call with a `SAFETY` comment.
//! No raw pointer or handle leaves the crate. On other platforms the crate is
//! empty, and `langspan` depends on it only on Windows.

#[cfg(windows)]
mod clock;

#[cfg(windows)]
pub use clock::interrupt_time_ms;
