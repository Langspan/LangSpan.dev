//! Briefing: what a session is told and what it has already been told.

// The arm functions take what the arm's pattern bound, as bound (`&String`,
// `&Vec<_>`), so that each body moved out of the match unchanged.
#![allow(clippy::ptr_arg)]

mod delivery;
mod peers;
mod same_task;

pub(crate) use delivery::apply_briefing_delivered;

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::inflight_budget::select_inflight;
use crate::{
    AnchorState, BRIEF_INTERFACE_NOTICES, BRIEF_MESSAGES, CheckNotice, CheckoutChange,
    CheckoutNotice, Command, CoreError, Decision, Event, INFLIGHT_CANDIDATES, INFLIGHT_MENTIONS,
    InflightNotice, InflightSymbol, InterfaceImpact, LeftWork, LivenessStatus, MAX_TOLD,
    MESSAGE_BRIEF_BYTES, Message, Note, NoticeVia, Outcome, PresencePath, RecentChanges, Recipient,
    Session, SessionId, StaleRead, State, UNCOORDINATED_LINE_LIMIT, UncoordinatedNotice, anchors,
    concerned_paths, current_session, error, fingerprint_u64, in_flight_delivered, inflight_key,
    inflight_notice, inflight_told, interface_impacts, is_false, is_zero, known_versions,
    left_work, message_cost, reaches, recent, related_workspace, takes_handoff, told_notices,
    uncoordinated_owed,
};

/// A briefing outcome stays well inside one 64 KiB transport frame.
const BRIEF_BYTES: usize = 40 * 1024;

const MAX_BRIEF_PEERS: u32 = 16;
/// Moves of the checkout one briefing tells.
const BRIEF_CHECKOUTS: usize = 2;
pub const BRIEF_PATHS: usize = 8;
/// Activity older than this, within one generation, is left out of briefings.
pub const BRIEF_HORIZON_MS: u64 = 30 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentPath {
    pub path: String,
    pub age_ms: u64,
}

/// One other session's relevant work, as shown to the asking session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PeerWork {
    pub session_id: String,
    pub workspace_id: String,
    pub workspace_root: String,
    /// False for a linked worktree of the same repository: overlap there is
    /// logical, and no admission in one blocks the other.
    pub same_workspace: bool,
    pub branch_ref: Option<String>,
    pub liveness: Option<LivenessStatus>,
    /// The host reported this session over; `recent` is what it left behind.
    pub ended: bool,
    pub summary: Option<String>,
    pub intent: Option<String>,
    pub editing: Vec<String>,
    pub recent: Vec<RecentPath>,
    /// Paths this peer shares with the asking session's own work. The
    /// asking session's prompt targets count as its work here.
    pub overlap: Vec<String>,
    /// Paths this peer's last prompt points at (its prompt targets) that the
    /// asking session works on or its own prompt points at, and that are not
    /// already in `overlap`. Advisory: it never holds a write (roadmap C8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_overlap: Vec<String>,
    /// Shared paths this delivery has no room for: untold, so the next one
    /// lists them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more_shared: u32,
    /// This peer's last prompt points at a file the asking session's prompt
    /// points at or holds, or the other way round: the same task, by those
    /// records alone (issue #537). Told once; never for a subagent's line to
    /// its parent. Advisory: it never holds a write.
    #[serde(default, skip_serializing_if = "is_false")]
    pub same_task: bool,
    /// How this peer is related to the asking session through a host
    /// subagent; absent for an unrelated session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relation: Option<PeerRelation>,
    /// Where this peer was recently looking (presence, roadmap A13): at most
    /// `PRESENCE_PATHS`, newest first, none it is editing or edited, within
    /// the asking session's presence window. Advisory: it never holds,
    /// refuses or delays anything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looking: Vec<PresencePath>,
    /// The session was told this peer's worktree and branch in this context
    /// (issue #624), so its line can name it alone. Changes only; absent: untold.
    #[serde(default, skip_serializing_if = "is_false")]
    pub place_told: bool,
    /// This peer's last reply ended on a usage or rate limit (issue #93) and
    /// it has not prompted since. Its intent stays set; nothing is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limited: Option<crate::sessions::Limited>,
}

/// A peer that belongs to the same host conversation as the asking session.
/// A subagent's own parent is never a peer in its briefing (ADR 0004).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PeerRelation {
    /// A subagent the asking session started.
    Subagent,
    /// Another subagent of the asking subagent's parent.
    Sibling,
}

