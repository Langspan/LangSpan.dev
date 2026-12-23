//! What a woken session knows of its wake
//! ([ADR 0049](../../docs/adr/0049-wake-an-agent-for-an-untaken-message.md)):
//! the coordinator starts the host with `LANGSPAN_WAKE_ID` in its
//! environment, and the host's hooks inherit it.

/// The variable the coordinator sets for the host it wakes.
pub(crate) const WAKE_ID_ENV: &str = "LANGSPAN_WAKE_ID";

/// This process's wake ID, when it is a well-formed one: 1 to 128 ASCII
/// letters, digits, dots, underscores or hyphens. Anything else is ignored,
/// as if the variable were unset.
pub(crate) fn wake_id() -> Option<String> {
    std::env::var(WAKE_ID_ENV).ok().filter(|id| {
        (1..=128).contains(&id.len())
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    })
}
