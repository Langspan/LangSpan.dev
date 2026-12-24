//! What a tool needs before LangSpan can use it. Setup, swarm start and
//! doctor read this one list: each entry says what is missing and who can put
//! it right.

pub(crate) mod codex;
#[cfg(unix)]
pub(crate) mod codex_app;
#[cfg(unix)]
pub(crate) mod codex_set;
#[cfg(unix)]
pub(in crate::swarm) mod sign_in;
#[cfg(unix)]
mod unmet;
#[cfg(unix)]
pub(crate) use unmet::{Fix, Requirement, Unmet, browse, window};
