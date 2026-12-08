//! Text for people: cleaned, quoted and cut peer text, and ages.
mod bounded_line;
pub(crate) mod limited;
/// JSON log records on stderr, each written whole in one write (#1382).
pub mod log_line;
pub mod redact;
pub(crate) mod signature;
pub(crate) mod source_tokens;

pub use bounded_line::{BoundedLine, read_bounded_line};

pub const CONTEXT_BYTES: usize = 2400;
pub(crate) const SUMMARY_LIMIT: usize = 200;

/// Characters that can forge a line break or reorder what a reader sees.
fn deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}')
        || ('\u{200b}'..='\u{200f}').contains(&c)
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c)
}

/// Text from another session or the repository, made safe to place on one
/// line: deceptive characters become spaces and the result is at most
/// `limit` bytes including its ellipsis.
pub(crate) fn clean(text: &str, limit: usize) -> String {
    let text: String = text
        .chars()
        .map(|c| if deceptive(c) { ' ' } else { c })
        .collect();
    let text = text.trim();
    if text.len() <= limit {
        return text.into();
    }
    let mut end = limit.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// `session_id` as a reason names it: `claude-code session <id>`.
pub(crate) fn session_label(session_id: &str) -> String {
    match session_id.split_once('.') {
        Some((host, id)) => format!("{} session {}", clean(host, 32), clean(id, 64)),
        None => format!("session {}", clean(session_id, 64)),
    }
}

/// An age for a person: seconds up to 89, then minutes.
pub fn age(ms: u64) -> String {
    match ms / 1000 {
        seconds @ 0..=89 => format!("{seconds}s ago"),
        seconds => format!("{}m ago", seconds / 60),
    }
}

pub(crate) fn quoted(text: &str) -> String {
    format!("{:?}", clean(text, SUMMARY_LIMIT))
}

/// `text` in at most `limit` bytes, the ellipsis that marks a cut included.
pub(crate) fn truncate(text: &str, limit: usize) -> String {
    let end = kept_bytes(text, limit);
    if end == text.len() {
        return text.into();
    }
    format!("{}…", &text[..end])
}

/// How many leading bytes of `text` `truncate` keeps within `limit`.
pub(crate) fn kept_bytes(text: &str, limit: usize) -> usize {
    if text.len() <= limit {
        return text.len();
    }
    let mut end = limit.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}
