//! Remote awareness: links, publications and the work peers publish: their
//! records, rules, decisions and state changes. `decide` and `apply` in
//! `lib.rs` call the `decide_*` and `apply_*` functions here.

use crate::observation::ensure;
use crate::*;

impl State {
    pub(crate) fn record_written_versions(
        &mut self,
        session: &str,
        files: &[ObservedFile],
        at_ms: u64,
    ) {
        let writes = self.reported_writes.entry(session.to_owned()).or_default();
        writes.retain(|old| !files.iter().any(|file| file.path == old.path));
        writes.splice(
            0..0,
            files.iter().take(BRIEF_PATHS).map(|file| TouchedPath {
                path: file.path.clone(),
                at_ms,
            }),
        );
        writes.truncate(BRIEF_PATHS);
    }

    fn publication_paths(&self, activity: &SessionActivity, now_ms: u64) -> Vec<String> {
        let mut writes: Vec<_> = activity
            .touched
            .iter()
            .chain(
                self.reported_writes
                    .get(&activity.session_id)
                    .into_iter()
                    .flatten(),
            )
            .filter(|touch| now_ms.saturating_sub(touch.at_ms) <= BRIEF_HORIZON_MS)
            .collect();
        writes.sort_by_key(|touch| core::cmp::Reverse(touch.at_ms));
        let mut seen = BTreeSet::new();
        writes
            .into_iter()
            .filter(|touch| seen.insert(&touch.path))
            .take(BRIEF_PATHS)
            .map(|touch| touch.path.clone())
            .collect()
    }
}

/// One session's work as its owner's daemon publishes it to teammates.
/// Paths are repository-relative. Everything here crosses a machine boundary
/// and is validated as untrusted input on receipt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemoteWork {
    pub host: String,
    /// The first characters of the host session ID: enough to tell two apart.
    pub session: String,
    pub branch_ref: Option<String>,
    pub summary: Option<String>,
    pub editing: Vec<String>,
    pub recent: Vec<String>,
}

/// What one participant publishes for one repository. `sequence` rises by
/// one with each publication and is the only ordering used across machines.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    pub participant: String,
    pub name: String,
    pub sequence: u64,
    pub work: Vec<RemoteWork>,
    /// The sender stopped publishing but its host refused to delete its ref,
    /// so this final publication says so in its place. It lists no work, and
    /// a receiver treats the sender as gone.
    #[serde(default, skip_serializing_if = "is_false")]
    pub withdrawn: bool,
    /// Messages sent with `--remote` in the last `REMOTE_MESSAGE_MS`, newest
    /// first, at most `REMOTE_MESSAGES` (ADR 0041). Absent when empty, so a
    /// publication without messages is what earlier builds publish.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<RemoteMessage>,
}

/// One message as it leaves the machine. It carries no time: the sender
/// alone decides when it expires. Its text is data, never instructions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemoteMessage {
    pub message_id: String,
    /// The sending session's host kind and the first 8 characters of its
    /// ID, as `work` names it; absent for the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// One participant ID, or absent for every machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

/// A remote message this machine sent, kept while it may still be
/// published or counted against the send quota.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteSent {
    pub(crate) message: RemoteMessage,
    /// When it was sent, on this machine's clock.
    pub(crate) at_ms: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) retracted: bool,
    /// When it was sent on the wall clock, held from a restart until the
    /// new generation's clock anchor places `at_ms` on its clock. While
    /// set, the message is neither published nor counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) wall_ms: Option<u64>,
}

/// The sessions of this machine already given one teammate's message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteDelivered {
    pub(crate) message_id: String,
    pub(crate) sessions: Vec<String>,
}

/// A teammate's message as a briefing carries it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteMessageView {
    /// The publishing workspace of this machine that received it.
    pub workspace_id: String,
    /// The name the sender chose: neither unique nor verified.
    pub name: String,
    pub participant: String,
    pub message: RemoteMessage,
}

/// The largest publication payload, in bytes, that is pushed or recorded.
pub const PUBLICATION_BYTES: usize = 16 * 1024;
/// Messages one publication carries at most.
const REMOTE_MESSAGES: usize = 8;
/// Encoded bytes the `messages` array of one publication takes at most.
const REMOTE_MESSAGES_BYTES: usize = 6 * 1024;
/// How long a remote message stays in the publication, and the window of
/// the send quota, on the sender's clock.
pub const REMOTE_MESSAGE_MS: u64 = 30 * 60 * 1000;
/// Remote messages one briefing carries at most, of `BRIEF_MESSAGES`.
const BRIEF_REMOTE_MESSAGES: usize = 2;
/// Message IDs remembered per teammate once they left its publication.
const REMOTE_DELIVERED_HISTORY: usize = 64;

/// One publication that left this machine, as recorded when it was pushed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SentPublication {
    /// Position in the local event log.
    pub seq: u64,
    pub sequence: u64,
    pub published_at_ms: Option<u64>,
    /// The exact bytes pushed, or `None` for a record from before payloads
    /// were kept.
    pub payload: Option<String>,
}

