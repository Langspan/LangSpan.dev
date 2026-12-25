//! Shared native-hook lifecycle. Vendor adapters only parse host envelopes.
use crate::{
    ids::sha256,
    ipc::client,
    protocol::{Request, Response},
};
use langspan_core::{Command, Conflict, ErrorCode, Outcome, ToolResult};
use serde_json::{Value, json};
use std::{
    path::Path,
    slice,
    time::{Duration, Instant},
};
mod admit;
pub mod antigravity;
pub mod claude_code;
pub mod codex;
pub(crate) mod coordinator_notice;
mod decision_hold;
mod deny;
mod ended_workers;
mod held_once;
mod lifecycle;
mod main_moved;
mod message_output;
use crate::hosts::port::OutputConfirmation;
mod observe;
mod own_folder;
mod prompt;
mod push_history;
mod push_route;
mod rename_hold;
mod shell_hooks;
mod shell_overwrite;
mod spool;
mod tool_call;
pub mod unknown_tool;
mod wait;
mod workspace;
use crate::briefing::context;
use crate::briefing::context::fits_whole;
#[cfg(test)]
use crate::briefing::context::shows_all_inflight;
use crate::fs::file_state::{file_content, file_state};
pub use crate::fs::input::read_stdin_until;
pub(crate) use crate::hosts::port::REASON_LIMIT;
pub use crate::hosts::port::{Config, Identities, LifecycleKind, Phase, Reply, ShellCall};
use crate::hosts::vendor::Vendor;
use crate::ids::{file_key, prompt_event_id, valid_host_id};
pub use crate::ids::{user_workspace_id, wire_id, workspace_request_id};
use crate::ownership::worktree::{fitted, located_files};
use crate::text::CONTEXT_BYTES as BRIEFING_LIMIT;
pub use crate::text::age;
pub(crate) use crate::text::{SUMMARY_LIMIT, clean, quoted, truncate};
use admit::add_alert;
#[cfg(test)]
use context::interface_change_text;
pub use context::{BRIEFING, UNCOORDINATED, render_briefing, render_code_briefing};
#[cfg(test)]
use context::{
    CODE_SHARE, CODE_SKIPPED, PEER_LINE_LIMIT, compose_context_within, definitions_text,
    has_peer_content, inflight_line, interface_impact_line, render_peers_placed,
};
use context::{CONFLICT, STALE_SOURCE, UNREAD_LINES, has_content};
use context::{compose_context_placed, reply_context_bytes};
pub(crate) use context::{
    interface_impact_within, messages_of, names_shown, render_briefing_placed, session_label,
};
pub(crate) use deny::*;
pub use lifecycle::*;
use observe::*;
#[cfg(test)]
use prompt::PROMPT_SCAN_BYTES;
pub use prompt::PromptLines;
pub(crate) use prompt::{prompt_identifiers, prompt_qualifiers, prompt_target_paths};
pub use push_route::pre_push;
pub(crate) use push_route::{PUSH_ROUTED, check as refused_push};
pub use shell_hooks::SHELL_TOOL;
pub(crate) use shell_hooks::{ShellContext, shell_operation};
pub use tool_call::*;
pub(crate) use workspace::*;

pub const MAX_BUDGET: Duration = Duration::from_millis(4000);

#[test]
fn a_process_listing_ends_within_the_longest_hook_budget() {
    assert!(crate::process::LISTING_TIMEOUT < MAX_BUDGET);
}

fn settle_ended_workers(config: &Config, deadline: Instant) -> String {
    let session = Session::new(config, deadline, "settle", None, false);
    ended_workers::settle(&session, &config.state_dir)
}

pub fn identities_for(source: &str, host_session: &str, tool_use_id: &str) -> Identities {
    let fields = [source, host_session, tool_use_id];
    Identities {
        session_id: format!("{source}.{host_session}"),
        operation_id: wire_id("op", &fields),
        admit: wire_id("admit", &fields),
        complete: wire_id("complete", &fields),
    }
}

/// What a write states about each file: its edits, and whole contents.
type Writes<'a> = (&'a [(String, crate::regions::Edit)], &'a [(String, String)]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnNews {
    Nothing,
    Messages,
    All,
}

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
    pub(crate) turn_news: TurnNews,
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

