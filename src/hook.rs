//! Shared native-hook lifecycle. Vendor adapters only parse host envelopes.
use crate::{
    client,
    protocol::{Request, Response},
    sha256,
};
use langspan_core::{Command, Conflict, ErrorCode, Outcome, ToolResult};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
mod admit;
mod decision_hold;
mod deny;
mod example_offer;
mod git_trouble;
mod held_once;
mod lifecycle;
mod main_moved;
mod message_output;
use crate::hosts::port::OutputConfirmation;
mod observe;
mod prompt;
mod push_route;
mod reads;
mod rename_hold;
mod search_context;
mod shell_hooks;
mod shell_overwrite;
mod tool_call;
mod usage;
mod wip_limit;
mod workspace;
pub use crate::briefing::BRIEFING_LIMIT;
use crate::briefing::preview::fits_whole;
#[cfg(test)]
use crate::briefing::preview::shows_all_inflight;
use crate::briefing::render;
use crate::file_state::{file_content, file_state, version_of};
pub(crate) use crate::hosts::port::REASON_LIMIT;
pub use crate::hosts::port::{Config, Identities, LifecycleKind, Phase, Reply, ShellCall};
use crate::ids::{file_key, valid_host_id};
pub use crate::ids::{user_workspace_id, wire_id, workspace_request_id};
pub use crate::input::read_stdin_until;
pub use crate::text::age;
pub(crate) use crate::text::{SUMMARY_LIMIT, clean, quoted, truncate};
pub(crate) use admit::*;
pub(crate) use deny::*;
pub(crate) use git_trouble::{ShellResult, execute_shell};
pub use lifecycle::*;
use observe::*;
#[cfg(test)]
use prompt::PROMPT_SCAN_BYTES;
use prompt::PromptLines;
pub use prompt::{
    prompt_identifiers, prompt_line, prompt_line_digests, prompt_qualifiers, prompt_summary,
    prompt_target_paths,
};
pub(crate) use push_route::PUSH_ROUTED;
pub use reads::*;
#[cfg(test)]
use render::interface_change_text;
pub use render::{BRIEFING, UNCOORDINATED, compose_context, render_briefing, render_code_briefing};
#[cfg(test)]
use render::{
    CHECK_RESULT, CHECKS_LIMIT, CODE_SHARE, CODE_SKIPPED, COMPARISON_LIMIT, INFLIGHT_PARTIAL,
    MORE_FAILURES, PEER_LINE_LIMIT, PEERS_MINIMUM, PEERS_NOT_SHOWN, definitions_text,
    has_peer_content, inflight_line, render_checks, render_comparison, render_peers_placed,
};
use render::{CONFLICT, STALE_SOURCE, UNREAD_LINES, has_content, unplaced_keys};
use render::{compose_context_placed, reply_context_bytes};
pub(crate) use render::{
    interface_impact_line, render_briefing_placed, session_label, shown_notice_ids,
};
use shell_hooks::shell_looked_at;
pub use shell_hooks::{SHELL_TOOL, shell_operation};
pub use tool_call::*;
pub use workspace::*;

pub fn identities_for(source: &str, host_session: &str, tool_use_id: &str) -> Identities {
    let fields = [source, host_session, tool_use_id];
    Identities {
        session_id: format!("{source}.{host_session}"),
        operation_id: wire_id("op", &fields),
        register: wire_id("register", &fields),
        admit: wire_id("admit", &fields),
        complete: wire_id("complete", &fields),
    }
}

/// A host's prompt or turn ID that LangSpan uses: a valid host ID of at
/// most 64 bytes. It keys a redelivered prompt's requests, and binds a
/// between-step watcher and a stop to their prompt (issue #214).
pub(crate) fn prompt_event_id(id: Option<&str>) -> Option<&str> {
    id.filter(|id| valid_host_id(id) && id.len() <= 64)
}

/// What a write states about each file: its edits, and whole contents.
type Writes<'a> = (&'a [(String, crate::regions::Edit)], &'a [(String, String)]);

