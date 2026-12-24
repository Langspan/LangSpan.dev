use crate::{Command, Outcome};
use serde::{Deserialize, Serialize};

/// The version changes only for a breaking change: a field removed or
/// redefined, or a capability withdrawn. The coordinator answers no other.
pub const PROTOCOL_VERSION: u16 = 10;

/// Every capability this build knows, one line each in name order (ADR 0037).
/// Requests name them, so that a coordinator of the build before, still
/// running after an upgrade, sends their fields. This coordinator sends every
/// field to every client; only `chained_events`,
/// `intent_frames` and `subscriptions` choose.
pub const CAPABILITIES: &[&str] = &[
    "anchored_notes",
    "briefing_memory",
    "briefing_outcomes",
    "build_errors",
    "chained_events",
    "checkout_clock",
    "collision_resolve",
    "collisions",
    "composition_table",
    "confirmed_briefings",
    "delta_briefings",
    "exclusive_files",
    "git_trouble",
    "inflight_output",
    "inflight_partial",
    "intent_contracts",
    "intent_frames",
    "intent_lease",
    "intent_overlaps",
    "interface_calls",
    "interface_held",
    "interface_notices",
    "landing_held",
    "landing_rewrites",
    "lead_writes",
    "message_paths",
    "notice_recipients",
    "observed_unadmitted",
    "opaque_events",
    "outline_reads",
    "output_receipts",
    "place_told",
    "push_messages",
    "recap_since",
    "refusal_outcomes",
    "refused_roots",
    "remote_messages",
    "rename_held",
    "rename_holds",
    "renames",
    "reservations",
    "same_task",
    "semantic_status",
    "sender_source",
    "session_limits",
    "session_resume",
    "standing_decisions",
    "state_summary",
    "subscriptions",
    "swarm_add",
    "swarm_end",
    "swarm_headless",
    "swarm_observations",
    "swarm_pane_watcher",
    "swarm_wait_source",
    "swarms",
    "symbol_findings",
    "task_ledger",
    "tolerant_responses",
    "trails",
    "unreadable_waits",
    "usage",
    "versioned_keys",
    "wake",
    "withheld_events",
    "worked_examples",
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

    /// What a request that names `named` is granted: the named capabilities
    /// this build knows, or `OWN` when it names none. Names this build does
    /// not know are ignored.
    pub fn negotiate(named: Option<&[String]>) -> Self {
        let Some(named) = named else {
            return Self::OWN;
        };
        let mut granted = 0;
        for (bit, name) in CAPABILITIES.iter().enumerate() {
            if named.iter().any(|asked| asked == name) {
                granted |= 1 << bit;
            }
        }
        Self(granted)
    }

    /// Whether `name`, a capability of `CAPABILITIES`, is granted.
    pub fn has(self, name: &str) -> bool {
        let bit = CAPABILITIES.iter().position(|known| *known == name);
        debug_assert!(bit.is_some(), "{name} is not in CAPABILITIES");
        bit.is_some_and(|bit| self.0 & (1 << bit) != 0)
    }

    /// The granted names, in the table's order.
    pub fn names(self) -> Vec<String> {
        CAPABILITIES
            .iter()
            .filter(|name| self.has(name))
            .map(|name| (*name).to_string())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub request_id: String,
    pub command: Command,
    /// The capabilities the client reads (ADR 0037); none means `OWN`.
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
}

/// An answer. On the wire, the answer to a request that named a
/// capability the daemon does not know also carries `capabilities`, the
/// names granted (`encode_answer`); the client reads it before the response.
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
