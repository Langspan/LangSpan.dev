//! Version 10 of the local IPC contract, with named capabilities (ADR 0037).
//! One bounded JSON line per connection.

use langspan_core::Event as E;
use langspan_core::{
    Command, ContextUse, Event, Outcome, RecordedEvent, SessionActivity, StatusRecord,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read};

mod subscribe;
pub(crate) use subscribe::{
    Frame, ResyncReason, SUBSCRIPTIONS, SubscribeCommand, SubscribeRequest, encode_frame,
};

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
    ("git_trouble", None),
    ("inflight_output", None),
    ("inflight_partial", Some(PROTOCOL_VERSION_8)),
    ("intent_contracts", None),
    ("intent_frames", None),
    ("intent_overlaps", None),
    ("interface_calls", None),
    ("interface_held", None),
    ("interface_notices", Some(PROTOCOL_VERSION_5)),
    ("landing_held", None),
    ("landing_rewrites", Some(PROTOCOL_VERSION_6)),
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
    ("sender_source", None),
    ("session_limits", None),
    ("session_resume", None),
    ("standing_decisions", None),
    ("subscriptions", None),
    ("swarm_add", None),
    ("swarm_end", None),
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

const _: () = assert!(CAPABILITIES.len() <= 64, "Capabilities is a 64-bit set");

/// `chained_events`' bit: its place in `CAPABILITIES`, which a test checks.
const CHAINED_EVENTS: u64 = 1 << 4;

/// A set of capabilities from `CAPABILITIES`: what a request is granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities(u64);

impl Capabilities {
    /// Every capability this build knows.
    pub const ALL: Self = Self(u64::MAX >> (64 - CAPABILITIES.len()));

    /// What this build's own requests name (`Request::new`): all but
    /// `chained_events`, whose links only a client that checks the log's
    /// chain reads, and which make each event page hold fewer events.
    pub(crate) const OWN: Self = Self(Self::ALL.0 & !CHAINED_EVENTS);