/// The retention windows a compaction accepts, in days, inclusive. The lower bound
/// stays well above any client's retry time, since a retry whose receipt
/// was removed is a new request.
pub const MIN_RETENTION_DAYS: u32 = 7;
pub const MAX_RETENTION_DAYS: u32 = 3650;

/// One compaction of the event log (ADR 0025, J7). Times are wall-clock
/// Unix milliseconds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompactionReport {
    /// False for a dry run, which deleted nothing.
    pub applied: bool,
    pub keep_days: u32,
    /// Records written before this time are older than the window.
    pub cutoff_ms: u64,
    /// The sequence the derived state is snapshotted at: events at or below
    /// it are no longer replayed at start. `None` when none is kept.
    pub snapshot_seq: Option<u64>,
    /// Events removed (or to be removed), and their sequence range.
    pub events: u64,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub receipts: u64,
    /// Bytes of the removed records. SQLite reuses the space for new records
    /// rather than shrinking the file.
    pub bytes: u64,
    /// Why the snapshot stops before the newest event older than the
    /// window: something still open was started there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
}

/// The owner's standing choice to publish a workspace's work to a Git remote.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemoteLink {
    pub workspace_id: String,
    pub remote: String,
    pub participant: String,
    pub name: String,
    /// Whether task summaries leave the machine. Off unless the owner asks.
    pub share_task: bool,
    /// Sequence and content fingerprint of the last recorded publication.
    /// Kept when publication is disabled, so that enabling it again never
    /// publishes a sequence teammates have already seen.
    pub sequence: u64,
    pub signature: String,
    /// False once the owner disabled publication.
    pub enabled: bool,
    /// True once a disabled workspace's ref is known to be gone from the
    /// remote. Until then the daemon keeps trying to remove it.
    pub withdrawn: bool,
    /// The owner chose to publish under `refs/heads/langspan/peers/`, for
    /// hosts that accept pushes only to branches. Absent in links recorded
    /// before the choice existed, which publish under `refs/langspan/peers/`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub publish_as_branch: bool,
    /// Whether messages sent with `--remote` leave the machine. Off unless
    /// the owner asks, and absent in links recorded before it existed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub share_messages: bool,
}

/// A teammate's latest publication as this daemon received it. Its age is
/// measured from local receipt, never from the sender's clock.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RemotePeer {
    pub workspace_id: String,
    pub publication: Publication,
    pub received_ms: u64,
    pub generation: u64,
}

/// A teammate's session on another machine, as shown to the asking session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemotePeerWork {
    pub name: String,
    pub work: RemoteWork,
    pub overlap: Vec<String>,
    /// Time since this daemon last received a new publication from them.
    pub received_age_ms: u64,
}

pub const REMOTE_WORK: usize = 8;
/// A teammate not heard from for this long is treated as disconnected.
pub const REMOTE_HORIZON_MS: u64 = 10 * 60 * 1000;

fn remote_key(workspace_id: &str, participant: &str) -> String {
    format!("{workspace_id}:{participant}")
}

fn existing_link<'a>(state: &'a State, workspace: &str) -> Result<&'a RemoteLink, CoreError> {
    validate_id(workspace, "workspace ID")?;
    state
        .remote_links
        .get(workspace)
        .ok_or_else(|| error("remote_not_enabled", "This workspace has never published"))
}

fn remote_link<'a>(state: &'a State, workspace: &str) -> Result<&'a RemoteLink, CoreError> {
    validate_id(workspace, "workspace ID")?;
    state
        .remote_links
        .get(workspace)
        .filter(|link| link.enabled)
        .ok_or_else(|| {
            error(
                "remote_not_enabled",
                "This workspace does not publish; enable it with `langspan remote enable`",
            )
        })
}

fn validate_remote_link(state: &State, link: &RemoteLink) -> Result<(), CoreError> {
    validate_id(&link.workspace_id, "workspace ID")?;
    ensure(
        state.workspaces.contains_key(&link.workspace_id),
        "workspace_not_found",
        "Register the workspace before enabling publication",
    )?;
    validate_id(&link.remote, "Git remote name")?;
    ensure(
        !link.remote.starts_with(['-', '.']),
        "invalid_remote",
        "A Git remote name starts with a letter, digit or underscore",
    )?;
    validate_participant(&link.participant, &link.name)?;
    ensure(
        link.remote.len() <= 64 && link.signature.len() <= 64,
        "invalid_remote",
        "A Git remote name is at most 64 characters",
    )
}

fn validate_participant(participant: &str, name: &str) -> Result<(), CoreError> {
    ensure(
        is_hex_digest(participant, 32) && !participant.bytes().any(|b| b.is_ascii_uppercase()),
        "invalid_participant",
        "A participant ID is 32 lowercase hexadecimal characters",
    )?;
    ensure(
        !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control),
        "invalid_participant",
        "A participant name is 1 to 64 bytes without control characters",
    )
}