/// How `peer` is related to `me` through a host subagent, if at all.
fn relation(me: &Session, peer: &Session) -> Option<PeerRelation> {
    if peer.parent.as_deref() == Some(me.session_id.as_str()) {
        Some(PeerRelation::Subagent)
    } else if me.parent.is_some() && me.parent == peer.parent {
        Some(PeerRelation::Sibling)
    } else {
        None
    }
}

/// What a briefing of `session_id` compares in-flight work with: the
/// session's workspace, and the files it works on or has read. `None` for
/// a session that is not current.
pub fn briefing_concern(
    state: &State,
    session_id: &str,
    now_ms: u64,
) -> Option<(String, BTreeSet<String>)> {
    let me = current_session(state, session_id).ok()?;
    Some((me.workspace_id.clone(), concerned_paths(state, me, now_ms)))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Briefing {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm: Option<crate::SwarmBrief>,
    /// False when the same peers and paths were already delivered.
    pub changed: bool,
    pub peers: Vec<PeerWork>,
    pub omitted_peers: u32,
    /// Items left out because this session was already told them and they
    /// are unchanged, in a briefing asked for with `changes_only` (#222).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unchanged: u32,
    /// Told something earlier in this host session: no fixed text (#871).
    #[serde(default, skip_serializing_if = "is_false")]
    pub delta: bool,
    /// Files this session read that a peer in the same checkout has since
    /// reported editing. Detection after the fact, from reported edits only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stale_reads: Vec<StaleRead>,
    /// Exported symbols a peer changed that this session's files mention by
    /// name. A name match, not a resolved dependency.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interface_changes: Vec<InterfaceImpact>,
    /// The notice ID of each of `interface_changes`, in the same order. A
    /// hook reports the ones its rendered text showed (`InterfaceShown`,
    /// issue #214).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interface_notice_ids: Vec<String>,
    /// Exported symbols another worktree of the repository has added or
    /// changed and not committed, that this session's files mention by name
    /// (roadmap C7). Each signature is told once, at most `INFLIGHT_LINES`
    /// within `INFLIGHT_BYTES`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inflight: Vec<InflightNotice>,
    /// Changes owed to this session that a later briefing tells.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_changes: u32,
    /// The source index has not finished a first scan of this session's
    /// workspace or of another worktree of its repository, so `inflight`
    /// may leave out work in flight there (issue #262). Not part of the
    /// signature: it is said beside news, and is not news by itself.
    #[serde(default, skip_serializing_if = "is_false")]
    pub inflight_partial: bool,
    /// Remembered notes about the workspace or about files this session
    /// works on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// Messages addressed to this session, a pending handoff, and messages
    /// to everyone, that it has not yet acknowledged. Oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Message>,
    /// Messages owed to this session beyond those in `messages`.
    #[serde(default, skip_serializing_if = "crate::is_zero_u64")]
    pub more_messages: u64,
    /// The checkout this session works in changed under it since it last
    /// read or edited a file there, other than by its own shell command.
    /// Newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkout_changes: Vec<CheckoutNotice>,
    /// Changes on disk in this checkout that no session reported, with the
    /// Codex sessions that may have run without LangSpan's hooks. Each is
    /// delivered once. Newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncoordinated: Vec<UncoordinatedNotice>,
    /// Results of the automatic check run after this session's writes, not
    /// yet delivered. Each is delivered once. Newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckNotice>,
    /// Ended sessions that left uncommitted work in this checkout, from the
    /// sessions the request named (`Brief::left`). At most
    /// `BRIEF_LEFT_WORK`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_work: Vec<LeftWork>,
    /// What changed recently in the repository, only in a briefing asked
    /// for at session start (roadmap C3). Never part of the signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent: Option<RecentChanges>,
    /// Tasks in this member's running swarm: owned unfinished tasks, plus open
    /// tasks when starting or rejoining (ADR 0063 item 9).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<crate::LedgerTask>,
    /// Swarm tasks left out by the per-briefing cap.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_tasks: u32,
}

pub(crate) fn smallest_id_first(id: &str) -> core::cmp::Reverse<&str> {
    core::cmp::Reverse(id)
}

fn stale_reads(state: &State, me: &Session, now_ms: u64) -> Vec<StaleRead> {
    let read: BTreeMap<&str, u64> = (known_versions(state, &me.session_id).iter())
        .map(|version| (version.path.as_str(), version.at_ms))
        .collect();
    let oldest = read.values().copied().min().unwrap_or(u64::MAX);
    let mut last: BTreeMap<&str, (u64, core::cmp::Reverse<&str>)> = BTreeMap::new();
    for peer in state.activity.values() {
        let here = (state.sessions.get(&peer.session_id))
            .is_some_and(|session| session.workspace_id == me.workspace_id);
        if !here || peer.session_id == me.session_id || peer.generation != state.generation {
            continue;
        }
        for touch in peer.touched.iter().filter(|touch| touch.at_ms >= oldest) {
            if (read.get(touch.path.as_str())).is_some_and(|read_ms| touch.at_ms >= *read_ms) {
                let edit = (touch.at_ms, smallest_id_first(&peer.session_id));
                let held = last.entry(&touch.path).or_insert(edit);
                *held = edit.max(*held);
            }
        }
    }
    let mut stale: Vec<StaleRead> = (last.into_iter())
        .map(|(path, (at_ms, core::cmp::Reverse(peer)))| StaleRead {
            path: path.to_owned(),
            session_id: peer.to_owned(),
            age_ms: now_ms.saturating_sub(at_ms),
        })
        .collect();
    stale.sort_by_key(|stale| stale.age_ms);
    stale
}

struct BriefInputs<'a> {
    inflight: &'a [InflightSymbol],
    inflight_partial: bool,
    mentioned: &'a BTreeSet<String>,
    defer_messages: bool,
    left: &'a [String],
}