    /// Whether a client granted this set reads every field: it lacks at most
    /// `chained_events`, which only adds the links of a page's events.
    pub(crate) fn reads_every_field(self) -> bool {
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

    /// Whether a client granted this set reads what `needs` names. One of
    /// version V that names none holds exactly the capabilities whose
    /// "since" is at most V, and each version from 4 to 10 added one, so
    /// holding all of them is holding version V or later.
    fn reads(self, needs: Needs) -> bool {
        match needs {
            Needs::Version(version) => {
                let of = Self::negotiate(version, None).0;
                self.0 & of == of
            }
            Needs::Capability(name) => self.has(name),
        }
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

/// `tags` of a note, with the tag that makes it a tripwire (roadmap B12)
/// when asked. The coordinator reads the tag by name.
pub fn with_tripwire(tags: &[String], tripwire: bool) -> Vec<String> {
    let mut tags = tags.to_vec();
    if tripwire {
        tags.push("tripwire".into());
    }
    tags
}

/// Whether the daemon answers requests of `version`: every version from
/// the oldest to this build's.
pub fn answers(version: u16) -> bool {
    (OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&version)
}

/// `response` as one frame for a client of `version` that names no
/// capabilities: in that version's shape.
pub fn encode_for(version: u16, response: &Response) -> Result<Vec<u8>, crate::Error> {
    encode_with(Capabilities::negotiate(version, None), None, response)
}

/// `response` as one frame for a client granted `granted`, which named
/// `named`. Clients read the objects with `deny_unknown_fields`, so an
/// answer carrying a field they lack would fail to read as a whole: theirs
/// is encoded without the fields of each capability it lacks. An event
/// page leaves out each event whose type the client cannot read
/// (`event_needs`), unless the client has `opaque_events` and reads any type
/// as an opaque event; a client with `withheld_events` is told how many in
/// `withheld`. When the client named one this build does not know, the
/// frame also carries `capabilities`, the names granted. A state record
/// given in parts is encoded by `encode_record_with` before it is cut.
pub fn encode_with(
    granted: Capabilities,
    named: Option<&[String]>,
    response: &Response,
) -> Result<Vec<u8>, crate::Error> {
    encode_chained(granted, named, response, &BTreeMap::new())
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

/// `encode_with`, with each event of a page given its `links` entry, to a
/// client granted `chained_events`.
pub(crate) fn encode_chained(
    granted: Capabilities,
    named: Option<&[String]>,
    response: &Response,
    links: &BTreeMap<u64, Link>,
) -> Result<Vec<u8>, crate::Error> {
    let names = granted.names();
    let answer = named.is_some_and(|named| named.iter().any(|name| !names.contains(name)));
    if granted.reads_every_field() && !answer && links.is_empty() {
        return encode(response);
    }
    let mut earlier = response.clone();
    if !granted.has("observed_unadmitted") {
        if let Outcome::Report { report } = &mut earlier.outcome {
            for host in &mut report.hosts {
                host.counts.edits_observed_unadmitted = None;
            }
            for session in &mut report.sessions {
                session.counts.edits_observed_unadmitted = None;
            }
        }
        reshape(
            &mut earlier.outcome,
            |a| a.edits_observed_unadmitted = None,
            |_| {},
        );
    }
    let withheld = without_unread_events(granted, &mut earlier.outcome);
    if !granted.has("outline_reads") {
        without_outline_reads(&mut earlier.outcome);
    }
    if !granted.has("briefing_outcomes") {
        without_briefing_outcomes(&mut earlier.outcome);
    }
    if !granted.has("inflight_partial")
        && let Outcome::Briefing { briefing } = &mut earlier.outcome
    {
        briefing.inflight_partial = false;
    }
    if !granted.has("briefing_memory") {
        without_briefing_memory(&mut earlier.outcome);
    }
    if !granted.has("recap_since")
        && let Outcome::Recap { recap } = &mut earlier.outcome
    {
        recap.since = None;
    }
    if !granted.has("notice_recipients")
        && let Outcome::Recap { recap } = &mut earlier.outcome
    {
        recap.notice_recipients.clear();
    }
    if !granted.has("refused_roots")
        && let Outcome::Dashboard { dashboard } = &mut earlier.outcome
    {
        dashboard.refused_roots.clear();
    }
    if !granted.has("rename_holds")
        && let Outcome::CallBreaks { callers, .. } = &mut earlier.outcome
    {
        callers.clear();
    }
    if !granted.has("intent_overlaps")
        && let Outcome::Intent { overlaps, .. } = &mut earlier.outcome
    {
        *overlaps = Default::default();
    }
    if !granted.has("intent_contracts")
        && let Outcome::Intent { intent, overlaps } = &mut earlier.outcome
    {
        intent.changes.clear();
        intent.reads.clear();
        intent.parts.clear();
        overlaps
            .entries
            .retain(|entry| entry.kind != langspan_core::OverlapKind::Contract);
    }
    if !granted.has("reservations")
        && let Outcome::Briefing { briefing } = &mut earlier.outcome
    {
        briefing.reserved.clear();
    }
    if !granted.has("swarms") {
        match &mut earlier.outcome {
            Outcome::Briefing { briefing } => briefing.swarm = None,
            Outcome::Dashboard { dashboard } => {
                dashboard.swarms.clear();
                dashboard.more_swarms = 0;
            }
            _ => {}
        }
    }
    if !granted.has("swarm_end") {
        without_swarm_end(&mut earlier.outcome);
    }
    if !granted.has("swarm_add") {
        match &mut earlier.outcome {
            Outcome::Swarm { swarm } => without_swarm_add(swarm),
            Outcome::Dashboard { dashboard } => {
                for view in &mut dashboard.swarms {
                    without_swarm_add(&mut view.swarm);
                    view.more_members = 0;
                }
            }
            _ => {}
        }
    }
    if !granted.has("task_ledger")
        && let Outcome::Briefing { briefing } = &mut earlier.outcome
    {
        briefing.tasks.clear();
        briefing.omitted_tasks = 0;
    }
    let mut value = serde_json::to_value(&earlier)?;
    if !granted.has("wake")
        && let Some(state) = value
            .pointer_mut("/outcome/state")
            .and_then(Value::as_object_mut)
    {
        state.remove("wakes");
    }
    earlier_shape(granted, &mut value);
    if let Value::Object(fields) = &mut value {
        if answer {
            fields.insert("capabilities".into(), names.into());
        }
        if withheld > 0 && granted.has("withheld_events") {
            fields.insert("withheld".into(), withheld.into());
        }
    }
    if granted.has("chained_events") {
        with_links(&mut value, links);
    }
    encode(&value)
}

fn without_swarm_end(outcome: &mut Outcome) {
    match outcome {
        Outcome::Dashboard { dashboard } => {
            dashboard.swarms.retain(|view| view.swarm.ended.is_none());
            for view in &mut dashboard.swarms {
                view.notice_count = 0;
            }
        }
        Outcome::Swarm { swarm }
            if swarm
                .ended
                .as_ref()
                .is_some_and(|e| e.reason != langspan_core::SwarmExitReason::ServerGone) =>
        {
            swarm.ended = None;
            swarm.stopped = true;
        }
        _ => {}
    }
}

fn without_swarm_add(swarm: &mut langspan_core::Swarm) {
    use langspan_core::SwarmMemberState;
    for member in &mut swarm.members {
        member.requested = None;
        member.requested_wall_ms = None;
        member.unstarted_reason = None;
        member.state = match member.state {
            SwarmMemberState::Requested => SwarmMemberState::Reserved,
            SwarmMemberState::Unstarted => SwarmMemberState::Exited,
            state => state,
        };
    }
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

/// `outcome`'s event page without the events `granted` cannot read: how
/// many were left out. A client of a frozen version reads events with
/// `deny_unknown_fields`, so one type it lacks would fail the whole page.
fn without_unread_events(granted: Capabilities, outcome: &mut Outcome) -> usize {
    let (Outcome::Events { events } | Outcome::Changes { events, .. }) = outcome else {
        return 0;
    };
    let before = events.len();
    events.retain(|recorded| reads_event(granted, &recorded.event));
    before - events.len()
}

/// Whether a client granted `granted` reads `event`'s type: the store pages
/// by it, so that events left out of a reply do not fill the page.
pub(crate) fn reads_event(granted: Capabilities, event: &Event) -> bool {
    granted.has("opaque_events") || granted.reads(event_needs(event))
}

/// `record`'s JSON as a client of `version` that names no capabilities
/// reads it.
pub fn encode_record_for(version: u16, record: &StatusRecord) -> Result<String, crate::Error> {
    encode_record_with(Capabilities::negotiate(version, None), record)
}

/// `record`'s JSON as a client granted `granted` reads it: the text the
/// store cuts into parts when the record is too large for a page. Parts are
/// pieces of text, so `encode_with` cannot reshape them; the store gives
/// each client the parts of its own record.
pub fn encode_record_with(
    granted: Capabilities,
    record: &StatusRecord,
) -> Result<String, crate::Error> {
    if granted.reads_every_field() {
        return Ok(serde_json::to_string(record)?);
    }
    let mut earlier = record.clone();
    if let StatusRecord::Activity { activity, .. } = &mut earlier {
        if !granted.has("observed_unadmitted") {
            activity.edits_observed_unadmitted = None;
        }
        if !granted.has("outline_reads") {
            activity_without_outline_reads(activity);
        }
        if !granted.has("briefing_memory") {
            activity_without_briefing_memory(activity);
        }
    }
    let mut value = serde_json::to_value(&earlier)?;
    earlier_shape(granted, &mut value);
    Ok(serde_json::to_string(&value)?)
}

pub(crate) fn inferred_wait(wait: langspan_core::SwarmWait) -> bool {
    serde_json::to_value(wait)
        .is_ok_and(|v| v.get("wait_source").and_then(Value::as_str) == Some("inferred"))
}

/// `value` without the fields of each capability `granted` lacks, apart
/// from those reshaped before it is a value (`without_outline_reads`,
/// `without_briefing_memory`, a briefing's `inflight_partial`).
fn earlier_shape(granted: Capabilities, value: &mut Value) {
    if !granted.has("swarm_wait_source") {
        strip(
            value,
            |f| f.get("type").and_then(Value::as_str) == Some("session_waiting_observed"),
            &["wait_source"],
        );
    }
    if !granted.has("swarm_observations") {
        strip(value, |f| has_all(f, &["kind", "since"]), &["wait_source"]);
        strip(
            value,
            |f| has_all(f, &["state", "session_id", "host", "lead"]),
            &["joined"],
        );
    }
    if !granted.has("swarm_pane_watcher") {
        strip(
            value,
            |f| f.get("type").and_then(Value::as_str) == Some("swarm_member_exited"),
            &["notify_lead"],
        );
        strip(
            value,
            |f| f.get("exit_reason").and_then(Value::as_str) == Some("pane_closed"),
            &["exit_reason"],
        );
        strip(value, |f| f.contains_key("is_lead"), &["notices"]);
        strip(
            value,
            |f| f.contains_key("swarm_id") && f.contains_key("members"),
            &["pending_notices", "notice_sequence", "session_exit_notices"],
        );
    }
    if !granted.has("inflight_output") {
        strip(
            value,
            |fields| fields.contains_key("worktree") && fields.contains_key("signature"),
            &["output_key"],
        );
    }
    if !granted.has("output_receipts") {
        strip(
            value,
            |fields| fields.get("kind").and_then(Value::as_str) == Some("next_session"),
            &["reserved_for"],
        );
    }
    if !granted.has("anchored_notes") {
        without_anchored_notes(value);
    }
    if !granted.has("landing_rewrites") {
        strip(value, is_landing, &LANDING_REWRITES);
    }
    if !granted.has("symbol_findings") {
        strip(value, is_check, &["symbol_findings"]);
    }
    // A check notice's (issue #703); no check record has `errors`.
    if !granted.has("build_errors") {
        strip(value, is_check, &["errors"]);
    }
    if !granted.has("refusal_outcomes") {
        strip(value, is_counts, &["refusal_outcomes"]);
    }
    // A peer's flags (issues #537 and #624); both are skipped when false.
    if !granted.has("same_task") {
        strip(value, is_peer, &["same_task"]);
    }
    if !granted.has("place_told") {
        strip(value, is_peer, &["place_told"]);
    }
    // Skipped when false, so a full view encodes as it did (issue #871).
    if !granted.has("delta_briefings") {
        strip(value, is_briefing, &["delta"]);
    }
    if !granted.has("intent_contracts") {
        strip(
            value,
            is_peer,
            &[
                "contract_changes",
                "contract_reads",
                "predicted",
                "prediction_unavailable",
            ],
        );
    }
    if !granted.has("interface_notices") {
        strip(value, is_briefing, &["interface_notice_ids"]);
    }
    if !granted.has("trails") {
        strip(value, is_briefing, &["trail"]);
        strip(value, is_recap, &["trails"]);
    }
    if !granted.has("renames") {
        without_renames(value);
    }
    if !granted.has("versioned_keys") {
        strip(value, is_lease, &["renamed_to"]);
    }
    if !granted.has("composition_table") {
        strip(value, is_lease, &["rebased_over"]);
        strip(value, is_key_version, &["change", "intent"]);
    }
    // Stored objects an earlier client reads with unknown fields refused
    // (ADR 0041): a link's choice, a sent message's flag and what a
    // teammate's publication carries.
    if !granted.has("sender_source") {
        strip(value, is_message, &["sender_source"]);
    }
    if !granted.has("message_paths") {
        recipients_to_everyone(value);
    }
    if !granted.has("remote_messages") {
        strip(value, is_remote_link, &["share_messages"]);
        strip(value, is_message, &["remote"]);
        strip(value, is_publication, &["messages"]);
    }
}

/// A remote link (`RemoteLink`, the only object with `participant` and
/// `signature`).
fn is_remote_link(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["participant", "signature"])
}

/// A message (`Message`, the only object with `message_id`, `workspace_id`
/// and `to`).
fn is_message(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["message_id", "workspace_id", "to"])
}

/// A publication (`Publication`, the only object with `participant`,
/// `sequence` and `work`).
fn is_publication(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["participant", "sequence", "work"])
}

/// A lease (`Lease`: an object with `lease_id`, `expires_at_ms` and `paths`).
/// No other object has `renamed_to` or `rebased_over`, so a wider match
/// strips nothing else.
fn is_lease(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["lease_id", "expires_at_ms", "paths"])
}

/// A key at a version (`StaleKey`, `KeyVersion`, `RecordedKey`: objects with
/// `key`, `version` and `hash`). Only a stale key has `change` or `intent`.
fn is_key_version(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["key", "version", "hash"])
}