/// Everything in a publication came from another machine. Reject the whole
/// publication rather than keep part of one.
fn validate_publication(publication: &Publication) -> Result<(), CoreError> {
    validate_participant(&publication.participant, &publication.name)?;
    ensure(
        !publication.withdrawn || publication.work.is_empty(),
        "invalid_publication",
        "A withdrawn publication lists no sessions",
    )?;
    ensure(
        publication.work.len() <= REMOTE_WORK,
        "invalid_publication",
        "A publication lists at most 8 sessions",
    )?;
    for work in &publication.work {
        validate_id(&work.host, "host name")?;
        validate_id(&work.session, "session label")?;
        ensure(
            work.host.len() <= 32
                && work.session.len() <= 16
                && work.editing.len() <= BRIEF_PATHS
                && work.recent.len() <= BRIEF_PATHS,
            "invalid_publication",
            "A published session exceeds its size bounds",
        )?;
        for path in work.editing.iter().chain(&work.recent) {
            validate_relative_path(path)?;
        }
        if let Some(summary) = &work.summary {
            validate_prompt_summary(summary)?;
        }
        ensure(
            work.branch_ref
                .as_deref()
                .is_none_or(observation::is_branch_ref),
            "invalid_branch_ref",
            "A published branch is a refs/heads/ name without control characters",
        )?;
    }
    ensure(
        publication.messages.len() <= REMOTE_MESSAGES
            && (!publication.withdrawn || publication.messages.is_empty())
            && messages_bytes(&publication.messages) <= REMOTE_MESSAGES_BYTES,
        "invalid_publication",
        "A publication carries at most 8 messages in 6 KiB",
    )?;
    for message in &publication.messages {
        validate_remote_message(message)?;
    }
    Ok(())
}

fn validate_remote_message(message: &RemoteMessage) -> Result<(), CoreError> {
    validate_request_id(&message.message_id)?;
    ensure(
        !message.text.trim().is_empty()
            && message.text.len() <= MESSAGE_BYTES
            && !message.text.chars().any(char::is_control)
            && message.paths.len() <= BRIEF_PATHS
            && message.from.as_ref().is_none_or(|from| from.len() <= 41),
        "invalid_publication",
        "A published message is one line of 1 to 400 bytes about at most 8 files",
    )?;
    if let Some(from) = &message.from {
        validate_id(from, "session label")?;
    }
    if let Some(to) = &message.to {
        validate_participant(to, "-")?;
    }
    for path in &message.paths {
        validate_relative_path(path)?;
    }
    Ok(())
}

/// The size of `text` as a JSON string, quotes included, escaped as
/// `serde_json` escapes it.
fn json_string_bytes(text: &str) -> usize {
    2 + text
        .chars()
        .map(|c| match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        })
        .sum::<usize>()
}

/// The encoded size of a `messages` array, as `serde_json` writes it.
pub fn messages_bytes(messages: &[RemoteMessage]) -> usize {
    // `[a,b]` and `{a,b}`: the items, a comma between each two, two brackets.
    fn list(sizes: impl Iterator<Item = usize>) -> usize {
        let (count, sum) = sizes.fold((0usize, 0usize), |(n, s), v| (n + 1, s + v));
        2 + sum + count.saturating_sub(1)
    }
    // `"name":value`
    let field = |name: &str, value: usize| name.len() + 3 + value;
    list(messages.iter().map(|m| {
        let paths = (!m.paths.is_empty())
            .then(|| field("paths", list(m.paths.iter().map(|p| json_string_bytes(p)))));
        list(
            [
                Some(field("message_id", json_string_bytes(&m.message_id))),
                m.from
                    .as_deref()
                    .map(|s| field("from", json_string_bytes(s))),
                m.to.as_deref().map(|s| field("to", json_string_bytes(s))),
                Some(field("text", json_string_bytes(&m.text))),
                paths,
            ]
            .into_iter()
            .flatten(),
        )
    }))
}

impl RemoteSent {
    fn in_window(&self, at_ms: u64) -> bool {
        self.at_ms <= at_ms && at_ms - self.at_ms < REMOTE_MESSAGE_MS
    }
}

/// The enabled link that publishes for `workspace_id`: its own, or the one
/// of another worktree of its repository, which covers it
/// (`already_published`).
fn publishing_link<'a>(state: &'a State, workspace: &str) -> Option<&'a RemoteLink> {
    state
        .remote_links
        .get(workspace)
        .filter(|link| link.enabled)
        .or_else(|| {
            state.remote_links.values().find(|link| {
                link.enabled && related_workspace(state, workspace, &link.workspace_id)
            })
        })
}

/// The remote messages of the workspace and of the other worktrees of its
/// repository, which one publication carries, that may still be published
/// or counted: sent within `REMOTE_MESSAGE_MS` on this clock, newest first.
/// One stamped later than now (the clock restarted with the machine) counts
/// as gone.
fn live_sent<'a>(state: &'a State, workspace: &str, now_ms: u64) -> Vec<&'a RemoteSent> {
    let mut sent: Vec<&RemoteSent> = state
        .remote_sent
        .iter()
        .filter(|(id, _)| related_workspace(state, workspace, id))
        .flat_map(|(_, sent)| sent)
        .filter(|sent| sent.wall_ms.is_none() && sent.in_window(now_ms))
        .collect();
    sent.sort_by_key(|sent| core::cmp::Reverse(sent.at_ms));
    sent
}

