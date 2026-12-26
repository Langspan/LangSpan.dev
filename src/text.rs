pub(crate) mod log_line;
pub mod redact;
pub(crate) mod signature;
pub(crate) mod source_tokens;
pub(crate) mod test_setting;

pub use log_line::write_log_line;
use std::path::Path;

pub const CONTEXT_BYTES: usize = 2400;
pub(crate) const SUMMARY_LIMIT: usize = 200;

pub(crate) fn unknown_name(error: &serde_json::Error) -> Option<String> {
    let message = error.to_string();
    let unknown = ["unknown field `", "unknown variant `"]
        .into_iter()
        .find_map(|prefix| message.strip_prefix(prefix))?;
    Some(unknown.split('`').next().unwrap_or_default().to_owned())
}

pub(crate) fn read_or_skip<T: serde::de::DeserializeOwned>(path: &Path, bytes: &[u8]) -> Option<T> {
    serde_json::from_slice(bytes)
        .map_err(|error| {
            if let Some(name) = unknown_name(&error) {
                log_line::log_json(&serde_json::json!({"level": "warn", "message": format!(
                    "skipped {}: written by a newer LangSpan (`{name}` is unknown to this build)",
                    path.display()
                )}));
            }
        })
        .ok()
}

fn deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}')
        || ('\u{200b}'..='\u{200f}').contains(&c)
        || ('\u{202a}'..='\u{202e}').contains(&c)
        || ('\u{2066}'..='\u{2069}').contains(&c)
}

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

pub(crate) fn literal(value: impl std::fmt::Display) -> String {
    let mut shown = String::new();
    for ch in value.to_string().chars() {
        match ch {
            '\\' | '\'' | '"' => shown.push(ch),
            _ => shown.extend(ch.escape_debug()),
        }
    }
    shown
}

pub(crate) fn session_label(session_id: &str) -> String {
    match session_id.split_once('.') {
        Some((host, id)) => format!("{} session {}", clean(host, 32), clean(id, 128)),
        None => format!("session {}", clean(session_id, 128)),
    }
}

pub fn age(ms: u64) -> String {
    match ms / 1000 {
        seconds @ 0..=89 => format!("{seconds}s ago"),
        seconds => format!("{}m ago", seconds / 60),
    }
}

pub(crate) fn quoted(text: &str) -> String {
    format!("{:?}", clean(text, SUMMARY_LIMIT))
}

pub(crate) fn truncate(text: &str, limit: usize) -> String {
    let end = kept_bytes(text, limit);
    if end == text.len() {
        return text.into();
    }
    format!("{}…", &text[..end])
}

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