/// What a client needs to read an event type (issue #331).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// A client of this version or later; every client that names
    /// capabilities is.
    Version(u16),
    /// A client granted this capability of `CAPABILITIES`.
    Capability(&'static str),
}

/// The "since" table: what a client needs to read `event`'s type. A type
/// gets the first version whose every build has it, or the capability that
/// added it; one added from now on gets a capability of its own, which no
/// frozen version has. The match is exhaustive, so a new type does not
/// compile until it has an entry. `fixtures/event-types/` holds the types
/// each release reads.
fn event_needs(event: &Event) -> Needs {
    match event {
        E::ContextAdded { .. } | E::ToldForgotten { .. } => Needs::Capability("briefing_memory"),
        E::NoteAnchorChanged { .. } => Needs::Capability("anchored_notes"),
        E::GitTroubleObserved { .. } => Needs::Capability("git_trouble"),
        E::Decided { .. } | E::DecisionForgotten { .. } => Needs::Capability("standing_decisions"),
        E::CollisionResolved { .. } => Needs::Capability("collision_resolve"),
        E::ReadOutlined { .. } => Needs::Capability("outline_reads"),
        E::MessageAcknowledged {
            via: Some(langspan_core::Delivery::Push),
            ..
        } => Needs::Capability("push_messages"),
        // A kind no frozen version reads (issue #739).
        E::WriteRefused {
            kind: langspan_core::RefusalKind::LandingHeld,
            ..
        } => Needs::Capability("landing_held"),
        // A kind, with its `renamed`, no frozen version reads (issue #810).
        E::WriteRefused {
            kind: langspan_core::RefusalKind::RenameHeld,
            ..
        } => Needs::Capability("rename_held"),
        // Made by a client's reader, never sent: no daemon holds one.
        E::Opaque { .. } => Needs::Capability("opaque_events"),
        E::HandoffOffered { .. } => Needs::Capability("output_receipts"),
        E::RemoteMessageDelivered { .. } => Needs::Capability("remote_messages"),
        E::SessionLimited { .. } => Needs::Capability("session_limits"),
        E::SessionResumed { .. } => Needs::Capability("session_resume"),
        E::KeysRecorded { .. } => Needs::Capability("versioned_keys"),
        E::UsageRecorded { .. } => Needs::Capability("usage"),
        E::ConflictTableLoaded { .. } => Needs::Capability("composition_table"),
        E::Reserved { .. } => Needs::Capability("reservations"),
        E::TaskAdded { .. } | E::TaskChanged { .. } => Needs::Capability("task_ledger"),
        E::SwarmMemberRequested { .. } | E::SwarmMemberUnstarted { .. } => {
            Needs::Capability("swarm_add")
        }
        E::SwarmEnded { end, .. } if end.reason != langspan_core::SwarmExitReason::ServerGone => {
            Needs::Capability("swarm_end")
        }
        E::SwarmJoinObserved { .. } => Needs::Capability("swarm_observations"),
        E::SwarmPaneClosed { .. } => Needs::Capability("swarm_pane_watcher"),
        E::SwarmMemberExited { reason, .. } => exit_needs(*reason),
        E::SwarmStarted { .. }
        | E::SwarmMemberStarted { .. }
        | E::SwarmMemberJoined { .. }
        | E::SwarmMemberRebound { .. }
        | E::SwarmOpened { .. }
        | E::SwarmEnded { .. }
        | E::SwarmStopped { .. }
        | E::SessionWaitingObserved { .. } => Needs::Capability("swarms"),
        E::WakeEnabled { .. }
        | E::WakeDisabled { .. }
        | E::WakeStarted { .. }
        | E::WakeBound { .. }
        | E::WakeAnswered { .. }
        | E::WakeFinished { .. }
        | E::WakeFailed { .. } => Needs::Capability("wake"),
        E::ExampleRecorded { .. } | E::ExampleShown { .. } | E::ExampleRetired { .. } => {
            Needs::Capability("worked_examples")
        }
        // A result no frozen version reads (issue #244).
        E::WriteWaited {
            result: langspan_core::WaitResult::RefusedUnreadable,
            ..
        } => Needs::Capability("unreadable_waits"),
        // A delivery no frozen version reads (issue #881).
        E::InterfaceNoticesTold {
            via: langspan_core::NoticeVia::Admission,
            ..
        } => Needs::Capability("interface_held"),
        // Added at version 5 without a new version (#214).
        E::InterfaceNoticesTold { .. } => Needs::Version(6),
        // Added at version 4 without a new version (roadmap B28 and C9).
        E::WriteWaited { .. }
        | E::RefusalSettled { .. }
        | E::PolicySet { .. }
        | E::TrailRecorded { .. }
        | E::TrailTaken { .. } => Needs::Version(5),
        // Added in 0.2.0, which still spoke version 3.
        E::WorkspaceMoved { .. }
        | E::WorkspaceRemoved { .. }
        | E::SessionSeen { .. }
        | E::PresenceObserved { .. }
        | E::PresenceSet { .. }
        | E::SessionAdopted { .. }
        | E::InflightDelivered { .. }
        | E::TestsRecorded { .. }
        | E::FlakyTestForgotten { .. }
        | E::InterfaceDependentsFound { .. }
        | E::MessageRetracted { .. }
        | E::RetractionDelivered { .. }
        | E::CheckoutRunObserved { .. }
        | E::UncoordinatedChanged { .. }
        | E::UncoordinatedDelivered { .. } => Needs::Version(4),
        // Release 0.1.0's.
        E::Booted { .. }
        | E::ClockAnchored { .. }
        | E::WriteRefused { .. }
        | E::WorkspaceRegistered { .. }
        | E::SessionRegistered { .. }
        | E::SessionLivenessObserved { .. }
        | E::IntentSet { .. }
        | E::IntentEnded { .. }
        | E::LeaseGranted { .. }
        | E::LeaseCompleted { .. }
        | E::LeaseExpired { .. }
        | E::OperationObserved { .. }
        | E::DiskObserved { .. }
        | E::BranchObserved { .. }
        | E::WorkspaceGitObserved { .. }
        | E::SessionPrompted { .. }
        | E::PromptTargetsSet { .. }
        | E::SessionEnded { .. }
        | E::SessionStopped { .. }
        | E::ToolBatchObserved { .. }
        | E::BriefingDelivered { .. }
        | E::InterfaceAlerted { .. }
        | E::SourceObserved { .. }
        | E::RemoteEnabled { .. }
        | E::RemoteDisabled { .. }
        | E::RemotePublished { .. }
        | E::RemoteObserved { .. }
        | E::RemoteForgotten { .. }
        | E::RemoteWithdrawn { .. }
        | E::CheckRecorded { .. }
        | E::AutoCheckEnabled { .. }
        | E::AutoCheckDisabled { .. }
        | E::CheckReported { .. }
        | E::CheckDelivered { .. }
        | E::Landed { .. }
        | E::TurnTaken { .. }
        | E::TurnReleased { .. }
        | E::TurnRenewed { .. }
        | E::TurnExpired { .. }
        | E::TurnQueueJoined { .. }
        | E::TurnQueueSeen { .. }
        | E::TurnQueueLeft { .. }
        | E::InterfaceChanged { .. }
        | E::Remembered { .. }
        | E::Forgotten { .. }
        | E::MessageSent { .. }
        | E::MessageAcknowledged { .. }
        | E::ScanFailed { .. }
        | E::ScanRecovered { .. }
        | E::ScanCoverageObserved { .. }
        | E::CheckoutChanged { .. }
        | E::HostNotInstalled { .. }
        | E::HostCleared { .. } => Needs::Version(OLDEST_PROTOCOL_VERSION),
    }
}