struct FullBriefing(Briefing);

impl FullBriefing {
    fn into_full(self) -> Briefing {
        self.0
    }

    fn into_delta(
        mut self,
        told: &BTreeSet<u64>,
        acted: &dyn Fn(&str) -> bool,
        stale_again: &dyn Fn(&StaleRead) -> bool,
        mid_turn: bool,
        once: bool,
    ) -> Briefing {
        keep_changes(&mut self.0, told, acted, stale_again, mid_turn, once);
        self.0
    }
}

/// Select the other sessions whose current work is relevant to `session_id`:
/// same physical workspace or a worktree of the same repository, registered in
/// this generation, not known to have exited, and active within the horizon.
/// Returns the briefing, not yet cut to one delivery (`fit`), and the keys
/// of the in-flight signatures it carries, to be remembered once delivered.
fn brief(
    state: &State,
    session_id: &str,
    max_peers: u32,
    changes_only: bool,
    handoffs: bool,
    now_ms: u64,
    inputs: BriefInputs<'_>,
) -> Result<(FullBriefing, Vec<String>), CoreError> {
    let BriefInputs {
        inflight,
        inflight_partial,
        mentioned,
        defer_messages,
        left,
    } = inputs;
    let me = current_session(state, session_id)?;
    let peers::Peers {
        named: peers,
        omitted,
    } = peers::peers(state, me, max_peers, changes_only, now_ms);
    let stale_reads = stale_reads(state, me, now_ms);
    let concerned = concerned_paths(state, me, now_ms);
    let (notice_ids, interface_changes): (Vec<String>, Vec<InterfaceImpact>) =
        interface_impacts(state, me, &concerned, &[], now_ms)
            .filter(|(id, _)| {
                !told_notices(state, session_id)
                    .any(|told| told.notice_id == *id && told.via != NoticeVia::Briefing)
            })
            .unzip();
    let notes = anchors::notes_for(state, me, &concerned, mentioned, now_ms);
    let uncoordinated: Vec<UncoordinatedNotice> = uncoordinated_owed(state, session_id, now_ms)
        .map(|(_, notice)| notice)
        .collect();
    let message_bytes = if uncoordinated.is_empty() {
        MESSAGE_BRIEF_BYTES
    } else {
        MESSAGE_BRIEF_BYTES - (UNCOORDINATED_LINE_LIMIT + 4)
    };
    let mut bytes = 0;
    let owed: Vec<&Message> = (state.messages.owed(me))
        .filter(|message| handoffs || !matches!(message.to, Recipient::NextSession { .. }))
        .filter(|message| takes_handoff(state, me, message))
        .filter(|message| reaches(state, &concerned, message, now_ms))
        .collect();
    let messages: Vec<Message> = (owed.iter().take(BRIEF_MESSAGES))
        .take_while(|message| {
            bytes += message_cost(message);
            bytes <= message_bytes
        })
        .map(|message| Message {
            acknowledged: Vec::new(),
            ..(*message).clone()
        })
        .collect();
    let more_messages = (owed.len() - messages.len()) as u64;
    let mut checkout_ids = Vec::new();
    let changes = state
        .checkouts
        .get(&me.workspace_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let runs = state
        .checkout_runs
        .get(&me.workspace_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let explained_by =
        |change: &CheckoutChange| runs.iter().find(|run| run.explains(change, changes));
    let checkout_changes: Vec<CheckoutNotice> = changes
        .iter()
        .filter(|change| explained_by(change).is_none_or(|run| run.session_id != session_id))
        .filter(|change| {
            change.generation == state.generation
                && now_ms.saturating_sub(change.at_ms) <= BRIEF_HORIZON_MS
                && state
                    .activity
                    .get(session_id)
                    .filter(|activity| activity.generation == state.generation)
                    .is_some_and(|activity| {
                        activity
                            .known
                            .iter()
                            .any(|known| known.at_ms <= change.at_ms)
                            || activity
                                .touched
                                .iter()
                                .any(|touch| touch.at_ms <= change.at_ms)
                    })
        })
        .map(|change| {
            checkout_ids.push(change.change_id.clone());
            let run = explained_by(change);
            CheckoutNotice {
                by_session: run.map(|run| run.session_id.clone()),
                command: run.and_then(|run| run.command.clone()),
                from_branch: change.from_branch.clone(),
                to_branch: change.to_branch.clone(),
                from_head: change.from_head.clone(),
                to_head: change.to_head.clone(),
                files: change.files,
                age_ms: now_ms.saturating_sub(change.at_ms),
            }
        })
        .collect();
    let owed: Vec<(String, InflightNotice)> = inflight
        .iter()
        .filter(|item| {
            item.workspace_id != me.workspace_id
                && related_workspace(state, &me.workspace_id, &item.workspace_id)
                && !inflight_told(state, session_id, item)
        })
        .filter_map(|item| {
            let key = inflight_key(item);
            let mut notice = inflight_notice(state, item)?;
            notice.mentioned_in.retain(|path| concerned.contains(path));
            notice.mentioned_in.truncate(INFLIGHT_MENTIONS);
            (!notice.mentioned_in.is_empty()).then_some((key, notice))
        })
        .collect();
    let (inflight_keys, inflight_notices) = select_inflight(&owed);
    let (tasks, omitted_tasks) = crate::ledger::brief_tasks(state, me, false);
    let mut messages = messages;
    if defer_messages {
        messages.clear();
    }
    let left_work = left_work(state, session_id, left)?;
    Ok((
        FullBriefing(Briefing {
            swarm: crate::swarm::brief(state, me),
            session_id: session_id.into(),
            changed: false,
            omitted_peers: omitted,
            unchanged: 0,
            delta: false,
            peers,
            stale_reads,
            interface_changes,
            interface_notice_ids: notice_ids,
            omitted_changes: u32::try_from(owed.len() - inflight_notices.len()).unwrap_or(u32::MAX),
            inflight: inflight_notices,
            inflight_partial,
            notes,
            messages,
            more_messages,
            checkout_changes,
            uncoordinated,
            left_work,
            checks: state
                .check_notices
                .get(session_id)
                .and_then(|notices| notices.first())
                .cloned()
                .into_iter()
                .collect(),
            recent: None,
            tasks,
            omitted_tasks,
        }),
        inflight_keys,
    ))
}

/// The key of one briefing item: what it says, without ages, so that the
/// same item told again has the same key (issue #222).
pub(crate) fn item_key(parts: &[&str]) -> u64 {
    let mut text = String::new();
    for part in parts {
        text.push_str(part);
        text.push('\u{1f}');
    }
    fingerprint_u64(&text)
}

/// A peer's own line without its files or task (`task_key`): who it is,
/// where, and whether it is still running. A peer in this checkout is on
/// this session's own branch, which the Git observer may learn only after a
/// briefing (as in `brief`'s signature): not part of its key.
fn peer_key(peer: &PeerWork) -> u64 {
    let branch = (!peer.same_workspace)
        .then_some(peer.branch_ref.as_deref())
        .flatten();
    let relation = peer.relation.map(|relation| format!("{relation:?}"));
    item_key(&[
        "peer",
        &peer.session_id,
        &peer.workspace_root,
        branch.unwrap_or(""),
        // Equal to the old key for a peer that is not limited.
        &format!(
            "{}{}",
            if peer.ended { "ended" } else { "" },
            peer.limited
                .as_ref()
                .map_or(String::new(), |limited| format!("limited{}", limited.at_ms))
        ),
        if peer.liveness == Some(LivenessStatus::Unknown) {
            "unknown"
        } else {
            ""
        },
        relation.as_deref().unwrap_or(""),
    ])
}

/// Where a peer works (issue #624): told with any line of it; not an item.
fn place_key(peer: &PeerWork) -> u64 {
    let branch = (peer.branch_ref.as_deref()).filter(|_| !peer.same_workspace);
    let branch = branch.unwrap_or("");
    item_key(&["place", &peer.session_id, &peer.workspace_root, branch])
}

fn peer_item_key(session: &(impl Borrow<str> + ?Sized), kind: &str, path: &str) -> u64 {
    item_key(&["peer", session.borrow(), kind, path])
}

fn peer_path_key(peer: &PeerWork, kind: &str, path: &str) -> u64 {
    peer_item_key(&peer.session_id, kind, path)
}

fn same_task_key(peer: &PeerWork) -> u64 {
    same_task::key(&peer.session_id)
}

fn stale_key(stale: &StaleRead) -> u64 {
    item_key(&["stale", &stale.path, &stale.session_id])
}

fn interface_key(impact: &InterfaceImpact) -> u64 {
    let changes: Vec<String> = impact
        .changes
        .iter()
        .map(|change| {
            format!(
                "{:?}",
                (
                    &change.name,
                    &change.kind,
                    &change.change,
                    &change.before,
                    &change.after,
                    &change.after_name,
                    change.before_count,
                    change.after_count,
                )
            )
        })
        .collect();
    item_key(&[
        "interface",
        &impact.path,
        &changes.join("|"),
        &impact.affected.join(","),
    ])
}

/// A note and its anchor's state: an anchored note whose state changes is
/// news again (roadmap E1).
fn note_key(note: &Note) -> u64 {
    item_key(&[
        "note",
        &note.note_id,
        note.anchor_state.map_or("", AnchorState::as_str),
    ])
}

fn checkout_key(change: &CheckoutNotice) -> u64 {
    item_key(&[
        "checkout",
        change.from_branch.as_deref().unwrap_or(""),
        change.to_branch.as_deref().unwrap_or(""),
        change.from_head.as_deref().unwrap_or(""),
        change.to_head.as_deref().unwrap_or(""),
        change.by_session.as_deref().unwrap_or(""),
        &change.files.to_string(),
    ])
}

/// The kinds of a peer's listed paths, each with its own key.
const PEER_LISTS: [&str; 5] = ["overlap", "target", "editing", "recent", "looking"];

fn peer_paths<'a>(peer: &'a PeerWork, kind: &str) -> Vec<&'a str> {
    match kind {
        "overlap" => peer.overlap.iter().map(String::as_str).collect(),
        "target" => peer.target_overlap.iter().map(String::as_str).collect(),
        "editing" => peer.editing.iter().map(String::as_str).collect(),
        "recent" => peer
            .recent
            .iter()
            .map(|recent| recent.path.as_str())
            .collect(),
        _ => peer
            .looking
            .iter()
            .map(|looked| looked.path.as_str())
            .collect(),
    }
}