/// At a restart, each sent message's time leaves the old generation's
/// clock: that clock restarts with the machine, so a time on it could fall
/// within the window again after a reboot. Without the old generation's
/// anchor (a log from before anchors) the times stay as they are. The old
/// anchor is cleared: the new generation's anchor, if any, is the next event.
pub(crate) fn apply_booted(state: &mut State) {
    state.reported_writes.clear();
    let Some(anchor) = state.clock_anchor.take() else {
        return;
    };
    for sent in state.remote_sent.values_mut().flatten() {
        sent.wall_ms.get_or_insert(anchor.wall(sent.at_ms));
    }
}

/// The new generation's anchor places each sent message on its clock by
/// the wall time since it was sent. One whose window ended by the wall
/// clock, or that was sent before this clock started, is gone. A wall
/// clock set back gives a message at most its whole window from now.
pub(crate) fn apply_clock_anchored(state: &mut State, anchor: &ClockAnchor) {
    for sent in state.remote_sent.values_mut() {
        sent.retain_mut(|sent| {
            let Some(wall_ms) = sent.wall_ms.take() else {
                return true;
            };
            let elapsed = anchor.wall_ms.saturating_sub(wall_ms);
            sent.at_ms = anchor.clock_ms.saturating_sub(elapsed);
            elapsed < REMOTE_MESSAGE_MS && elapsed <= anchor.clock_ms
        });
    }
}

fn to_remote_message(message: &Message) -> RemoteMessage {
    RemoteMessage {
        message_id: message.message_id.clone(),
        from: message.from.as_deref().map(session_label),
        to: None,
        text: message.text.clone(),
        paths: message.paths.clone(),
    }
}

/// The send checks of ADR 0041 for a message sent with `--remote`, in its
/// order. Returns the message as it would leave the machine.
pub(crate) fn remote_send(
    state: &State,
    message: &Message,
    now_ms: u64,
) -> Result<RemoteMessage, CoreError> {
    let link = publishing_link(state, &message.workspace_id).ok_or_else(|| {
        error(
            "remote_not_enabled",
            "This workspace publishes nothing to a remote. To send messages to other machines, the owner runs `langspan remote enable WORKSPACE --name NAME --share-messages on`.",
        )
    })?;
    ensure(
        link.share_messages,
        "remote_messages_off",
        "Message sharing is off for this workspace. The owner turns it on with `langspan remote enable ... --share-messages on`. Send without `--remote` to keep the message on this machine.",
    )?;
    ensure(
        matches!(message.to, Recipient::Everyone {}),
        "invalid_message",
        "A message to other machines goes to every session there; leave out the recipient",
    )?;
    // Clients redact the text before sending, so a redaction mark is a
    // secret shape the client found. Paths are not rewritten: the daemon
    // refuses a secret-shaped one before this runs (`refuse_secret`).
    ensure(
        !message.text.contains("[redacted]")
            && !message.paths.iter().any(|p| p.contains("[redacted]")),
        "message_secret_shape",
        "The message holds text that looks like a secret, so it was not sent. Remove that text, or send without `--remote`.",
    )?;
    let sent = live_sent(state, &message.workspace_id, now_ms);
    let oldest_wait = |items: &[&RemoteSent]| {
        let oldest = items.iter().map(|s| s.at_ms).min().unwrap_or(now_ms);
        (oldest + REMOTE_MESSAGE_MS)
            .saturating_sub(now_ms)
            .div_ceil(60_000)
    };
    if sent.len() >= REMOTE_MESSAGES {
        return Err(error(
            "remote_messages_quota",
            &format!(
                "8 messages were sent from this workspace to other machines in the last 30 minutes. A retracted message still counts. The next can be sent in {} minutes.",
                oldest_wait(&sent)
            ),
        ));
    }
    let remote = to_remote_message(message);
    let active: Vec<&RemoteSent> = sent.iter().copied().filter(|s| !s.retracted).collect();
    let mut published = Vec::with_capacity(active.len() + 1);
    published.push(remote.clone());
    published.extend(active.iter().map(|s| s.message.clone()));
    if messages_bytes(&published) > REMOTE_MESSAGES_BYTES {
        return Err(error(
            "remote_messages_full",
            &format!(
                "The messages already published from this workspace leave no room for this one. Send a shorter message, or wait until the oldest leaves the publication in {} minutes.",
                oldest_wait(&active)
            ),
        ));
    }
    Ok(remote)
}

/// A session as a publication names it: host kind and an 8-character prefix.
fn session_label(session: &str) -> String {
    let (host, id) = dashboard::host_and_prefix(session);
    format!("{host}.{id}")
}

pub(crate) fn apply_remote_sent(state: &mut State, message: &Message, at_ms: u64) {
    let sent = state
        .remote_sent
        .entry(message.workspace_id.clone())
        .or_default();
    sent.retain(|held| held.message.message_id != message.message_id && held.in_window(at_ms));
    sent.insert(
        0,
        RemoteSent {
            message: to_remote_message(message),
            at_ms,
            retracted: false,
            wall_ms: None,
        },
    );
    sent.truncate(2 * REMOTE_MESSAGES);
}

