//! What a woken session knows of its wake
//! ([ADR 0049](../../docs/adr/0049-wake-an-agent-for-an-untaken-message.md)):
//! the coordinator starts the host with `LANGSPAN_WAKE_ID` in its
//! environment, and the host's hooks inherit it.

/// The variable the coordinator sets for the host it wakes.
pub(crate) const WAKE_ID_ENV: &str = "LANGSPAN_WAKE_ID";

/// A woken session's final reply as its wake's answer: one line, control
/// characters as spaces, cut to the 400 bytes of a message at a character
/// boundary. `None` when nothing is left.
pub(crate) fn answer(reply: &str) -> Option<String> {
    let line: String = reply
        .split(char::is_control)
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    let mut end = line.len().min(langspan_core::MESSAGE_BYTES);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    line.get(..end)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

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
