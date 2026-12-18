use crate::{Command, Outcome};
use serde::{Deserialize, Serialize};

/// The version changes only for a breaking change: a field removed or
/// redefined, or a capability withdrawn. A new wire field adds a line to
/// `CAPABILITIES` instead (ADR 0037). Versions 3 to 10 are frozen shapes,
/// each mapped to its capability set by that table.
pub const PROTOCOL_VERSION: u16 = PROTOCOL_VERSION_10;
/// Roadmap A11's version, which added the outline reads.
pub const PROTOCOL_VERSION_10: u16 = 10;
/// Roadmap E1's version, answered in its own shape.
pub const PROTOCOL_VERSION_9: u16 = 9;
/// Issue #262's version, answered in its own shape.
pub const PROTOCOL_VERSION_8: u16 = 8;
/// Issue #222's version, answered in its own shape.
pub const PROTOCOL_VERSION_7: u16 = 7;
/// Roadmap F5's version, answered in its own shape.
pub const PROTOCOL_VERSION_6: u16 = 6;
/// The version of roadmap H9 and issue #214, answered in its own shape.
pub const PROTOCOL_VERSION_5: u16 = 5;
/// Roadmap D7's version, answered in its own shape.
pub const PROTOCOL_VERSION_4: u16 = 4;
/// The earliest version the daemon still answers, in that version's shape
/// (`encode_for`), so that a client of an earlier build keeps working after
/// the daemon is upgraded.
pub const OLDEST_PROTOCOL_VERSION: u16 = 3;

/// Every capability this build knows, one line each in name order, with the
/// first version whose clients have it without naming it (ADR 0037). A
/// capability added from now on has `None`: only a client that names it
/// gets it. The ADR's table lists the fields each one gates and the item
/// that added it. No line carries a trailing comment: rustfmt aligns those
/// across lines, so a new one would touch its neighbors.
pub const CAPABILITIES: &[(&str, Option<u16>)] = &[
    ("anchored_notes", Some(PROTOCOL_VERSION_9)),
    ("briefing_memory", Some(PROTOCOL_VERSION_7)),
    ("briefing_outcomes", None),
    ("build_errors", None),
    ("chained_events", None),
    ("checkout_clock", None),
    ("collision_resolve", None),
    ("collisions", None),
    ("composition_table", None),
    ("confirmed_briefings", None),
    ("delta_briefings", None),
    ("exclusive_files", None),
    ("git_trouble", None),
    ("inflight_output", None),
    ("inflight_partial", Some(PROTOCOL_VERSION_8)),
    ("intent_contracts", None),
    ("intent_frames", None),
    ("intent_lease", None),
    ("intent_overlaps", None),
    ("interface_calls", None),
    ("interface_held", None),
    ("interface_notices", Some(PROTOCOL_VERSION_5)),
    ("landing_held", None),
    ("landing_rewrites", Some(PROTOCOL_VERSION_6)),
    ("lead_writes", None),
    ("message_paths", None),
    ("notice_recipients", None),
    ("observed_unadmitted", None),
    ("opaque_events", None),
    ("outline_reads", Some(PROTOCOL_VERSION_10)),
    ("output_receipts", None),
    ("place_told", None),
    ("push_messages", None),
    ("recap_since", None),
    ("refusal_outcomes", Some(PROTOCOL_VERSION_5)),
    ("refused_roots", None),
    ("remote_messages", None),
    ("rename_held", None),
    ("rename_holds", None),
    ("renames", Some(PROTOCOL_VERSION_4)),
    ("reservations", None),
    ("same_task", None),
    ("semantic_status", None),
    ("sender_source", None),
    ("session_limits", None),
    ("session_resume", None),
    ("standing_decisions", None),
    ("state_summary", None),
    ("subscriptions", None),
    ("swarm_add", None),
    ("swarm_end", None),
    ("swarm_headless", None),
    ("swarm_observations", None),
    ("swarm_pane_watcher", None),
    ("swarm_wait_source", None),
    ("swarms", None),
    ("symbol_findings", Some(PROTOCOL_VERSION_6)),
    ("task_ledger", None),
    ("tolerant_responses", None),
    ("trails", Some(PROTOCOL_VERSION_4)),
    ("unreadable_waits", None),
    ("usage", None),
    ("versioned_keys", None),
    ("wake", None),
    ("withheld_events", None),
    ("worked_examples", None),
];