/// Every item key of `briefing`, in the order a reader meets them. Messages,
/// withdrawals, check results, in-flight signatures, uncoordinated changes
/// and left work are not keyed: each is delivered once already. A hook
/// names the keys of the items it could not place to `Command::ForgetTold`.
pub fn briefing_keys(briefing: &Briefing) -> Vec<u64> {
    let mut keys = Vec::new();
    if let Some(swarm) = &briefing.swarm {
        keys.extend(swarm.notices.iter().map(|(key, _)| *key));
    }
    keys.extend(briefing.stale_reads.iter().map(stale_key));
    keys.extend(briefing.checkout_changes.iter().map(checkout_key));
    keys.extend(briefing.notes.iter().map(note_key));
    keys.extend(briefing.interface_changes.iter().map(interface_key));
    for peer in &briefing.peers {
        keys.push(peer_key(peer));
        keys.push(place_key(peer));
        keys.extend(same_task::task_key(peer));
        if peer.same_task {
            keys.push(same_task_key(peer));
        }
        for kind in PEER_LISTS {
            keys.extend(
                peer_paths(peer, kind)
                    .into_iter()
                    .map(|path| peer_path_key(peer, kind, path)),
            );
        }
    }
    keys.extend(briefing.tasks.iter().map(crate::ledger::task_key));
    keys
}