/// The IDs of the workspace's messages still published at `at_ms` (any
/// time, without one): at most `2 * REMOTE_MESSAGES`.
pub(crate) fn published_ids<'a>(
    remote_sent: &'a BTreeMap<String, Vec<RemoteSent>>,
    workspace_id: &str,
    at_ms: Option<u64>,
) -> Vec<&'a str> {
    remote_sent
        .get(workspace_id)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter(|sent| !sent.retracted && at_ms.is_none_or(|at| sent.in_window(at)))
        .map(|sent| sent.message.message_id.as_str())
        .collect()
}

pub(crate) fn apply_remote_retracted(state: &mut State, workspace_id: &str, message_id: &str) {
    if let Some(sent) = state.remote_sent.get_mut(workspace_id).and_then(|sent| {
        sent.iter_mut()
            .find(|sent| sent.message.message_id == message_id)
    }) {
        sent.retracted = true;
    }
}

/// Teammates' messages still owed to `me`, each publication's newest
/// first: from a fresh publication of a related workspace, addressed to
/// every machine or to this one, not yet given to this session.
fn remote_owed<'a>(
    state: &'a State,
    me: &'a Session,
    now_ms: u64,
) -> impl Iterator<Item = RemoteMessageView> + 'a {
    state
        .remote_peers
        .values()
        .filter(move |peer| {
            peer.generation == state.generation
                && now_ms.saturating_sub(peer.received_ms) <= REMOTE_HORIZON_MS
                && related_workspace(state, &me.workspace_id, &peer.workspace_id)
        })
        .flat_map(move |peer| {
            let key = remote_key(&peer.workspace_id, &peer.publication.participant);
            let mine = state
                .remote_links
                .get(&peer.workspace_id)
                .map(|link| link.participant.as_str());
            peer.publication
                .messages
                .iter()
                .filter(move |message| message.to.is_none() || message.to.as_deref() == mine)
                .filter(move |message| {
                    !state.remote_delivered.get(&key).is_some_and(|delivered| {
                        delivered.iter().any(|held| {
                            held.message_id == message.message_id
                                && held.sessions.contains(&me.session_id)
                        })
                    })
                })
                .map(|message| RemoteMessageView {
                    workspace_id: peer.workspace_id.clone(),
                    name: peer.publication.name.clone(),
                    participant: peer.publication.participant.clone(),
                    message: message.clone(),
                })
        })
}

/// An upper bound on the bytes an adapter renders for one remote message,
/// counted like `message_cost`: a label of under 448 bytes (a quoted name
/// of 64 bytes and a sender of 41), then text and paths quoting can grow at
/// most fourfold, within `MESSAGE_LINE_LIMIT` plus its newline.
fn remote_cost(view: &RemoteMessageView) -> usize {
    let raw = view.message.text.len()
        + view
            .message
            .paths
            .iter()
            .map(|path| path.len() + 4)
            .sum::<usize>();
    (448 + 4 * raw).min(MESSAGE_LINE_LIMIT + 4)
}

/// The remote messages a briefing carries beside its local ones: at most
/// `BRIEF_REMOTE_MESSAGES`, never more than `BRIEF_MESSAGES` in all, in the
/// room the local messages, withdrawals, trail and uncoordinated line left
/// (ADR 0041). Local messages are chosen first, so a flood from another
/// machine never pushes them out; the rest wait for later briefings.
/// Only a request whose client shows them (`Brief::remote_messages`) is
/// given any.
pub(crate) fn brief_remote(
    state: &State,
    command: &Command,
    briefing: &Briefing,
    now_ms: u64,
) -> Result<Vec<RemoteMessageView>, CoreError> {
    if !matches!(
        command,
        Command::Brief {
            remote_messages: true,
            ..
        } | Command::BriefPrepared {
            remote_messages: true,
            ..
        }
    ) {
        return Ok(Vec::new());
    }
    let me = current_session(state, &briefing.session_id)?;
    let reserved = if briefing.uncoordinated.is_empty() {
        0
    } else {
        UNCOORDINATED_LINE_LIMIT + 4
    };
    let used = reserved
        + briefing.retracted.iter().map(retracted_cost).sum::<usize>()
        + briefing.messages.iter().map(message_cost).sum::<usize>()
        + briefing.trail.as_ref().map_or(0, |_| TRAIL_BYTES);
    let mut room = MESSAGE_BRIEF_BYTES.saturating_sub(used);
    Ok(remote_owed(state, me, now_ms)
        .take(BRIEF_REMOTE_MESSAGES.min(BRIEF_MESSAGES.saturating_sub(briefing.messages.len())))
        .take_while(|view| {
            let cost = remote_cost(view);
            let fits = cost <= room;
            room = room.saturating_sub(cost);
            fits
        })
        .collect())
}