fn exit_needs(reason: Option<langspan_core::SwarmExitReason>) -> Needs {
    if reason == Some(langspan_core::SwarmExitReason::PaneClosed) {
        Needs::Capability("swarm_pane_watcher")
    } else {
        Needs::Capability("swarms")
    }
}

/// `value` without `keys` in each object `is` picks.
fn strip(value: &mut Value, is: fn(&Map<String, Value>) -> bool, keys: &[&str]) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| strip(item, is, keys)),
        Value::Object(fields) => {
            if is(fields) {
                for key in keys {
                    fields.shift_remove(*key);
                }
            }
            fields.values_mut().for_each(|field| strip(field, is, keys));
        }
        _ => {}
    }
}

/// A message to the sessions concerned with files (roadmap E4) reads, to a
/// client that does not know the recipient, as one to every session: the
/// daemon already chose who is shown it.
fn recipients_to_everyone(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(recipients_to_everyone),
        Value::Object(fields) => {
            if fields.get("kind").and_then(Value::as_str) == Some("paths")
                && has_all(fields, &["paths", "at_ms", "generation"])
            {
                fields.clear();
                fields.insert("kind".into(), Value::String("everyone".into()));
            } else {
                fields.values_mut().for_each(recipients_to_everyone);
            }
        }
        _ => {}
    }
}