/// Keep in `briefing` what `told` does not hold; count the rest. A safety item stays in when
/// `acted` says the session read or edited one of its files since it was
/// last told: a peer's hold on a file this session works on, an interface
/// change to names its files use, a file it read that a peer has since
/// edited. Mid-turn, where a peer is looking is not news by itself
/// (`once`: something delivered once is in the briefing); it waits, untold,
/// for a briefing that has other news.
fn keep_changes(
    briefing: &mut Briefing,
    told: &BTreeSet<u64>,
    acted: &dyn Fn(&str) -> bool,
    stale_again: &dyn Fn(&StaleRead) -> bool,
    mid_turn: bool,
    once: bool,
) {
    let mut shown = BTreeSet::new();
    let mut unchanged = 0_usize;
    let mut keep = |key: u64, safety: bool| {
        let fresh = !told.contains(&key) || safety;
        if fresh {
            shown.insert(key);
        } else {
            unchanged += 1;
        }
        fresh
    };
    briefing
        .stale_reads
        .retain(|stale| keep(stale_key(stale), acted(&stale.path) || stale_again(stale)));
    briefing
        .checkout_changes
        .retain(|change| keep(checkout_key(change), false));
    briefing.notes.retain(|note| keep(note_key(note), false));
    if let Some(swarm) = &mut briefing.swarm {
        swarm.notices.retain(|(key, _)| keep(*key, false));
    }
    // Each notice's ID goes with its change, so the hook's report of what it
    // showed names the right one (issue #269).
    let mut ids = briefing.interface_notice_ids.clone().into_iter();
    let mut kept_ids = Vec::new();
    briefing.interface_changes.retain(|impact| {
        let id = ids.next();
        let fresh = keep(
            interface_key(impact),
            impact.affected.iter().any(|path| acted(path)),
        );
        if fresh {
            kept_ids.extend(id);
        }
        fresh
    });
    briefing.interface_notice_ids = kept_ids;
    let mut presence = Vec::new();
    let mut work_news = false;
    briefing.peers.retain_mut(|peer| {
        let only_presence = presence_only(peer);
        let held: BTreeSet<String> = peer
            .overlap
            .iter()
            .filter(|path| peer.same_workspace && peer.editing.contains(path))
            .cloned()
            .collect();
        peer.place_told = told.contains(&place_key(peer));
        let header = peer_key(peer);
        let header_fresh = keep(header, false);
        let task = same_task::task_key(peer);
        let task_fresh = task.is_some_and(|key| keep(key, false));
        if header_fresh || task_fresh {
            if only_presence {
                presence.extend([Some(header), task].into_iter().flatten());
            } else {
                work_news = true;
            }
        }
        peer.same_task = peer.same_task && keep(same_task_key(peer), false);
        work_news |= peer.same_task;
        let mut any = peer.same_task;
        let id = peer.session_id.clone();
        let mut list = |kind: &str, path: &str| {
            let key = item_key(&["peer", &id, kind, path]);
            let safety =
                matches!(kind, "overlap" | "editing") && held.contains(path) && acted(path);
            let fresh = keep(key, safety);
            if fresh {
                any = true;
                if kind == "looking" {
                    presence.push(key);
                } else {
                    work_news = true;
                }
            }
            fresh
        };
        peer.overlap.retain(|path| list("overlap", path));
        peer.target_overlap.retain(|path| list("target", path));
        peer.editing.retain(|path| list("editing", path));
        peer.recent.retain(|recent| list("recent", &recent.path));
        peer.looking.retain(|looked| list("looking", &looked.path));
        if !task_fresh && !peer.same_task {
            peer.summary = None;
            peer.intent = None;
        }
        header_fresh || task_fresh || any
    });
    briefing
        .tasks
        .retain(|task| keep(crate::ledger::task_key(task), false));
    if briefing.tasks.is_empty() {
        briefing.omitted_tasks = 0;
    }
    let other_news = work_news
        || !briefing.tasks.is_empty()
        || once
        || !briefing.stale_reads.is_empty()
        || !briefing.checkout_changes.is_empty()
        || !briefing.notes.is_empty()
        || !briefing.interface_changes.is_empty()
        || !briefing.inflight.is_empty();
    if mid_turn && !other_news && !presence.is_empty() {
        for key in &presence {
            shown.remove(key);
        }
        briefing.peers.retain_mut(|peer| {
            peer.looking.clear();
            shown.contains(&peer_key(peer))
                || !(peer.overlap.is_empty()
                    && peer.target_overlap.is_empty()
                    && peer.editing.is_empty()
                    && peer.recent.is_empty())
        });
    }
    briefing.unchanged = u32::try_from(unchanged).unwrap_or(u32::MAX);
    briefing.delta = !told.is_empty();
}