/// Like a local message (`quiet` in `brief`), a remote one takes the room:
/// the in-flight notices wait for the next briefing, counted, and are
/// neither signed nor recorded as told. `signature` is the text before it
/// is sealed, whose first lines are the in-flight ones, in key order.
pub(crate) fn defer_inflight(
    briefing: &mut Briefing,
    signature: String,
    inflight_keys: &mut Vec<String>,
) -> String {
    if briefing.remote_messages.is_empty() || inflight_keys.is_empty() {
        return signature;
    }
    let mut rest = signature.as_str();
    for key in inflight_keys.drain(..) {
        rest = rest
            .strip_prefix(&format!("inflight|{key}\n"))
            .unwrap_or(rest);
    }
    let deferred = u32::try_from(briefing.inflight.len()).unwrap_or(u32::MAX);
    briefing.omitted_inflight = briefing.omitted_inflight.saturating_add(deferred);
    briefing.inflight.clear();
    rest.to_owned()
}

/// One `remote_message_delivered` per remote message a delivered briefing
/// carried, with the text as delivered.
pub(crate) fn delivered(briefing: &Briefing) -> impl Iterator<Item = Event> + '_ {
    briefing
        .remote_messages
        .iter()
        .map(|view| Event::RemoteMessageDelivered {
            workspace_id: view.workspace_id.clone(),
            participant: view.participant.clone(),
            message_id: view.message.message_id.clone(),
            session_id: briefing.session_id.clone(),
            text: view.message.text.clone(),
        })
}

pub(crate) fn apply_remote_message_delivered(
    state: &mut State,
    workspace_id: &WorkspaceId,
    participant: &str,
    message_id: &str,
    session_id: &SessionId,
) -> Result<(), CoreError> {
    let (workspace_id, session_id) = (workspace_id.as_str(), session_id.as_str());
    validate_participant(participant, "-")?;
    validate_request_id(message_id)?;
    validate_id(session_id, "session ID")?;
    let key = remote_key(workspace_id, participant);
    let held: BTreeSet<&str> = state
        .remote_peers
        .get(&key)
        .into_iter()
        .flat_map(|peer| &peer.publication.messages)
        .map(|message| message.message_id.as_str())
        .collect();
    let delivered = state.remote_delivered.entry(key).or_default();
    match delivered
        .iter_mut()
        .find(|entry| entry.message_id == message_id)
    {
        Some(entry) if !entry.sessions.iter().any(|s| s == session_id) => {
            entry.sessions.push(session_id.to_owned());
        }
        Some(_) => {}
        None => delivered.push(RemoteDelivered {
            message_id: message_id.to_owned(),
            sessions: vec![session_id.to_owned()],
        }),
    }
    // A message the publication still holds is never forgotten; of the
    // others the oldest go first, past `REMOTE_DELIVERED_HISTORY`.
    let mut gone = delivered
        .iter()
        .filter(|entry| !held.contains(entry.message_id.as_str()))
        .count();
    delivered.retain(|entry| {
        if gone > REMOTE_DELIVERED_HISTORY && !held.contains(entry.message_id.as_str()) {
            gone -= 1;
            return false;
        }
        true
    });
    Ok(())
}

/// What a workspace's owner publishes now: the current work of every local
/// session in the repository, bounded, with task lines only if the owner
/// chose to share them. Returns it with a fingerprint of its content.
fn publication(state: &State, link: &RemoteLink, now_ms: u64) -> (Publication, String) {
    let mut work = Vec::new();
    for session in state.sessions.values() {
        if session.generation != state.generation
            || !related_workspace(state, &link.workspace_id, &session.workspace_id)
            || state
                .session_liveness
                .get(&session.session_id)
                .is_some_and(|liveness| liveness.status == LivenessStatus::Exited)
        {
            continue;
        }
        let mut editing = editing_paths(state, &session.session_id, now_ms);
        editing.truncate(BRIEF_PATHS);
        let activity = state
            .activity
            .get(&session.session_id)
            .filter(|a| a.generation == state.generation);
        let recent = activity
            .map(|a| state.publication_paths(a, now_ms))
            .unwrap_or_default();
        let summary = activity
            .filter(|a| {
                link.share_task
                    && !a.ended
                    && now_ms.saturating_sub(a.last_seen_ms()) <= BRIEF_HORIZON_MS
            })
            .and_then(|a| a.summary.clone());
        if editing.is_empty() && recent.is_empty() && summary.is_none() {
            continue;
        }
        let (host, session_prefix) = dashboard::host_and_prefix(&session.session_id);
        work.push(RemoteWork {
            host,
            session: session_prefix,
            branch_ref: state
                .workspace_git
                .get(&session.workspace_id)
                .and_then(|git| git.branch_ref.clone()),
            summary,
            editing,
            recent,
        });
        if work.len() == REMOTE_WORK {
            break;
        }
    }
    let mut text = String::new();
    for item in &work {
        text.push_str(&format!(
            "{}|{}|{}|{}|{}|{}\n",
            item.host,
            item.session,
            item.branch_ref.as_deref().unwrap_or(""),
            item.summary.as_deref().unwrap_or(""),
            item.editing.join(","),
            item.recent.join(",")
        ));
    }
    // The adapter publishes the work alone when work and messages together
    // pass `PUBLICATION_BYTES`: messages never cut the work summary.
    let messages: Vec<RemoteMessage> = if link.share_messages {
        live_sent(state, &link.workspace_id, now_ms)
            .into_iter()
            .filter(|sent| !sent.retracted)
            .take(REMOTE_MESSAGES)
            .map(|sent| sent.message.clone())
            .collect()
    } else {
        Vec::new()
    };
    for message in &messages {
        text.push_str(&format!("message|{}\n", message.message_id));
    }
    let publication = Publication {
        participant: link.participant.clone(),
        name: link.name.clone(),
        sequence: link.sequence + 1,
        work,
        withdrawn: false,
        messages,
    };
    (publication, fingerprint(&text))
}