fn has_all(fields: &Map<String, Value>, keys: &[&str]) -> bool {
    keys.iter().all(|key| fields.contains_key(*key))
}

/// `activity` without `briefing_memory` (issue #222). Every such field is
/// skipped when empty, so emptying it leaves it out.
fn activity_without_briefing_memory(activity: &mut SessionActivity) {
    activity.told = Vec::new();
    activity.told_at_ms = 0;
    activity.context = ContextUse::default();
}

/// `activity` without `outline_reads` (roadmap A11): `outlined`, skipped
/// when empty.
fn activity_without_outline_reads(activity: &mut SessionActivity) {
    activity.outlined = Vec::new();
}

/// Apply `activity` to each session activity `outcome` carries, and
/// `events` to each event page.
fn reshape(
    outcome: &mut Outcome,
    activity: fn(&mut SessionActivity),
    events: fn(&mut Vec<RecordedEvent>),
) {
    match outcome {
        Outcome::Status { state, .. } => state.activities_mut().for_each(activity),
        Outcome::StatusRecords { records, .. } => {
            for record in records {
                if let StatusRecord::Activity { activity: a, .. } = record {
                    activity(a);
                }
            }
        }
        Outcome::Events { events: page } | Outcome::Changes { events: page, .. } => events(page),
        _ => {}
    }
}