struct Session<'a> {
    config: &'a Config,
    deadline: Instant,
    pre_tool: bool,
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
    /// A shell command ran, and no answered call asked for a look at its work.
    look_owed: std::cell::Cell<bool>,
    registered: std::cell::Cell<Option<Command>>,
    /// Files a check of this write had no time for.
    unchecked: std::cell::RefCell<std::collections::BTreeSet<String>>,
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
        pre_tool: bool,
    ) -> Self {
        Self {
            config,
            deadline,
            pre_tool,
            root: &config.root,
            source,
            parent,
            headless: headless_host(source),
            unreachable: Default::default(),
            reached: Default::default(),
            look_owed: Default::default(),
            registered: Default::default(),
            unchecked: Default::default(),
        }
    }

    fn call(&self, request_id: String, command: Command) -> Result<Response, Failure> {
        self.call_by(request_id, command, self.deadline)
    }

    /// `call`, answered `by` then: a step before the admission leaves it time.
    fn call_by(&self, id: String, command: Command, by: Instant) -> Result<Response, Failure> {
        let request = Request::new(id, command);
        let response = crate::hook_workspace::HookDeadline::new(by, self.pre_tool)
            .call(&self.config.state_dir, &request)
            .map_err(|error| {
                self.unreachable.set(true);
                Failure::Transport(coverage(&error), error.to_string())
            })?;
        match &response.outcome {
            Outcome::Error { code, message }
                if code == ErrorCode::CoordinationUnavailable.as_str() =>
            {
                self.unreachable.set(true);
                let late = if self.pre_tool {
                    "timeout"
                } else {
                    "unavailable"
                };
                Err(Failure::Transport(late, message.clone()))
            }
            Outcome::Error { code, message } => {
                let needs_a_session = code == ErrorCode::StaleSession.as_str()
                    && matches!(
                        request.command,
                        Command::AdmitTool { .. } | Command::ObserveTool { .. }
                    );
                if needs_a_session && let Some(register) = self.registered.take() {
                    self.call_by(wire_id("again", &[&request.request_id]), register, by)?;
                    return self.call_by(request.request_id, request.command, by);
                }
                Err(Failure::Rejected(format!("{code}: {message}")))
            }
            _ => {
                self.reached.set(true);
                if asks_for_a_look(&request.command) {
                    self.look_owed.set(false);
                }
                Ok(response)
            }
        }
    }

    fn begin(&self, ids: &Identities) {
        crate::ownership::worktree::baseline::begin(
            crate::shell::now_ms(),
            &self.config.state_dir,
            (&ids.session_id, &ids.operation_id),
        );
    }

    fn attach(&self, ids: &Identities) -> Result<(), Failure> {
        let root = self.root.to_string_lossy().into_owned();
        self.begin(ids);
        if !self.config.registered {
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
        }
        let register = Command::SessionRegister {
            session_id: ids.session_id.clone(),
            workspace_id: self.config.workspace_id.clone(),
            parent: self.parent.map(str::to_owned),
            headless: self.headless,
        };
        let run = wire_id("register", &[&ids.session_id, &crate::shell::run_nonce()]);
        match self.call(run, register.clone()) {
            Err(Failure::Rejected(why)) if !self.config.registered => {
                self.unreachable.set(true);
                return Err(Failure::Transport("timeout", why));
            }
            answer => answer?,
        };
        self.registered.set(Some(register));
        Ok(())
    }

    /// `Some(true)`: the coordinator sees this session's process running and
    /// probes it itself, so a hook has nothing to add. `None`: it never had
    /// one. Asked for as a status page that starts at the session's record.
    fn host_is_watched(&self, ids: &Identities) -> Option<bool> {
        let page = Command::StatusRecords {
            after: Some(format!("session_liveness:0+0+0:{}", ids.session_id)),
            page_bytes: Some(1024),
        };
        let id = wire_id("host", &[self.source, &ids.operation_id]);
        let Ok(Response {
            generation,
            outcome: Outcome::StatusRecords { records, .. },
            ..
        }) = self.call(id, page)
        else {
            return Some(false);
        };
        records.iter().find_map(|record| match record {
            langspan_core::StatusRecord::SessionLiveness { key, liveness }
                if *key == ids.session_id =>
            {
                Some(
                    liveness.generation == generation
                        && liveness.status == langspan_core::LivenessStatus::Alive,
                )
            }
            _ => None,
        })
    }

    fn ask_for_a_look(&self, ids: &Identities) {
        if self.look_owed.get() && !self.unreachable.get() {
            let _ = self.call(
                wire_id("look", &[self.source, &ids.operation_id]),
                Command::SessionSeen {
                    session_id: ids.session_id.clone(),
                },
            );
        }
    }

    /// Bind the session to its host's process: at a resume, and whenever the
    /// coordinator has no running process for it. The process table is read
    /// only then, and once until its next start for one with no host.
    fn report_liveness(&self, ids: &Identities, start_source: Option<&str>) {
        if Instant::now() >= self.deadline {
            return;
        }
        let resumed =
            Vendor::of_source(self.source).is_some_and(|host| host.reports_resume(start_source));
        let reached = self.reached.get();
        let hostless = self.config.state_dir.join("no-host");
        let mark = held_once::mark_path(&hostless, &ids.session_id);
        let watched = (!resumed).then(|| self.host_is_watched(ids));
        let never_had_one = watched == Some(None);
        let known_hostless =
            never_had_one && start_source.is_none() && std::fs::symlink_metadata(&mark).is_ok();
        let settled = known_hostless || watched == Some(Some(true));
        if settled && reached {
            return;
        }
        let looked = (!settled)
            .then(|| crate::process::host_parent(self.source))
            .flatten();
        let _ = match &looked {
            Some(None) if never_had_one => {
                held_once::mark(&hostless, slice::from_ref(&ids.session_id), "")
            }
            Some(Some(_)) => std::fs::remove_file(&mark).map_err(|error| error.to_string()),
            _ => Ok(()),
        };
        let host = looked.flatten();
        let reported = match host {
            Some(process) if resumed => self.call(
                wire_id("resume", &[self.source, &ids.operation_id]),
                Command::SessionResume {
                    session_id: ids.session_id.clone(),
                    process,
                    exited: None,
                },
            ),
            Some(process) => self.call(
                wire_id("liveness", &[self.source, &ids.operation_id]),
                Command::ObserveSessionLiveness {
                    session_id: ids.session_id.clone(),
                    process,
                    status: langspan_core::LivenessStatus::Alive,
                },
            ),
            None if !reached => self.call(
                wire_id("seen", &[self.source, &ids.operation_id]),
                Command::SessionSeen {
                    session_id: ids.session_id.clone(),
                },
            ),
            None => return,
        };
        if let Err(failure) = reported {
            if !reached
                && let Failure::Rejected(message) = &failure
                && (message.starts_with(ErrorCode::SessionNotFound.as_str())
                    || message.starts_with(ErrorCode::StaleSession.as_str()))
            {
                return;
            }
            let diagnostic = failure_reply(failure);
            crate::text::log_line::log_json(
                &json!({"event":"liveness_unavailable", "coverage":diagnostic.coverage, "detail":diagnostic.detail}),
            );
        }
    }
}

/// As `touched_workspaces` has it for a hook after a shell command.
fn asks_for_a_look(command: &Command) -> bool {
    match command {
        Command::Brief { after_shell, .. } => *after_shell,
        Command::ObserveTool { .. }
        | Command::Complete { .. }
        | Command::ObserveCheckoutRun { .. }
        | Command::SessionSeen { .. } => true,
        _ => false,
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
/// fit, a path past a line's cut, a task cut short, a notice without room,
/// and a stale-read list cut short.
/// Each placed item is in the text; the hook confirms no other one.
#[cfg(test)]
mod placed_briefing;

#[cfg(test)]
#[path = "../tests/properties/hosts_hooks.rs"]
mod properties;

#[cfg(test)]
#[path = "../tests/properties/hosts_support.rs"]
pub(crate) mod hosts_support;
