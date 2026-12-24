//! Text for people: cleaned, quoted and cut peer text, and ages.
mod bounded_line;
pub(crate) mod limited;
pub(crate) mod log_line;
pub mod redact;
pub(crate) mod signature;
pub(crate) mod source_tokens;
pub(crate) mod test_setting;

pub use bounded_line::{BoundedLine, read_bounded_line};
pub use log_line::write_log_line;
use std::path::Path;

pub const CONTEXT_BYTES: usize = 2400;
pub(crate) const SUMMARY_LIMIT: usize = 200;

/// The field, variant or key `error` names when it failed on one this build
/// lacks, as a newer LangSpan may write; `None` for any other error.
pub(crate) fn unknown_name(error: &serde_json::Error) -> Option<String> {
    let message = error.to_string();
    let unknown = ["unknown field `", "unknown variant `"]
        .into_iter()
        .find_map(|prefix| message.strip_prefix(prefix))?;
    Some(unknown.split('`').next().unwrap_or_default().to_owned())
}

/// The one-line refusal for a state file at `path` that `error` failed to
/// read because it names a field or variant this build lacks: what a newer
/// LangSpan writes before a rollback (ADR 0038). `None` for any other error.
pub(crate) fn newer_record(path: &Path, error: &serde_json::Error) -> Option<String> {
    unknown_name(error).map(|name| written_by_newer(path, &name))
}

/// `message` about the hand-edited file at `path` that `error` failed to
/// read, with the advice for a newer LangSpan's file added when `error`
/// names a field or variant this build lacks, which may also be a typo.
pub(crate) fn or_newer(path: &Path, error: &serde_json::Error, message: String) -> String {
    if unknown_name(error).is_some() {
        format!(
            "{message}; if a newer LangSpan wrote it, upgrade, or move {} aside",
            path.display()
        )
    } else {
        message
    }
}

/// The one-line refusal for a state file at `path` that holds `unknown`, a
/// field, variant or version only a newer LangSpan writes.
pub(crate) fn written_by_newer(path: &Path, unknown: &str) -> String {
    format!(
        "{0} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or move {0} aside",
        path.display()
    )
}

/// [`or_newer`] for a repository file read from Git at `revision`, which a
/// person changes there rather than moves aside.
pub(crate) fn or_newer_at(revision: &str, error: &serde_json::Error, message: String) -> String {
    if unknown_name(error).is_some() {
        format!("{message}; if a newer LangSpan wrote it, upgrade, or change it at {revision}")
    } else {
        message
    }
}

/// [`written_by_newer`] for a repository file read from Git at `revision`.
pub(crate) fn written_by_newer_at(path: &Path, revision: &str, unknown: &str) -> String {
    format!(
        "{} at {revision} was written by a newer LangSpan (`{unknown}` is unknown to this build); upgrade, or change it at {revision}",
        path.display()
    )
}

/// `bytes` read from `path` as `T`, or `None`. When a newer LangSpan wrote
/// a field or variant this build lacks, one warning line names the file and
/// the unknown name: a hook skips such a record rather than stop.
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
        Some((host, id)) => format!("{} session {}", clean(host, 32), clean(id, 128)),
        None => format!("session {}", clean(session_id, 128)),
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