/// `outcome` without `outline_reads` (roadmap A11): a session activity's
/// `outlined`. Its `read_outlined` event is left out of an event page by
/// `without_unread_events`. No such client sends `outline_read`, so its
/// `read_outline` answer needs no earlier shape.
fn without_outline_reads(outcome: &mut Outcome) {
    reshape(outcome, activity_without_outline_reads, |_| {});
}

/// `outcome` without `briefing_memory` (issue #222). Every field it added
/// is skipped when empty, so emptying it leaves it out. Its
/// `context_added` and `told_forgotten` events are left out of an event
/// page by `without_unread_events`.
fn without_briefing_memory(outcome: &mut Outcome) {
    if let Outcome::Briefing { briefing } = outcome {
        briefing.unchanged = 0;
    }
    reshape(outcome, activity_without_briefing_memory, |events| {
        for recorded in events {
            if let Event::BriefingDelivered {
                told, told_at_ms, ..
            } = &mut recorded.event
            {
                *told = Vec::new();
                *told_at_ms = None;
            }
        }
    });
}

/// `outcome` without `briefing_outcomes` (issue #43): the `paths` of each
/// delivery in an event page.
fn without_briefing_outcomes(outcome: &mut Outcome) {
    reshape(
        outcome,
        |_| {},
        |events| {
            for recorded in events {
                if let Event::BriefingDelivered { paths, .. } = &mut recorded.event {
                    *paths = Vec::new();
                }
            }
        },
    );
}

/// Whether a daemon that granted `granted` reads `command` once reshaped by
/// `for_capabilities`. A daemon without `landing_rewrites` refuses a
/// request to record a landing with `rebased` or `adapted` commits as
/// unreadable, which is too late once the push is done, so a landing asks
/// this before it pushes (roadmap F5). A note with a symbol or tags, and a
/// recap by tag, are not sent to a daemon without `anchored_notes`
/// (roadmap E1), nor a recap asked for `since` to one without
/// `recap_since` (roadmap C10). A check of renamed names alone is not sent
/// to a daemon without `rename_holds` (issue #213), nor a confirmation of
/// told items to one without `confirmed_briefings` (issue #531), nor a
/// message for other machines to one without `remote_messages` (ADR 0041),
/// nor a reservation to one without `reservations` (ADR 0044).
pub fn fits_with(granted: Capabilities, command: &Command) -> bool {
    match command {
        Command::ConfirmTold { .. } => granted.has("confirmed_briefings"),
        Command::SessionResume { .. } => granted.has("session_resume"),
        Command::ConfirmMessageOutput { inflight_keys, .. } => {
            granted.has("output_receipts")
                && (inflight_keys.is_empty() || granted.has("inflight_output"))
        }
        Command::Examples { .. } | Command::RetireExample { .. } | Command::ShowExample { .. } => {
            granted.has("worked_examples")
        }
        Command::SendMessage { remote, now, .. } => {
            (granted.has("remote_messages") || !remote) && (granted.has("push_messages") || !now)
        }
        Command::AckMessage { pushed, .. } => granted.has("push_messages") || !pushed,
        Command::Reserve { .. } => granted.has("reservations"),
        Command::IntentPlan { .. } => granted.has("intent_contracts"),
        Command::RecordLanding {
            rebased, adapted, ..
        } => granted.has("landing_rewrites") || (rebased.is_empty() && adapted.is_empty()),
        Command::Remember { symbol, tags, .. } => {
            granted.has("anchored_notes") || (symbol.is_none() && tags.is_empty())
        }
        Command::Recap { tag, since, .. } => {
            (granted.has("anchored_notes") || tag.is_none())
                && (granted.has("recap_since") || since.is_none())
        }
        Command::CheckCalls { calls, renamed, .. } => {
            granted.has("rename_holds") || !calls.is_empty() || renamed.is_empty()
        }
        Command::ReportKeys { .. } => granted.has("versioned_keys"),
        Command::RecordGitTrouble { .. } | Command::GitTrouble { .. } => granted.has("git_trouble"),
        Command::Decide { .. } | Command::Decisions { .. } => granted.has("standing_decisions"),
        Command::Collisions { .. } => granted.has("collisions"),
        Command::CollisionResolve { .. } => granted.has("collision_resolve"),
        Command::TaskAdd { .. } | Command::TaskUpdate { .. } | Command::TaskList { .. } => {
            granted.has("task_ledger")
        }
        Command::ObserveSwarm {
            step: langspan_core::SwarmStep::PaneClosed { .. },
            ..
        } => granted.has("swarms") && granted.has("swarm_pane_watcher"),
        Command::SwarmEnd { .. }
        | Command::SwarmGet {
            swarm_id: Some(_), ..
        } => granted.has("swarms") && granted.has("swarm_end"),
        Command::SwarmAdd { .. }
        | Command::ObserveSwarm {
            step: langspan_core::SwarmStep::Unstarted { .. },
            ..
        } => granted.has("swarms") && granted.has("swarm_add"),
        Command::SwarmStart { .. }
        | Command::SwarmGet { .. }
        | Command::ObserveSwarm { .. }
        | Command::SwarmAttach { .. }
        | Command::SwarmStop { .. }
        | Command::ObserveSessionWaiting { .. } => granted.has("swarms"),
        Command::WakeEnable { .. }
        | Command::WakeDisable { .. }
        | Command::ObserveWake { .. }
        | Command::WakeAttach { .. }
        | Command::WakeAnswer { .. } => granted.has("wake"),
        _ => true,
    }
}