pub struct Operation {
    pub source: String,
    pub host_session: String,
    pub tool_use_id: String,
    pub tool: String,
    pub paths: Vec<String>,
    pub input_fingerprint: String,
    /// What the call changes in each file, where the host input says. A
    /// file with no entry is held whole.
    pub edits: Vec<(String, crate::regions::Edit)>,
    pub phase: Phase,
    /// The host accepts context on a completed tool call, so news that
    /// arrived since the last prompt can reach the model mid-turn.
    pub mid_turn_context: bool,
    /// For a host subagent, the LangSpan session ID of the conversation that
    /// started it. `host_session` is then the subagent's own identity.
    pub parent: Option<String>,
    /// The host reports no reads (Codex): a file admitted with no recorded
    /// version is recorded as seen, as it is on disk now, so the session's
    /// later edits of it are compared ([ADR 0027](../docs/adr/0027-turn-and-batch-events.md)).
    pub snapshot_unknown: bool,
    /// For a shell call, the command and the directory it runs in.
    pub shell: Option<ShellCall>,
    /// The whole new content of a file the call creates or deletes outside
    /// `edits` (a Codex `Add File`, or empty for a `Delete File`), for the
    /// break check and the rename hold before the write
    /// ([ADR 0029](../docs/adr/0029-break-alerts-at-write-time.md)).
    pub contents: Vec<(String, String)>,
    /// The host gives the model `additionalContext` from a pre-tool reply
    /// (Claude Code, Codex). The break check runs before the write only
    /// then: an alert the model never reads would still use up its notice.
    pub pre_tool_context: bool,
}

/// What the pre-tool run of a write does about breaks (ADR 0029).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BreakCheck {
    Off,
    /// Check now and tell in the pre-tool reply.
    Now,
}

/// One staged hook-batch connection, owned by a single `Session` or shared
/// across a multi-folder Antigravity lifecycle event. Dropping an unfinished
/// slot discards the staged batch with zero commits.
#[derive(Default)]
struct BatchSlot {
    batch: std::cell::RefCell<Option<client::Batch>>,
    /// An older daemon refused the batch frame, so each call uses its own connection.
    direct: std::cell::Cell<bool>,
    /// A transport failure that broke and aborted the open batch before finish.
    lost: std::cell::RefCell<Option<(&'static str, String)>>,
}

impl BatchSlot {
    fn abandon(&self) {
        if let Some(mut batch) = self.batch.borrow_mut().take() {
            batch.disconnect();
        }
    }

    fn record_lost(&self, cov: &'static str, detail: String) {
        let mut lost = self.lost.borrow_mut();
        if lost.is_none() {
            *lost = Some((cov, detail));
        }
    }

    fn finish(&self, deadline: Instant) -> Result<(), Failure> {
        if let Some((cov, detail)) = self.lost.borrow_mut().take() {
            self.abandon();
            return Err(Failure::Transport(cov, detail));
        }
        let Some(mut batch) = self.batch.borrow_mut().take() else {
            return Ok(());
        };
        let grace = Instant::now() + Duration::from_millis(200);
        let by = if deadline > grace { deadline } else { grace };
        match batch.finish(by) {
            Ok(_) => Ok(()),
            Err(client::ClientError::Refused(message)) => Err(Failure::Rejected(message)),
            Err(error) => Err(Failure::Transport(coverage(&error), error.to_string())),
        }
    }
}

impl Drop for BatchSlot {
    fn drop(&mut self) {
        self.abandon();
    }
}

enum BatchRef<'a> {
    Owned(BatchSlot),
    Shared(&'a BatchSlot),
}

impl BatchRef<'_> {
    fn slot(&self) -> &BatchSlot {
        match self {
            Self::Owned(slot) => slot,
            Self::Shared(slot) => slot,
        }
    }
}

struct Session<'a> {
    config: &'a Config,
    deadline: Instant,
    root: &'a Path,
    source: &'a str,
    parent: Option<&'a str>,
    headless: bool,
    /// A call did not reach the daemon, or its answer did not arrive in
    /// time: what this run reported may not be recorded.
    unreachable: std::cell::Cell<bool>,
    /// A call of this run was answered: the daemon has noted the session's
    /// hook run from it (roadmap J12).
    reached: std::cell::Cell<bool>,
    /// The hook's staged batch connection.
    batch: BatchRef<'a>,
}

enum Failure {
    Transport(&'static str, String),
    Rejected(String),
}

impl<'a> Session<'a> {
    fn new(
        config: &'a Config,
        deadline: Instant,
        source: &'a str,
        parent: Option<&'a str>,
    ) -> Self {
        Self::with_batch(
            config,
            deadline,
            source,
            parent,
            BatchRef::Owned(BatchSlot::default()),
        )
    }