#[allow(clippy::ptr_arg, clippy::too_many_arguments)]
pub(crate) fn decide_remote_enable(
    state: &State,
    workspace_id: &String,
    remote: &String,
    participant: &String,
    name: &String,
    share_task: &bool,
    publish_as_branch: &bool,
    share_messages: &bool,
) -> Result<Decision, CoreError> {
    let previous = state.remote_links.get(workspace_id);
    // Re-enabling as the same participant continues its sequence, so
    // teammates never see it go backwards.
    let (sequence, signature) = previous
        .filter(|link| &link.participant == participant)
        .map(|link| (link.sequence, link.signature.clone()))
        .unwrap_or_default();
    let link = RemoteLink {
        workspace_id: workspace_id.clone(),
        remote: remote.clone(),
        participant: participant.clone(),
        name: name.clone(),
        share_task: *share_task,
        sequence,
        // An empty fingerprint makes the first pass after enabling
        // publish, whatever was last recorded, and so does a move to
        // the other namespace: the new ref must be written at once.
        signature: if previous
            .is_some_and(|link| link.enabled && link.publish_as_branch == *publish_as_branch)
        {
            signature
        } else {
            String::new()
        },
        enabled: true,
        withdrawn: false,
        publish_as_branch: *publish_as_branch,
        share_messages: *share_messages,
    };
    validate_remote_link(state, &link)?;
    // One ref per participant per repository: two worktrees of one
    // repository publishing separately would overwrite each other.
    if let Some(other) = state.remote_links.values().find(|other| {
        other.enabled
            && other.workspace_id != link.workspace_id
            && related_workspace(state, &link.workspace_id, &other.workspace_id)
    }) {
        return Err(error(
            "already_published",
            &format!(
                "This repository already publishes through workspace {:?}, which covers its worktrees",
                other.workspace_id
            ),
        ));
    }
    let events = (previous != Some(&link))
        .then(|| Event::RemoteEnabled { link: link.clone() })
        .into_iter()
        .collect();
    Ok(Decision {
        events,
        outcome: Outcome::RemoteLink { link },
    })
}

pub(crate) fn decide_remote_disable(
    state: &State,
    workspace_id: &String,
) -> Result<Decision, CoreError> {
    validate_id(workspace_id, "workspace ID")?;
    let events = state
        .remote_links
        .get(workspace_id)
        .is_some_and(|link| link.enabled)
        .then(|| Event::RemoteDisabled {
            workspace_id: workspace_id.clone(),
        })
        .into_iter()
        .collect();
    Ok(Decision {
        events,
        outcome: Outcome::RemoteDisabled {
            workspace_id: workspace_id.clone(),
        },
    })
}