/// Whether a daemon answering `version`, to a request naming no
/// capabilities, reads `command` (`fits_with` of that version's).
pub fn fits(version: u16, command: &Command) -> bool {
    fits_with(Capabilities::negotiate(version, None), command)
}

/// `command` as a daemon that granted `granted` reads it. A briefing of
/// changes only (`briefing_memory`, issue #222) is asked of a daemon
/// without it as the full view, which is all that daemon gives. A check is
/// recorded without its findings (`symbol_findings`, issue #265), which
/// are advisory, by a daemon that cannot read them. A write check asks a
/// daemon without `rename_holds` about its calls only, so it holds nothing
/// (issue #213). A hook's briefing is asked of a daemon without
/// `confirmed_briefings` as before: told when decided (issue #531).
pub fn for_capabilities(granted: Capabilities, command: &mut Command) {
    if !granted.has("swarm_wait_source")
        && let Command::ObserveSessionWaiting { wait_source, .. } = command
    {
        *wait_source = None;
    }
    if !granted.has("swarm_observations")
        && let Command::SwarmAttach { join_event, .. } = command
    {
        *join_event = None;
    }
    if let Command::ObserveCheckoutRun {
        finished_clock_ms, ..
    } = command
        && !granted.has("checkout_clock")
    {
        *finished_clock_ms = None;
    }
    if let Command::Brief {
        confirm_inflight, ..
    } = command
        && !granted.has("inflight_output")
    {
        *confirm_inflight = false;
    }
    if let Command::Brief {
        confirm_messages, ..
    } = command
        && !granted.has("output_receipts")
    {
        *confirm_messages = false;
    }
    if let Command::Brief { confirm, .. } = command
        && !granted.has("confirmed_briefings")
    {
        *confirm = false;
    }
    // A daemon without it has no remote messages to give (ADR 0041).
    if let Command::Brief {
        remote_messages, ..
    } = command
        && !granted.has("remote_messages")
    {
        *remote_messages = false;
    }
    // Advisory: the check's result and notice are recorded without them.
    if let Command::RecordCheck {
        report: Some(report),
        ..
    } = command
        && !granted.has("build_errors")
    {
        report.errors.clear();
    }
    match command {
        Command::Brief { changes_only, .. } if !granted.has("briefing_memory") => {
            *changes_only = false;
        }
        Command::RecordCheck {
            symbol_findings, ..
        } if !granted.has("symbol_findings") => *symbol_findings = None,
        Command::CheckCalls { renamed, .. } if !granted.has("rename_holds") => renamed.clear(),
        // The sender is still recorded; only where it came from is lost.
        Command::SendMessage { sender_source, .. } if !granted.has("sender_source") => {
            *sender_source = None;
        }
        Command::AdmitTool { keys, called, .. } => {
            // Decided per file, as ADR 0043 keeps a request without keys.
            if !granted.has("versioned_keys") {
                keys.clear();
            }
            // Held for listed files only, as before issue #917.
            if !granted.has("interface_calls") {
                called.clear();
            }
        }
        _ => {}
    }
}

/// Why `command`, which does not fit a daemon of `version`, is not sent.
pub fn unfit(version: u16, command: &Command) -> String {
    match command {
        Command::SendMessage { remote: true, .. } => format!(
            "{}: The running coordinator cannot send messages to other machines. Restart it with this version of LangSpan.",
            langspan_core::ErrorCode::RemoteMessagesUnsupported.as_str()
        ),
        Command::SendMessage { now: true, .. } => {
            "The running coordinator cannot push a message into a session. Send it without --now, or restart the coordinator with this version of LangSpan.".into()
        }
        _ => older_daemon(version),
    }
}

/// Why a request that does not fit a daemon of `version` is not sent.
pub fn older_daemon(version: u16) -> String {
    format!(
        "the running daemon speaks protocol version {version}, which cannot read this request (a rebased or adapted landing, a note's symbol or tags, a recap's since, a rename check, a reservation, or a report of versioned keys); restart the daemon after upgrading LangSpan"
    )
}

/// The fields `anchored_notes` gates in a note (`Note` and a recall's
/// `RecalledNote`: the only objects of the protocol with `note_id`, `text`
/// and `paths`), roadmap E1.
const ANCHORED_NOTE_FIELDS: [&str; 3] = ["anchor", "anchor_state", "tags"];

fn is_note(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["note_id", "text", "paths"])
}

/// `value` without `anchored_notes`. A client without it would show an
/// anchored note without its state, so one whose definition is not known
/// to be unchanged is left out; a current one is shown as a plain note
/// about its files.
fn without_anchored_notes(value: &mut Value) {
    match value {
        Value::Array(items) => {
            items.retain(|item| match item {
                Value::Object(fields) if is_note(fields) => fields
                    .get("anchor_state")
                    .is_none_or(|held| held == "current"),
                _ => true,
            });
            items.iter_mut().for_each(without_anchored_notes);
        }
        Value::Object(fields) => {
            if is_note(fields) {
                for key in ANCHORED_NOTE_FIELDS {
                    fields.shift_remove(key);
                }
            }
            fields.values_mut().for_each(without_anchored_notes);
        }
        _ => {}
    }
}