    fn with_slot(
        config: &'a Config,
        deadline: Instant,
        source: &'a str,
        parent: Option<&'a str>,
        slot: &'a BatchSlot,
    ) -> Self {
        Self::with_batch(config, deadline, source, parent, BatchRef::Shared(slot))
    }

    fn with_batch(
        config: &'a Config,
        deadline: Instant,
        source: &'a str,
        parent: Option<&'a str>,
        batch: BatchRef<'a>,
    ) -> Self {
        Self {
            config,
            deadline,
            root: &config.root,
            source,
            parent,
            headless: headless_host(source),
            unreachable: Default::default(),
            reached: Default::default(),
            batch,
        }
    }

    fn call(&self, request_id: String, command: Command) -> Result<Response, Failure> {
        self.call_by(request_id, command, self.deadline)
    }

    /// `call`, answered `by` then: a step before the admission leaves it time.
    fn call_by(&self, id: String, command: Command, by: Instant) -> Result<Response, Failure> {
        let slot = self.batch.slot();
        if slot.direct.get() {
            return self.exchange(id, command, by);
        }
        let response = match self.batch_call(id.clone(), command.clone(), by) {
            Ok(response) => response,
            Err(error) => {
                let cov = coverage(&error);
                let detail = error.to_string();
                self.unreachable.set(true);
                slot.abandon();
                slot.record_lost(cov, detail.clone());
                return Err(Failure::Transport(cov, detail));
            }
        };
        let old_daemon = response.request_id.is_empty()
            && matches!(
                &response.outcome,
                Outcome::Error { code, .. } if code == ErrorCode::InvalidRequest.as_str()
            )
            && !self.reached.get();
        if old_daemon {
            slot.abandon();
            slot.direct.set(true);
            return self.exchange(id, command, by);
        }
        self.classify(response)
    }

    fn exchange(&self, id: String, command: Command, by: Instant) -> Result<Response, Failure> {
        let request = Request::new(id, command);
        let response =
            client::call_until(&self.config.state_dir, &request, by).map_err(|error| {
                self.unreachable.set(true);
                Failure::Transport(coverage(&error), error.to_string())
            })?;
        self.classify(response)
    }

    fn classify(&self, response: Response) -> Result<Response, Failure> {
        match &response.outcome {
            Outcome::Error { code, message }
                if code == ErrorCode::CoordinationUnavailable.as_str() =>
            {
                self.unreachable.set(true);
                Err(Failure::Transport("unavailable", message.clone()))
            }
            Outcome::Error { code, message } => {
                Err(Failure::Rejected(format!("{code}: {message}")))
            }
            _ => {
                self.reached.set(true);
                Ok(response)
            }
        }
    }

    fn batch_call(
        &self,
        id: String,
        command: Command,
        by: Instant,
    ) -> Result<Response, client::ClientError> {
        let mut slot = self.batch.slot().batch.borrow_mut();
        if slot.is_none() {
            let open_by = if self.deadline > by {
                self.deadline
            } else {
                by
            };
            *slot = Some(client::Batch::open(&self.config.state_dir, open_by)?);
        }
        let Some(batch) = slot.as_mut() else {
            return Err(client::ClientError::Unavailable(
                "the hook batch is closed".into(),
            ));
        };
        batch.call(&Request::new(id, command), by)
    }

    /// Set the batch aside so the holder of a lease can release it. Direct
    /// calls, with no batch open, already leave the actor free.
    fn pause_for_others(&self) -> Result<(), Failure> {
        let slot = self.batch.slot();
        let mut guard = slot.batch.borrow_mut();
        let Some(batch) = guard.as_mut() else {
            return Ok(());
        };
        let grace = Instant::now() + Duration::from_millis(200);
        let by = if self.deadline > grace {
            self.deadline
        } else {
            grace
        };
        batch.pause_for_others(by).map_err(|error| {
            let cov = coverage(&error);
            let detail = error.to_string();
            self.unreachable.set(true);
            slot.record_lost(cov, detail.clone());
            Failure::Transport(cov, detail)
        })
    }

