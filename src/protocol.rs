//! Version 10 of the local IPC contract, one shape for every client (ADR 0037).
//! One bounded JSON line per connection.

use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read};

mod subscribe;
pub(crate) use subscribe::{Frame, ResyncReason, SubscribeCommand, SubscribeRequest};

pub use langspan_core::{PROTOCOL_VERSION, Request, Response};

/// `tags` of a note, with the tag that makes it a tripwire (roadmap B12)
/// when asked. The coordinator reads the tag by name.
pub fn with_tripwire(tags: &[String], tripwire: bool) -> Vec<String> {
    let mut tags = tags.to_vec();
    if tripwire {
        tags.push("tripwire".into());
    }
    tags
}

/// An event's place in the log's chain, for a request with
/// `chained` (ADR 0043, "The audit log"): `digest` is
/// `store::chain::link` of `prev_digest` and `stored`, the row's JSON exactly
/// as hashed. `stored` is `None` for an event shown redacted, whose stored JSON is not
/// sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) digest: String,
    pub(crate) prev_digest: String,
    pub(crate) stored: Option<String>,
}

/// `response` as one frame, with each event of a page given its `links`
/// entry.
pub(crate) fn encode_answer(
    response: &Response,
    links: &BTreeMap<u64, Link>,
) -> Result<Vec<u8>, crate::Error> {
    if links.is_empty() {
        return encode(response);
    }
    let mut value = serde_json::to_value(response)?;
    with_links(&mut value, links);
    encode(&value)
}

/// Each event of the page `value` holds, with the fields of its link.
fn with_links(value: &mut Value, links: &BTreeMap<u64, Link>) {
    let Some(Value::Array(events)) = value.pointer_mut("/outcome/events") else {
        return;
    };
    for entry in events {
        let Some(link) = entry
            .get("seq")
            .and_then(Value::as_u64)
            .and_then(|seq| links.get(&seq))
        else {
            continue;
        };
        let Value::Object(fields) = entry else {
            continue;
        };
        for (key, field) in [
            ("digest", Some(&link.digest)),
            ("prev_digest", Some(&link.prev_digest)),
            ("stored", link.stored.as_ref()),
        ] {
            if let Some(text) = field {
                fields.insert(key.into(), text.clone().into());
            }
        }
    }
}

/// Why a request that the running daemon cannot read is not sent.
pub fn unread_by_another_version(command: &langspan_core::Command) -> String {
    let command = serde_json::to_value(command).unwrap_or_default();
    let op = command.get("op").unwrap_or(&Value::Null);
    format!(
        "the running daemon cannot read the request {op}: it and this program, version {}, are different versions of LangSpan. If this session started before LangSpan was updated, restart the session; otherwise restart the daemon",
        env!("CARGO_PKG_VERSION")
    )
}

pub const MAX_FRAME_BYTES: usize = 65_536;

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, crate::Error> {
    let mut bytes = serde_json::to_vec(value)?;
    if bytes.len() >= MAX_FRAME_BYTES {
        return Err("JSON message exceeds the 64 KiB frame limit; narrow the request".into());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn read_frame(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    BufReader::new(reader.take((MAX_FRAME_BYTES + 1) as u64)).read_until(b'\n', &mut bytes)?;
    if bytes.len() > MAX_FRAME_BYTES || bytes.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected one newline-terminated JSON frame of at most 64 KiB",
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_core::Command;

    #[test]
    fn a_new_request_is_at_the_current_version_and_keeps_its_wire_shape() {
        let request = Request::new("r-1", Command::Status);
        assert_eq!(request.version, PROTOCOL_VERSION);
        assert_eq!(request.request_id, "r-1");
        assert_eq!(request.command, Command::Status);
        let wire: serde_json::Value = serde_json::from_slice(&encode(&request).unwrap()).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "version": PROTOCOL_VERSION,
                "request_id": "r-1",
                "command": serde_json::to_value(Command::Status).unwrap(),
            })
        );
    }
}