fn peer_bytes(peer: &PeerWork) -> usize {
    let texts = [&peer.summary, &peer.intent, &peer.branch_ref];
    let texts = texts.into_iter().flatten().chain([&peer.workspace_root]);
    let paths = (PEER_LISTS.iter()).flat_map(|kind| peer_paths(peer, kind));
    256 + texts.map(|text| recent::json_len(text)).sum::<usize>()
        + paths.map(|path| recent::json_len(path) + 32).sum::<usize>()
}

fn cut<T>(list: &mut Vec<T>, limit: usize) -> u32 {
    let more = list.len().saturating_sub(limit);
    list.truncate(limit);
    more as u32
}

/// Cut `briefing` to one delivery: `BRIEF_PATHS` shared files of each peer,
/// and peers up to `BRIEF_BYTES`. Peers with something `told` does not hold
/// come first, so that a repeated warning keeps none of them waiting. What
/// is cut is counted, was not told, and so comes with the next delivery.
fn fit(briefing: &mut Briefing, told: &BTreeSet<u64>) {
    briefing.peers.sort_by_key(|peer| {
        let new = |kind: &str, paths: &[String]| {
            (paths.iter()).any(|path| !told.contains(&peer_path_key(peer, kind, path)))
        };
        !new("overlap", &peer.overlap) && !new("target", &peer.target_overlap)
    });
    let owed = [
        cut(&mut briefing.stale_reads, BRIEF_PATHS),
        cut(&mut briefing.interface_changes, BRIEF_INTERFACE_NOTICES),
        cut(&mut briefing.checkout_changes, BRIEF_CHECKOUTS),
    ];
    briefing.omitted_changes += owed.iter().sum::<u32>();
    cut(&mut briefing.interface_notice_ids, BRIEF_INTERFACE_NOTICES);
    let found = briefing.peers.len();
    if briefing.peers.iter().map(peer_bytes).sum::<usize>() > BRIEF_BYTES {
        briefing.peers.retain_mut(|peer| {
            let only = presence_only(peer);
            peer.looking.clear();
            !only
        });
    }
    let mut bytes = 0;
    let mut room = 0;
    for peer in &mut briefing.peers {
        let kept = peer.overlap.len().min(BRIEF_PATHS);
        let cut = peer.overlap.split_off(kept);
        let targets = peer.target_overlap.len();
        peer.target_overlap.truncate(BRIEF_PATHS - kept);
        peer.editing.retain(|path| !cut.contains(path));
        peer.recent.retain(|recent| !cut.contains(&recent.path));
        peer.more_shared = (cut.len() + targets - peer.target_overlap.len()) as u32;
        bytes += peer_bytes(peer);
        room += usize::from(bytes <= BRIEF_BYTES);
    }
    briefing.omitted_peers += (found - room) as u32;
    briefing.peers.truncate(room);
}