    /// Commit the hook's staged commands before returning the reply.
    /// Any finish failure (including `storage_error`) marks `unreachable` so
    /// spooled and fresh post-hook reports are kept rather than dropped.
    fn finish_batch(&self) -> Result<(), Failure> {
        let result = self.batch.slot().finish(self.deadline);
        if result.is_err() {
            self.unreachable.set(true);
        }
        result
    }

    /// Commit the staged batch and preserve any failure in the returned reply.
    /// If the reply already reports an earlier transport/timeout failure, keep
    /// its coverage and detail intact rather than overwriting it.
    fn finish_with(&self, reply: Reply) -> Reply {
        match self.finish_batch() {
            Ok(()) => reply,
            Err(_) if matches!(reply.coverage, "timeout" | "unavailable") => reply,
            Err(failure) => failure_reply(failure),
        }
    }

    fn attach(&self, ids: &Identities) -> Result<(), Failure> {
        let root = self.root.to_string_lossy().into_owned();
        self.call(
            wire_id(
                "workspace-op",
                &[&self.config.workspace_id, &root, &ids.operation_id],
            ),
            Command::WorkspaceRegister {
                workspace_id: self.config.workspace_id.clone(),
                root,
            },
        )?;
        self.call(
            ids.register.clone(),
            Command::SessionRegister {
                session_id: ids.session_id.clone(),
                workspace_id: self.config.workspace_id.clone(),
                parent: self.parent.map(str::to_owned),
                headless: self.headless,
            },
        )?;
        // A setting other than the default is sent before anything the
        // session looked at, so that nothing is shown while it is off. A
        // failure fails the attachment: what follows is not recorded.
        if !self.default_presence() {
            self.set_presence(ids)?;
        }
        Ok(())
    }

    fn default_presence(&self) -> bool {
        self.config.presence && self.config.presence_window_ms == langspan_core::PRESENCE_WINDOW_MS
    }

    /// This session's presence setting, from its hook's options. The request
    /// ID is the call's own: a setting changed back is recorded again.
    fn set_presence(&self, ids: &Identities) -> Result<(), Failure> {
        self.call(
            wire_id("presence", &[self.source, &ids.operation_id]),
            Command::SetPresence {
                session_id: ids.session_id.clone(),
                shown: self.config.presence,
                window_ms: self.config.presence_window_ms,
            },
        )?;
        Ok(())
    }

    /// Paths a search or a shell command looked at, as presence. Nothing is
    /// sent with presence off.
    fn look(
        &self,
        ids: &Identities,
        kind: langspan_core::PresenceKind,
        paths: Vec<String>,
    ) -> Result<usize, Failure> {
        if !self.config.presence || paths.is_empty() {
            return Ok(0);
        }
        let count = paths.len();
        self.call(
            wire_id("look", &[self.source, &ids.session_id, &ids.operation_id]),
            Command::ObservePresence {
                session_id: ids.session_id.clone(),
                kind,
                paths,
            },
        )?;
        Ok(count)
    }