const _: () = assert!(CAPABILITIES.len() <= 128, "Capabilities is a 128-bit set");

/// `chained_events`' bit: its place in `CAPABILITIES`, which a test checks.
const CHAINED_EVENTS: u128 = 1 << 4;

/// A set of capabilities from `CAPABILITIES`: what a request is granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities(u128);

impl Capabilities {
    /// Every capability this build knows.
    pub const ALL: Self = Self(u128::MAX >> (128 - CAPABILITIES.len()));

    /// What this build's own requests name (`Request::new`): all but
    /// `chained_events`, whose links only a client that checks the log's
    /// chain reads, and which make each event page hold fewer events.
    pub const OWN: Self = Self(Self::ALL.0 & !CHAINED_EVENTS);

    /// Whether a client granted this set reads every field: it lacks at most
    /// `chained_events`, which only adds the links of a page's events.
    pub fn reads_every_field(self) -> bool {
        self.0 | CHAINED_EVENTS == Self::ALL.0
    }

    /// What a request of `version` that names `named` is granted: the named
    /// capabilities this build knows, or its version's when it names none.
    /// Names this build does not know are ignored.
    pub fn negotiate(version: u16, named: Option<&[String]>) -> Self {
        let mut granted = 0;
        for (bit, (name, since)) in CAPABILITIES.iter().enumerate() {
            let has = match named {
                Some(named) => named.iter().any(|asked| asked == name),
                None => since.is_some_and(|since| version >= since),
            };
            if has {
                granted |= 1 << bit;
            }
        }
        Self(granted)
    }

    /// Whether `name`, a capability of `CAPABILITIES`, is granted.
    pub fn has(self, name: &str) -> bool {
        let bit = CAPABILITIES.iter().position(|(known, _)| *known == name);
        debug_assert!(bit.is_some(), "{name} is not in CAPABILITIES");
        bit.is_some_and(|bit| self.0 & (1 << bit) != 0)
    }

    /// Whether a client granted this set reads what `version` reads. One of
    /// version V that names none holds exactly the capabilities whose
    /// "since" is at most V, and each version from 4 to 10 added one, so
    /// holding all of them is holding version V or later.
    pub fn reads_version(self, version: u16) -> bool {
        let of = Self::negotiate(version, None).0;
        self.0 & of == of
    }

    /// The granted names, in the table's order.
    pub fn names(self) -> Vec<String> {
        CAPABILITIES
            .iter()
            .filter(|(name, _)| self.has(name))
            .map(|(name, _)| (*name).to_string())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub request_id: String,
    pub command: Command,
    /// The capabilities the client reads (ADR 0037). A client of version 3
    /// to 10 from before the handshake names none and is granted its
    /// version's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
}

impl Request {
    /// A request at the current protocol version, naming every capability
    /// this build reads but `chained_events` (`Capabilities::OWN`). Build
    /// every request through this, so a new field is added here and not at
    /// each call site.
    pub fn new(request_id: impl Into<String>, command: Command) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: request_id.into(),
            command,
            capabilities: Some(Capabilities::OWN.names()),
        }
    }

    /// The same request at another protocol version, as a client of that
    /// version from before capabilities would send it: naming none.
    #[must_use]
    pub fn with_version(mut self, version: u16) -> Self {
        self.version = version;
        self.capabilities = None;
        self
    }
}

/// An answer. On the wire, the answer to a request that named a
/// capability the daemon does not know also carries `capabilities`, the
/// names granted (`encode_with`); the client reads it before the response.
/// A client ignores the fields it does not know in a response, its outcome
/// and the objects only responses carry (`tolerant_responses`, ADR 0015).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Response {
    pub version: u16,
    pub request_id: String,
    pub replayed: bool,
    pub generation: u64,
    pub lease_valid: Option<bool>,
    pub outcome: Outcome,
}

impl Response {
    /// The same response carrying another outcome: an answer cut to fit.
    pub fn with_outcome(&self, outcome: Outcome) -> Self {
        Self {
            version: self.version,
            request_id: self.request_id.clone(),
            replayed: self.replayed,
            generation: self.generation,
            lease_valid: self.lease_valid,
            outcome,
        }
    }
}