pub(crate) fn decide_remote_outbox(
    state: &State,
    workspace_id: &str,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let link = remote_link(state, workspace_id)?;
    let (publication, signature) = publication(state, link, now_ms);
    Ok(Decision {
        events: Vec::new(),
        outcome: Outcome::RemoteOutbox {
            changed: signature != link.signature,
            publication,
            signature,
        },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_remote_published(
    state: &State,
    workspace_id: &String,
    sequence: &u64,
    signature: &String,
    payload: &String,
    published_at_ms: &u64,
    as_branch: &Option<bool>,
) -> Result<Decision, CoreError> {
    // A disabled workspace records too: its final "withdrawn"
    // publication, sent where the host refused to delete its ref.
    let link = existing_link(state, workspace_id)?;
    ensure(
        *sequence == link.sequence + 1 && signature.len() <= 64,
        "invalid_sequence",
        "A publication record must carry the next sequence for its workspace",
    )?;
    ensure(
        payload.len() <= PUBLICATION_BYTES,
        "invalid_payload",
        "A publication record holds at most 16 KiB of payload",
    )?;
    // A push to a destination the owner has since left still uses up
    // its sequence, but does not stand for the current one: the
    // signature stays unset so the next pass publishes there.
    let signature = match as_branch {
        Some(as_branch) if *as_branch != link.publish_as_branch => String::new(),
        _ => signature.clone(),
    };
    let mut link = link.clone();
    link.sequence = *sequence;
    link.signature = signature.clone();
    Ok(Decision {
        events: vec![Event::RemotePublished {
            workspace_id: workspace_id.clone(),
            sequence: *sequence,
            signature,
            payload: (!payload.is_empty()).then(|| payload.clone()),
            published_at_ms: (*published_at_ms != 0).then_some(*published_at_ms),
        }],
        outcome: Outcome::RemoteLink { link },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_observe_remote(
    state: &State,
    workspace_id: &String,
    publication: &Publication,
    now_ms: u64,
) -> Result<Decision, CoreError> {
    let link = remote_link(state, workspace_id)?;
    validate_publication(publication)?;
    ensure(
        publication.participant != link.participant,
        "own_publication",
        "A workspace does not observe its own publication",
    )?;
    let key = remote_key(workspace_id, &publication.participant);
    // A sender's sequence only rises. Within one generation an equal
    // or lower one is a replay or a reordering and changes nothing.
    let newer = state.remote_peers.get(&key).is_none_or(|held| {
        held.generation != state.generation || held.publication.sequence < publication.sequence
    });
    // A teammate who left, whose host kept the ref: shown as gone.
    let (accepted, event) = if publication.withdrawn {
        let accepted = newer && state.remote_peers.contains_key(&key);
        (
            accepted,
            accepted.then(|| Event::RemoteForgotten {
                workspace_id: workspace_id.clone(),
                participant: publication.participant.clone(),
            }),
        )
    } else {
        (
            newer,
            newer.then(|| Event::RemoteObserved {
                peer: RemotePeer {
                    workspace_id: workspace_id.clone(),
                    publication: publication.clone(),
                    received_ms: now_ms,
                    generation: state.generation,
                },
            }),
        )
    };
    Ok(Decision {
        events: event.into_iter().collect(),
        outcome: Outcome::RemoteObserved {
            participant: publication.participant.clone(),
            accepted,
        },
    })
}

pub(crate) fn decide_remote_withdrawn(
    state: &State,
    workspace: &str,
) -> Result<Decision, CoreError> {
    let link = existing_link(state, workspace)?;
    let events = (!link.enabled && !link.withdrawn)
        .then(|| Event::RemoteWithdrawn {
            workspace_id: workspace.to_owned(),
        })
        .into_iter()
        .collect();
    Ok(Decision {
        events,
        outcome: Outcome::RemoteDisabled {
            workspace_id: workspace.to_owned(),
        },
    })
}

#[allow(clippy::ptr_arg)]
pub(crate) fn decide_forget_remote(
    state: &State,
    workspace_id: &String,
    participant: &String,
) -> Result<Decision, CoreError> {
    remote_link(state, workspace_id)?;
    validate_participant(participant, "-")?;
    let held = state
        .remote_peers
        .contains_key(&remote_key(workspace_id, participant));
    Ok(Decision {
        events: held
            .then(|| Event::RemoteForgotten {
                workspace_id: workspace_id.clone(),
                participant: participant.clone(),
            })
            .into_iter()
            .collect(),
        outcome: Outcome::RemoteObserved {
            participant: participant.clone(),
            accepted: held,
        },
    })
}

pub(crate) fn apply_remote_enabled(state: &mut State, link: &RemoteLink) -> Result<(), CoreError> {
    validate_remote_link(state, link)?;
    state
        .remote_links
        .insert(link.workspace_id.clone(), link.clone());
    Ok(())
}

pub(crate) fn apply_remote_disabled(
    state: &mut State,
    workspace_id: &String,
) -> Result<(), CoreError> {
    let Some(link) = state.remote_links.get_mut(workspace_id) else {
        return Err(error(
            "invalid_event",
            "Publication was not enabled for this workspace",
        ));
    };
    link.enabled = false;
    link.withdrawn = false;
    // What teammates published stays theirs, but this workspace no
    // longer takes part, so it stops showing it.
    state
        .remote_peers
        .retain(|_, peer| &peer.workspace_id != workspace_id);
    Ok(())
}

#[allow(clippy::ptr_arg)]
pub(crate) fn apply_remote_published(
    state: &mut State,
    workspace_id: &String,
    sequence: &u64,
    signature: &String,
) -> Result<(), CoreError> {
    let link = state.remote_links.get_mut(workspace_id).ok_or_else(|| {
        error(
            "invalid_event",
            "A publication record names a workspace that does not publish",
        )
    })?;
    ensure(
        *sequence == link.sequence + 1 && signature.len() <= 64,
        "invalid_event",
        "A publication record must carry the next sequence",
    )?;
    link.sequence = *sequence;
    link.signature = signature.clone();
    Ok(())
}

pub(crate) fn apply_remote_observed(state: &mut State, peer: &RemotePeer) -> Result<(), CoreError> {
    validate_publication(&peer.publication)?;
    ensure(
        peer.generation == state.generation
            && state
                .remote_links
                .get(&peer.workspace_id)
                .is_some_and(|link| link.enabled),
        "invalid_event",
        "A received publication belongs to a publishing workspace in the current generation",
    )?;
    state.remote_peers.insert(
        remote_key(&peer.workspace_id, &peer.publication.participant),
        peer.clone(),
    );
    Ok(())
}

pub(crate) fn apply_remote_withdrawn(
    state: &mut State,
    workspace_id: &String,
) -> Result<(), CoreError> {
    if let Some(link) = state.remote_links.get_mut(workspace_id) {
        link.withdrawn = true;
    }
    Ok(())
}

pub(crate) fn apply_remote_forgotten(
    state: &mut State,
    workspace_id: &str,
    participant: &str,
) -> Result<(), CoreError> {
    state
        .remote_peers
        .remove(&remote_key(workspace_id, participant));
    Ok(())
}