    fn report_liveness(&self, ids: &Identities) {
        if Instant::now() >= self.deadline {
            return;
        }
        let reported = match crate::process::host_parent(self.source) {
            Some(process) => self.call(
                wire_id("liveness", &[self.source, &ids.operation_id]),
                Command::ObserveSessionLiveness {
                    session_id: ids.session_id.clone(),
                    process,
                    status: langspan_core::LivenessStatus::Alive,
                },
            ),
            // A run that told the daemon nothing else (a shell command that
            // writes no file by its parse, say) is still a sign of work. A
            // session the daemon does not know is not registered for it.
            None if !self.reached.get() => self.call(
                wire_id("seen", &[self.source, &ids.operation_id]),
                Command::SessionSeen {
                    session_id: ids.session_id.clone(),
                },
            ),
            None => return,
        };
        if let Err(failure) = reported {
            // A passive hook can arrive before registration or after the
            // session ends, including when its native host is identifiable.
            if !self.reached.get()
                && let Failure::Rejected(message) = &failure
                && (message.starts_with(ErrorCode::SessionNotFound.as_str())
                    || message.starts_with(ErrorCode::StaleSession.as_str()))
            {
                return;
            }
            let diagnostic = failure_reply(failure);
            eprintln!(
                "{}",
                json!({"event":"liveness_unavailable", "coverage":diagnostic.coverage, "detail":diagnostic.detail})
            );
        }
    }
}

/// Confirm delivered message/inflight outputs after stdout succeeded (Boundary 2).
/// Pays zero commits when `confirmations` is empty and at most one durable
/// commit across all confirmations when stdout succeeded.
pub fn confirm_message_output(
    confirmations: &[OutputConfirmation],
    state_dir: &Path,
    deadline: Instant,
) {
    let items: Vec<(&str, Request)> = confirmations
        .iter()
        .filter_map(|(command, _lock)| {
            let Command::ConfirmMessageOutput {
                session_id,
                brief_id,
                message_ids,
                inflight_keys,
            } = command
            else {
                return None;
            };
            let mut ids = vec![session_id.as_str(), brief_id.as_str()];
            ids.extend(message_ids.iter().map(String::as_str));
            let prefix = if inflight_keys.is_empty() {
                "confirm-message-output"
            } else {
                ids.push("");
                ids.extend(inflight_keys.iter().map(String::as_str));
                "confirm-brief-output"
            };
            Some((
                brief_id.as_str(),
                Request::new(wire_id(prefix, &ids), command.clone()),
            ))
        })
        .collect();
    if items.is_empty() {
        return;
    }
    let warn = |brief_id: &str| {
        eprintln!(
            "{}",
            json!({"level":"warn","event":"message_output_unconfirmed","brief_id":brief_id})
        );
    };
    if items.len() == 1 {
        if let Some((brief_id, request)) = items.first()
            && !matches!(
                client::call_until(state_dir, request, deadline),
                Ok(Response {
                    outcome: Outcome::MessageOutputConfirmed { .. },
                    ..
                })
            )
        {
            warn(brief_id);
        }
        return;
    }
    let mut batch = match client::Batch::open(state_dir, deadline) {
        Ok(batch) => batch,
        Err(_) => {
            for (brief_id, _) in &items {
                warn(brief_id);
            }
            return;
        }
    };
    let mut confirmed = Vec::with_capacity(items.len());
    let mut fallback = false;
    for (index, (brief_id, request)) in items.iter().enumerate() {
        match batch.call(request, deadline) {
            Ok(Response {
                request_id,
                outcome: Outcome::Error { code, .. },
                ..
            }) if index == 0
                && request_id.is_empty()
                && code == ErrorCode::InvalidRequest.as_str() =>
            {
                batch.disconnect();
                fallback = true;
                break;
            }
            Ok(Response {
                outcome: Outcome::MessageOutputConfirmed { .. },
                ..
            }) => confirmed.push(*brief_id),
            _ => warn(brief_id),
        }
    }
    if fallback {
        for (brief_id, request) in &items {
            if !matches!(
                client::call_until(state_dir, request, deadline),
                Ok(Response {
                    outcome: Outcome::MessageOutputConfirmed { .. },
                    ..
                })
            ) {
                warn(brief_id);
            }
        }
        return;
    }
    if batch.finish(deadline).is_err() {
        for brief_id in confirmed {
            warn(brief_id);
        }
    }
}

/// The coverage a hook reports for a call that did not reach the daemon.
fn coverage(error: &client::ClientError) -> &'static str {
    match error {
        client::ClientError::TimedOut(_) => "timeout",
        _ => "unavailable",
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::{client::ClientError, coverage};

    #[test]
    fn only_a_timed_out_call_is_reported_as_a_timeout() {
        // A path that names a deadline no longer reads as one.
        let path = "coordination unavailable at /tmp/deadline/daemon.sock: refused".to_owned();
        assert_eq!(coverage(&ClientError::TimedOut("late".into())), "timeout");
        assert_eq!(coverage(&ClientError::Unavailable(path)), "unavailable");
        assert_eq!(coverage(&ClientError::Refused("x".into())), "unavailable");
        assert_eq!(coverage(&ClientError::Corrupt("x".into())), "unavailable");
    }
}

#[cfg(test)]
mod briefing_text;

#[cfg(test)]
mod code_briefing_text;

/// Review comment 4711375989: the items a briefing's text placed in full,
/// for each way the renderer leaves one out: a peer line that does not
/// fit, a path past a line's cut, a task cut short, presence without room,
/// a notice without room, a stale-read list cut short, and peer lines left
/// out for a check result. Each placed item is in the text; each other one
/// is among the keys the hook has forgotten.
#[cfg(test)]
mod placed_briefing;
