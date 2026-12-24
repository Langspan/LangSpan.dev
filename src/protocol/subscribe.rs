//! `subscribe` and the frames that follow it (ADR 0043, "Transport"). The transport answers it, not the core: a
//! subscription decides nothing and records nothing.

use langspan_core::{Event, KeyPattern};
use serde::{Deserialize, Serialize};

/// A `subscribe` request: the envelope of a `Request`, whose command the
/// core does not know.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct SubscribeRequest {
    pub(crate) version: u16,
    pub(crate) request_id: String,
    pub(crate) command: SubscribeCommand,
    /// Give each event frame its link in the log's chain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) chained: bool,
    /// Send the intents that name a watched file, too (ADR 0047).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) intents: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SubscribeCommand {
    /// Keep the connection open and push each committed event that touches
    /// `keys`, or a file that depends on them up to `dependents` edges
    /// through the source index. The first subscription of a connection
    /// may name `after_seq`, the last event the client has; without it the
    /// stream starts at the newest event.
    Subscribe {
        workspace_id: String,
        session_id: String,
        keys: Vec<KeyPattern>,
        #[serde(default, skip_serializing_if = "is_zero")]
        dependents: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_seq: Option<u64>,
    },
}

fn is_zero(depth: &u8) -> bool {
    *depth == 0
}

/// What the coordinator writes on a connection that subscribed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Frame {
    /// The subscription `request_id` is open. Events after `after_seq`
    /// follow. `dependents` are the files watched for it through the source
    /// index, `truncated` when a bound cut them.
    Subscribed {
        version: u16,
        request_id: String,
        after_seq: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        dependents: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
    },
    /// A committed event, in log order, for the subscriptions it touches,
    /// with its digest in the event log's chain; to a stream with
    /// `chained`, also the digest it chains from and its stored JSON
    /// (`store::chain::Link`).
    Event {
        subscriptions: Vec<String>,
        seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prev_digest: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stored: Option<String>,
        event: Box<Event>,
    },
    /// The coordinator stops sending: every matching event up to
    /// `last_seq` was sent. The client reads the rest with `events` after
    /// it. The connection closes after this frame.
    Resync { last_seq: u64, reason: ResyncReason },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResyncReason {
    /// The client read too slowly and its queue filled.
    QueueFull,
    /// The next event does not fit one frame; an event page shows it.
    TooLarge,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::encode;

    #[test]
    fn a_subscribe_request_reads_with_its_defaults_and_refuses_an_unknown_field() {
        let text = r#"{"version":10,"request_id":"s-1","command":{"op":"subscribe","workspace_id":"app","session_id":"bob","keys":[{"key":{"type":"file","path":"src/a.rs"},"below":true}]}}"#;
        let request: SubscribeRequest = serde_json::from_str(text).unwrap();
        let SubscribeCommand::Subscribe {
            dependents,
            after_seq,
            ..
        } = &request.command;
        assert_eq!((*dependents, *after_seq), (0, None));
        assert_eq!(serde_json::to_string(&request).unwrap(), text);
        let unknown = text.replace(r#""below":true"#, r#""below":true,"x":1"#);
        assert!(serde_json::from_str::<SubscribeRequest>(&unknown).is_err());
    }

    /// The golden frames read into their types and write back byte for byte.
    #[test]
    fn the_golden_subscription_frames_round_trip() {
        let request = include_str!("../../fixtures/subscribe-frame-v10.json");
        let read: SubscribeRequest = serde_json::from_str(request).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap() + "\n", request);
        for frame in [
            include_str!("../../fixtures/subscribed-frame-v10.json"),
            include_str!("../../fixtures/event-frame-v10.json"),
            include_str!("../../fixtures/intent-event-frame-v10.json"),
            include_str!("../../fixtures/resync-frame-v10.json"),
        ] {
            let read: Frame = serde_json::from_str(frame).unwrap();
            let line = encode(&read).unwrap();
            assert_eq!(String::from_utf8(line).unwrap(), frame);
        }
    }
}