/// Whether a `changes_only` briefing still has an item to place in context.
fn shown_anything(briefing: &Briefing) -> bool {
    !briefing.peers.is_empty()
        || !briefing.stale_reads.is_empty()
        || !briefing.interface_changes.is_empty()
        || !briefing.inflight.is_empty()
        || !briefing.notes.is_empty()
        || !briefing.checkout_changes.is_empty()
        || !briefing.tasks.is_empty()
}

/// A peer in a briefing only for where it looked.
fn presence_only(peer: &PeerWork) -> bool {
    !peer.looking.is_empty()
        && peer.editing.is_empty()
        && peer.recent.is_empty()
        && peer.overlap.is_empty()
        && peer.target_overlap.is_empty()
        && !peer.same_task
        && peer.summary.is_none()
        && peer.intent.is_none()
}

pub(crate) fn decide_brief(
    state: &State,
    command: &Command,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let (Command::Brief {
        session_id,
        max_peers,
        deliver,
        mid_turn,
        left,
        recent,
        recent_window_ms,
        mcp,
        changes_only,
        ..
    }
    | Command::BriefPrepared {
        session_id,
        max_peers,
        deliver,
        mid_turn,
        left,
        recent,
        recent_window_ms,
        mcp,
        changes_only,
        ..
    }) = command
    else {
        return Err(error("invalid_request", "Expected a briefing command"));
    };
    if !(1..=MAX_BRIEF_PEERS).contains(max_peers) {
        return Err(error(
            "invalid_limit",
            "A briefing names between 1 and 16 peers",
        ));
    }
    if *recent && *mid_turn {
        return Err(error(
            "invalid_request",
            "What changed recently is told at a session's start, never mid-turn; leave out recent",
        ));
    }
    let window = recent::window(*recent_window_ms)?;
    let none = BTreeSet::new();
    let (inflight, inflight_partial, mentioned) = match command {
        Command::BriefPrepared {
            inflight,
            inflight_partial,
            mentioned,
            ..
        } => {
            if inflight.len() > INFLIGHT_CANDIDATES {
                return Err(error(
                    "invalid_limit",
                    "A briefing is offered at most 32 in-flight symbols",
                ));
            }
            (inflight.as_slice(), *inflight_partial, mentioned)
        }
        _ => (&[][..], false, &none),
    };
    let defer_messages = matches!(
        command,
        Command::BriefPrepared {
            defer_messages: true,
            ..
        }
    );
    let (mut full, inflight_keys) = brief(
        state,
        session_id,
        *max_peers,
        *changes_only,
        !*mid_turn,
        now_ms,
        BriefInputs {
            inflight,
            inflight_partial,
            mentioned,
            defer_messages,
            left,
        },
    )?;
    if *recent {
        delivery::fill_start(state, &mut full.0, window, now_ms)?;
    }
    let once = delivery::has_pending_items(&full.0);
    let activity = state
        .activity
        .get(session_id)
        .filter(|activity| activity.generation == state.generation);
    let told: BTreeSet<u64> = activity
        .map(|activity| activity.told.iter().copied().collect())
        .unwrap_or_default();
    let keys: BTreeSet<u64> =
        same_task::keep_told(state, now_ms, session_id, &told, briefing_keys(&full.0))
            .into_iter()
            .collect();
    let news;
    let mut briefing = if *changes_only {
        let since = activity.map_or(0, |activity| activity.told_at_ms);
        // The session read or edited `path` after it was last told:
        // a safety item about the file is news again. A read in the
        // same millisecond as that briefing counts as told with it:
        // the clock cannot order the two, and usually the read is
        // the hook run that carried the briefing.
        let acted = |path: &str| {
            activity.is_some_and(|activity| {
                activity
                    .touched
                    .iter()
                    .any(|touch| touch.path == path && touch.at_ms > since)
                    || activity
                        .known
                        .iter()
                        .any(|known| known.path == path && known.at_ms > since)
            })
        };
        // That read may still have come after the briefing, from a
        // concurrent hook: a peer's edit after that millisecond makes
        // the file stale again (issue #259).
        let stale_again = |stale: &StaleRead| {
            now_ms.saturating_sub(stale.age_ms) > since
                && activity.is_some_and(|activity| {
                    activity
                        .known
                        .iter()
                        .any(|known| known.path == stale.path && known.at_ms >= since)
                })
        };
        let mut briefing = full.into_delta(&told, &acted, &stale_again, *mid_turn, once);
        fit(&mut briefing, &told);
        news = once || shown_anything(&briefing);
        briefing.changed = news;
        briefing
    } else {
        let mut briefing = full.into_full();
        fit(&mut briefing, &BTreeSet::new());
        news = !briefing.inflight.is_empty()
            || briefing_keys(&briefing)
                .iter()
                .any(|key| !told.contains(key));
        briefing.changed = news || once || (*recent && !briefing.tasks.is_empty());
        briefing
    };
    let mut events = Vec::new();
    if *deliver {
        let gone: Vec<u64> = (told.iter().copied())
            .filter(|key| !keys.contains(key))
            .take(MAX_TOLD)
            .collect();
        if !gone.is_empty() {
            events.push(Event::ToldForgotten {
                session_id: session_id.clone(),
                keys: gone,
            });
        }
        let confirm = matches!(
            command,
            Command::Brief { confirm: true, .. } | Command::BriefPrepared { confirm: true, .. }
        );
        if news {
            let new = (briefing_keys(&briefing).into_iter())
                .filter(|key| !confirm && !told.contains(key))
                .take(MAX_TOLD);
            events.push(Event::BriefingDelivered {
                session_id: session_id.clone(),
                signature: None,
                told: new.collect(),
                told_at_ms: Some(now_ms),
                paths: Vec::new(),
            });
        }
        delivery::record_items(&mut events, &briefing, command, now_ms, state.generation);
        let session = SessionId::from(session_id.as_str());
        if matches!(
            command,
            Command::BriefPrepared {
                confirm_inflight: true,
                confirm_messages: true,
                ..
            }
        ) {
            for (notice, key) in briefing.inflight.iter_mut().zip(inflight_keys) {
                notice.output_key = Some(key);
            }
        } else {
            events.extend(in_flight_delivered(state, &session, inflight_keys));
        }
        let newly_told: Vec<String> = briefing
            .interface_notice_ids
            .iter()
            .filter(|id| !told_notices(state, session_id).any(|told| told.notice_id == **id))
            .cloned()
            .collect();
        if *mcp && !newly_told.is_empty() {
            events.push(Event::InterfaceNoticesTold {
                session_id: session_id.clone(),
                notice_ids: newly_told,
                via: NoticeVia::Briefing,
            });
        }
        events.extend(
            uncoordinated_owed(state, session_id, now_ms).map(|(change, _)| {
                Event::UncoordinatedDelivered {
                    workspace_id: change.workspace_id.clone(),
                    change_id: change.change_id.clone(),
                    session_id: session_id.clone(),
                }
            }),
        );
    }
    Ok(Decision {
        events,
        outcome: Outcome::Briefing { briefing },
    })
}