/// The fields `landing_rewrites` gates in a landing (`Landing`: the only
/// objects of the protocol with both `landing_id` and `check_id`).
const LANDING_REWRITES: [&str; 2] = ["rebased", "adapted"];

fn is_landing(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["landing_id", "check_id"])
}

/// A check record (`CheckRecord`: the only objects of the protocol with
/// both `check_id` and `duration_ms`).
fn is_check(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["check_id", "duration_ms"])
}

/// A report's counts (`ReportCounts`: the only objects of the protocol
/// with both `edits_admitted` and `retried_unchanged`).
fn is_counts(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["edits_admitted", "retried_unchanged"])
}

/// A briefing (`Briefing`, the only object with `changed` and
/// `omitted_peers`). Its `trail` (roadmap C9) is not offered again once
/// taken, so a client without `trails` is told none.
fn is_briefing(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["changed", "omitted_peers"])
}

/// A peer in a briefing (`PeerWork`, the only object with `session_id`,
/// `workspace_root`, `same_workspace` and `overlap`).
fn is_peer(fields: &Map<String, Value>) -> bool {
    has_all(
        fields,
        &["session_id", "workspace_root", "same_workspace", "overlap"],
    )
}

/// A recap (`Recap`, with `sessions` and `omitted_sessions`).
fn is_recap(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["sessions", "omitted_sessions"])
}

/// The fields `renames` gates in an interface change (`InterfaceChange`,
/// which has `name`) and in a history entry (`HistoryEntry`, which has
/// `seq`).
const CHANGE_FIELDS_SINCE_4: [&str; 4] = ["before_name", "evidence", "before_path", "private"];
const ENTRY_FIELDS_SINCE_4: [&str; 3] = ["after_name", "evidence", "before_path"];
/// The field `renames` gates in an in-flight symbol (`InflightSymbol`,
/// `InflightNotice`: the only objects with `signature` and `mentioned_in`).
const INFLIGHT_FIELD_SINCE_4: &str = "renamed_from";

/// An interface change or a history entry: the objects of the protocol
/// with all of `kind`, `change`, `before` and `after`. A write check's
/// signature change (`WriteCheckSymbol`, roadmap B26) has them too; it
/// carries none of the fields `renames` gates, so it passes unchanged.
fn is_change(fields: &Map<String, Value>) -> bool {
    has_all(fields, &["kind", "change", "before", "after"])
}

/// `value` without `renames` (roadmap D7), and without interface changes
/// of definitions that are not exported (`private`, history only).
fn without_renames(value: &mut Value) {
    match value {
        Value::Array(items) => {
            items.retain(|item| {
                !matches!(item, Value::Object(fields)
                    if is_change(fields) && fields.get("private") == Some(&Value::Bool(true)))
            });
            items.iter_mut().for_each(without_renames);
        }
        Value::Object(fields) => {
            if is_change(fields) {
                let added: &[&str] = if fields.contains_key("seq") {
                    &ENTRY_FIELDS_SINCE_4
                } else {
                    &CHANGE_FIELDS_SINCE_4
                };
                for key in added {
                    fields.shift_remove(*key);
                }
            }
            if has_all(fields, &["signature", "mentioned_in"]) {
                fields.shift_remove(INFLIGHT_FIELD_SINCE_4);
            }
            fields.values_mut().for_each(without_renames);
        }
        _ => {}
    }
}
pub const MAX_FRAME_BYTES: usize = 65_536;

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
        // Every capability but the chain's links, which a page sent to this
        // build's own clients does without.
        assert_eq!(
            Capabilities(Capabilities::ALL.0 ^ Capabilities::OWN.0).names(),
            ["chained_events"]
        );
        assert!(Capabilities::OWN.reads_every_field() && Capabilities::ALL.reads_every_field());
        let older = request.with_version(3);
        assert_eq!(older.version, 3);
        assert_eq!(older.request_id, "r-1");
        assert_eq!(older.capabilities, None);
    }

    /// Issue #331: every event type has an entry in the "since" table
    /// (`event_needs`, an exhaustive match, so a new type does not compile
    /// without one). A type the newest release does not read needs a
    /// capability no frozen version has, so it reaches only a client that
    /// names it.
    #[test]
    fn an_event_type_no_release_reads_needs_a_capability_of_its_own() {
        let newest: Vec<&str> = include_str!("../fixtures/event-types/0.8.0.txt")
            .lines()
            .collect();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if !path.to_string_lossy().ends_with("-event-v10.json") {
                continue;
            }
            let event: Event = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let name = serde_json::to_value(&event).unwrap()["type"].clone();
            let needs = event_needs(&event);
            if let Needs::Capability(capability) = needs {
                assert!(
                    CAPABILITIES.iter().any(|(known, _)| *known == capability),
                    "{name}: {capability}"
                );
            }
            if !newest.contains(&name.as_str().unwrap()) {
                assert!(
                    matches!(needs, Needs::Capability(capability)
                        if CAPABILITIES.contains(&(capability, None))),
                    "{name} is read by no release: {needs:?}"
                );
            }
        }
    }
}
