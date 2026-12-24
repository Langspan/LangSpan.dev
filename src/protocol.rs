//! Version 10 of the local IPC contract, with named capabilities (ADR 0037).
//! One bounded JSON line per connection.

use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read};

mod subscribe;
pub(crate) mod wcp;
pub(crate) use subscribe::{
    Frame, ResyncReason, SUBSCRIPTIONS, SubscribeCommand, SubscribeRequest,
};

pub use langspan_core::{CAPABILITIES, Capabilities, PROTOCOL_VERSION, Request, Response};

/// A message to the session `to`, from `from`: a session and how it is known.
pub(crate) fn message_to(
    workspace_id: &str,
    from: (&str, &str),
    to: &str,
    text: String,
    paths: Vec<String>,
) -> langspan_core::Command {
    message(workspace_id, Some(from), to, text, paths)
}

fn message(
    workspace_id: &str,
    from: Option<(&str, &str)>,
    to: &str,
    text: String,
    paths: Vec<String>,
) -> langspan_core::Command {
    langspan_core::Command::SendMessage {
        workspace_id: workspace_id.to_owned(),
        from: from.map(|(session, _)| session.to_owned()),
        to: Some(to.to_owned()),
        text,
        paths,
        to_paths: Vec::new(),
        to_symbol: None,
        remote: false,
        sender_source: from.map(|(_, source)| source.to_owned()),
        now: false,
    }
}

/// LangSpan's own message: like the owner's it names no session, so its ID says whose it is.
pub(crate) fn notice(
    (kind, fields): (&str, &[&str]),
    (workspace_id, to): (&str, &str),
    text: String,
    paths: Vec<String>,
) -> Request {
    let id = crate::ids::wire_id(&format!("notice-{kind}"), fields);
    Request::new(id, message(workspace_id, None, to, text, paths))
}

pub fn is_notice(message_id: &str) -> bool {
    message_id.starts_with("lsh1-notice-")
}

pub(crate) fn unnamed_sender(message_id: &str) -> &'static str {
    match is_notice(message_id) {
        true => "LangSpan",
        false => "the owner",
    }
}

/// `tags` of a note, with the tag that makes it a tripwire (roadmap B12)
/// when asked. The coordinator reads the tag by name.
pub fn with_tripwire(tags: &[String], tripwire: bool) -> Vec<String> {
    let mut tags = tags.to_vec();
    if tripwire {
        tags.push("tripwire".into());
    }
    tags
}

/// An event's place in the log's chain, for a client granted
/// `chained_events` (ADR 0043, "The audit log"): `digest` is
/// `store::chain::link` of `prev_digest` and `stored`, the row's JSON exactly
/// as hashed. Both digests are `None` while the row waits to be chained;
/// `stored` is `None` for an event shown redacted, whose stored JSON is not
/// sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) digest: Option<String>,
    pub(crate) prev_digest: Option<String>,
    pub(crate) stored: Option<String>,
}

/// `response` as one frame, with each event of a page given its `links`
/// entry. When the client named a capability this build does not know, the
/// frame also carries `capabilities`, the names granted.
pub(crate) fn encode_answer(
    named: Option<&[String]>,
    response: &Response,
    links: &BTreeMap<u64, Link>,
) -> Result<Vec<u8>, crate::Error> {
    let unknown = named.is_some_and(|named| {
        named
            .iter()
            .any(|name| !CAPABILITIES.contains(&name.as_str()))
    });
    if !unknown && links.is_empty() {
        return encode(response);
    }
    let mut value = serde_json::to_value(response)?;
    if unknown && let Value::Object(fields) = &mut value {
        let granted = Capabilities::negotiate(named).names();
        fields.insert("capabilities".into(), granted.into());
    }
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
            ("digest", &link.digest),
            ("prev_digest", &link.prev_digest),
            ("stored", &link.stored),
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
        "the running daemon cannot read the request {op}: it and this program are different versions of LangSpan; restart the daemon, then this program"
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

/// The request one frame holds, without the `trail` 0.70.0 ends a session with.
pub fn read_request(frame: &[u8]) -> serde_json::Result<Request> {
    serde_json::from_slice(frame).or_else(|error| {
        let mut request: Value = serde_json::from_slice(frame)?;
        let command = request.get_mut("command").and_then(Value::as_object_mut);
        let ends = command.filter(|command| command.get("op") == Some(&"session_end".into()));
        match ends.and_then(|command| command.remove("trail")) {
            Some(_) => serde_json::from_value(request),
            None => Err(error),
        }
    })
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
#[path = "../tests/properties/answers.rs"]
mod properties;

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
                "capabilities": Capabilities::OWN.names(),
            })
        );
        let omitted: Vec<String> = Capabilities::ALL
            .names()
            .into_iter()
            .filter(|name| !Capabilities::OWN.has(name))
            .collect();
        assert_eq!(omitted, ["chained_events"]);
    }

    /// ADR 0037: a client that names a capability this build does not know
    /// is told those granted; any other gets the plain answer, whole,
    /// whatever it named.
    #[test]
    fn an_answer_names_what_was_granted_only_when_that_is_fewer() {
        let request: Request =
            serde_json::from_slice(include_bytes!("../fixtures/capabilities/request.json"))
                .unwrap();
        let named = request.capabilities.as_deref();
        assert_eq!(Capabilities::negotiate(named), Capabilities::ALL);
        let answer = include_bytes!("../fixtures/capabilities/answer.json");
        let mut value: serde_json::Value = serde_json::from_slice(answer).unwrap();
        value.as_object_mut().unwrap().shift_remove("capabilities");
        let response: Response = serde_json::from_value(value).unwrap();
        let sent =
            |named: Option<&[String]>| encode_answer(named, &response, &BTreeMap::new()).unwrap();
        assert_eq!(sent(named), answer);
        let whole = encode(&response).unwrap();
        assert_eq!(sent(Some(&Capabilities::ALL.names())), whole);
        assert_eq!(sent(Some(&[])), whole);
        assert_eq!(sent(None), whole);
    }
}
