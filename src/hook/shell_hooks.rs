//! The shell hooks: a shell tool call's operation, and the session's steps
//! before and after the command runs (what it may write, what it changed).
use super::{
    BreakCheck, Failure, Identities, Operation, Phase, Reply, Session, ShellCall, add_alert,
    failure_reply, file_key, file_state, input_fingerprint, looked_key, observed_files, wire_id,
};
use crate::ownership::worktree;
use crate::protocol::Response;
use langspan_core::{Command, Outcome, ToolResult};
use serde_json::json;
use std::{path::Path, time::Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShellContext {
    pub(crate) mid_turn_context: bool,
    /// The host gives the model context from the pre-tool reply, so a break
    /// alert can reach it (ADR 0029).
    pub(crate) pre_tool_context: bool,
}

impl ShellContext {
    pub(crate) const NONE: Self = Self {
        mid_turn_context: false,
        pre_tool_context: false,
    };
}

/// The operation for a shell tool call (`Bash` on both hosts). Before it
/// runs, the files it will write are named only when the whole command
/// parsed and every target is a file inside this workspace; otherwise there
/// is no decision before it, and what it changed is compared after.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shell_operation(
    source: &str,
    host_session: &str,
    parent: Option<String>,
    tool_use_id: &str,
    command: &str,
    cwd: Option<&str>,
    pre: bool,
    background: bool,
    root: &Path,
    context: ShellContext,
) -> Operation {
    let (paths, phase) = if pre {
        match shell_keys(root, cwd, command) {
            Ok(keys) => (
                keys,
                Phase::ShellPre {
                    unknown: None,
                    background,
                },
            ),
            Err(why) => (
                Vec::new(),
                Phase::ShellPre {
                    unknown: Some(why),
                    background,
                },
            ),
        }
    } else {
        (Vec::new(), Phase::ShellPost)
    };
    Operation {
        source: source.into(),
        host_session: host_session.into(),
        tool_use_id: tool_use_id.into(),
        tool: SHELL_TOOL.into(),
        paths,
        edits: Vec::new(),
        input_fingerprint: input_fingerprint(SHELL_TOOL, &json!({ "command": command })),
        phase,
        mid_turn_context: context.mid_turn_context,
        parent,
        snapshot_unknown: false,
        shell: Some(ShellCall {
            command: command.into(),
            cwd: cwd.map(str::to_owned),
        }),
        contents: Vec::new(),
        pre_tool_context: context.pre_tool_context,
    }
}

/// The hook-facing name of a shell call on both hosts.
pub const SHELL_TOOL: &str = langspan_core::SHELL_TOOL;

/// The existing paths in this workspace that a shell command named as what
/// it reads (`shell::looked_at`), at most `PRESENCE_PATHS`. Never the
/// checkout itself, and nothing inside `.git`.
pub(crate) fn shell_looked_at(root: &Path, call: &ShellCall) -> Vec<String> {
    let mut keys = Vec::new();
    for word in crate::shell::looked_at(&call.command) {
        if let Some(key) = looked_key(root, call.cwd.as_deref(), &word)
            && !keys.contains(&key)
        {
            keys.push(key);
        }
        if keys.len() == langspan_core::PRESENCE_PATHS {
            break;
        }
    }
    keys
}

/// The deny reply for a held rewrite, the same on every host (as a held
/// commit's is).
/// The reply when a finished run's changes could not be recorded with the
/// coordinator, saying whether they were kept for a redelivered hook
/// (`not_kept`: why they were not).
fn unrecorded(failure: Failure, not_kept: Option<String>) -> Reply {
    let mut reply = failure_reply(failure);
    reply.detail = match not_kept {
        None => format!(
            "{}; this command's changes are kept and are recorded when this hook is delivered again",
            reply.detail
        ),
        Some(error) => format!(
            "{}; this command's changes could not be kept for a retry ({error}), so a redelivered hook compares again",
            reply.detail
        ),
    };
    reply
}

fn held_rewrite(reason: String, detail: String) -> Reply {
    Reply {
        message_output: Vec::new(),
        stdout: json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })
        .to_string(),
        coverage: "denied_rewrite",
        detail,
    }
}

fn shell_keys(root: &Path, cwd: Option<&str>, command: &str) -> Result<Vec<String>, &'static str> {
    let mut keys = std::collections::BTreeSet::new();
    for target in crate::shell::write_targets(command)? {
        let key = file_key(root, cwd, &target)
            .map_err(|_| "a write target outside this workspace or not resolvable")?;
        if root.join(&key).is_dir() {
            return Err("a write target that is a directory");
        }
        keys.insert(key);
    }
    Ok(keys.into_iter().collect())
}

/// What another session's open or background run is (issue #1903), read
/// from this user's processes and the coordinator's registered sessions
/// once, on first use. Either unreadable, every such run counts as writing.
fn live_runs(
    state_dir: &Path,
    deadline: Instant,
) -> impl FnMut(&crate::shell::Record) -> crate::shell::running::Running {
    use crate::shell::running::{Running, classify};
    type Tables = (Vec<(u32, u32, String)>, Vec<(String, u32)>);
    let mut read: Option<Option<Tables>> = None;
    move |run| {
        let tables = read.get_or_insert_with(|| {
            let left = deadline.saturating_duration_since(Instant::now());
            let table =
                crate::process::own_command_lines(left.min(crate::process::LISTING_TIMEOUT))?;
            let (state, _) =
                crate::ipc::client::status_from(state_dir, &["session_liveness"]).ok()?;
            let agents = state
                .session_liveness()
                .values()
                .filter(|seen| seen.status != langspan_core::LivenessStatus::Exited)
                .map(|seen| (seen.session_id.clone(), seen.process.pid))
                .collect();
            Some((table, agents))
        });
        match tables {
            None => Running::Writing,
            Some((table, agents)) => {
                let others = agents
                    .iter()
                    .filter(|(session, _)| *session != run.session_id)
                    .map(|(_, pid)| *pid)
                    .collect();
                classify(run, table, &others)
            }
        }
    }
}

fn new_shell_record(
    session_id: String,
    root: &Path,
    before: Result<crate::shell::Snapshot, String>,
    named: Vec<String>,
    background: bool,
    call: Option<&ShellCall>,
) -> crate::shell::Record {
    let sender_calls = call
        .map(|call| crate::shell::sender::sender_calls(&call.command))
        .unwrap_or_default();
    let names_sender = !sender_calls.is_empty();
    crate::shell::Record {
        session_id,
        workspace: crate::shell::workspace_identity(root),
        started_ms: crate::shell::now_ms(),
        started_clock_ms: crate::time::clock::now_ms(),
        admitted: false,
        before,
        finished_ms: None,
        changed: None,
        unobserved: None,
        contested: Vec::new(),
        pending: false,
        named,
        writes_only_named: false,
        background,
        commit_mine: call.is_some_and(|call| crate::shell::runs_commit_mine(&call.command)),
        names_sender,
        caller: names_sender.then(crate::process::caller_host).flatten(),
        sender_calls,
        edited_elsewhere: Vec::new(),
        reformatted: Vec::new(),
        command: call.map(|call| crate::shell::kept_command(&call.command)),
        moves_checkout: call.is_some_and(|call| crate::shell::moves_checkout(&call.command)),
        checkout: None,
        finished_clock_ms: None,
    }
}

/// The outcome after a command that has no run record.
fn without_record(state_dir: &Path, operation_id: &str) -> Reply {
    if crate::shell::finish_reading(state_dir, operation_id) {
        Reply::none(
            "shell_unchanged",
            "the command changed no file; nothing recorded",
        )
    } else {
        Reply::none(
            "shell_unobserved",
            "no workspace snapshot from before this command; nothing recorded",
        )
    }
}

impl Session<'_> {
    /// The admission of a shell command's literal targets `keys`. A quoted
    /// heredoc states its file's whole new content, so a standing decision
    /// is checked against it (issue #863).
    fn shell_admit(
        &mut self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: Vec<String>,
        call: Option<&ShellCall>,
    ) -> Reply {
        let written: Vec<(String, String)> = call
            .and_then(|call| {
                let (target, body) = crate::shell::heredoc_write(&call.command)?;
                let key = file_key(self.root, call.cwd.as_deref(), &target).ok()?;
                keys.contains(&key).then_some((key, body))
            })
            .into_iter()
            .collect();
        self.pre(
            ids,
            operation,
            keys,
            (&[], &written),
            false,
            BreakCheck::Off,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shell_pre(
        &mut self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        keys: Vec<String>,
        unknown: Option<&'static str>,
        background: bool,
        call: Option<&ShellCall>,
        pre_tool_context: bool,
    ) -> Reply {
        let mut routed = None;
        if let Some(reply) = call.and_then(super::push_route::woken) {
            return reply;
        }
        if let Some(call) = call {
            match super::push_route::route(self.config, call, self.deadline) {
                super::push_route::Routed::Denied(reply) => return reply,
                super::push_route::Routed::Passed(detail) => routed = Some(detail),
                super::push_route::Routed::NotAPush => {}
            }
        }
        let mut guarded = None;
        if let Some(call) = call {
            match worktree::guard_commit(self.config, &ids.session_id, call, self.deadline) {
                worktree::Guarded::Held(reply) => return reply,
                worktree::Guarded::Passed(detail) => guarded = Some(detail),
                worktree::Guarded::NotACommit => {}
            }
        }
        if call.is_some_and(|call| crate::shell::only_reads(&call.command)) {
            let note = "writes no file by its parse; changes compared after";
            return match crate::shell::start_reading(&self.config.state_dir, &ids.operation_id) {
                Ok(()) => Reply::none("shell_observing", note),
                Err(error) => Reply::none(
                    "shell_unobserved",
                    format!("{note}; changes will not be observed: {error}"),
                ),
            };
        }
        let now = Instant::now();
        let snapshot_deadline = now + self.deadline.saturating_duration_since(now) * 2 / 3;
        let before = crate::shell::snapshot(&self.config.state_dir, self.root, snapshot_deadline);
        let mut rewrite = None;
        if let (Some(call), Ok(snapshot)) = (call, &before)
            && let Some(hold) = worktree::formatter_notice(
                self.config,
                &ids.session_id,
                call,
                snapshot,
                self.deadline,
            )
        {
            if let Some(reason) = hold.reason {
                return held_rewrite(reason, hold.detail);
            }
            rewrite = Some(hold.detail);
        }
        let named = if unknown.is_none() {
            keys.clone()
        } else {
            Vec::new()
        };
        let mut record = new_shell_record(
            ids.session_id.clone(),
            self.root,
            before,
            named,
            background,
            call,
        );
        record.writes_only_named = unknown.is_none();
        if let Ok(before) = &record.before {
            worktree::before_shell(&self.config.state_dir, self.root, before, snapshot_deadline);
        }
        let note = match (&record.before, unknown) {
            (Err(reason), _) => Some(format!(
                "no decision; workspace snapshot incomplete ({reason}), so this command's changes will not be observed"
            )),
            (Ok(before), _) if before.in_progress => Some(
                "no decision while a merge, rebase or conflict is in progress; changes compared after".into(),
            ),
            (Ok(_), Some(why)) => Some(format!(
                "no decision: write set unknown ({why}); changes compared after"
            )),
            (Ok(_), None) if keys.is_empty() => {
                Some("writes no file by its parse; changes compared after".into())
            }
            (Ok(_), None) => None,
        };
        let decided = match note {
            Some(_) => None,
            None => {
                let reply = self.shell_admit(ids, operation, keys, call);
                if reply.coverage.starts_with("denied") {
                    return reply;
                }
                record.admitted = reply.coverage == "admitted";
                Some(reply)
            }
        };
        if record.commit_mine && !self.reached.get() {
            let _ = self.attach(ids);
        }
        let started = crate::shell::start(&self.config.state_dir, &ids.operation_id, &record);
        let mut reply = self.shell_decided(decided, note, started, &record);
        for detail in [routed, guarded, rewrite].into_iter().flatten() {
            reply.detail = format!("{}; {detail}", reply.detail);
        }
        if pre_tool_context
            && let Some(call) = call
            && let Some((target, body)) = crate::shell::heredoc_write(&call.command)
            && let Ok(key) = file_key(self.root, call.cwd.as_deref(), &target)
        {
            let alert = match self.attach(ids) {
                Ok(()) => {
                    let contents = [(key.clone(), body)];
                    let calls = self.written_calls(std::slice::from_ref(&key), &[], &contents);
                    self.break_alert(ids, calls)
                }
                Err(failure) => Some((
                    None,
                    format!("break check unavailable: {}", failure_reply(failure).detail),
                )),
            };
            if let Some(alert) = alert {
                add_alert(&mut reply, "PreToolUse", alert);
            }
        }
        reply
    }

    fn shell_decided(
        &self,
        decided: Option<Reply>,
        note: Option<String>,
        started: Result<(), String>,
        record: &crate::shell::Record,
    ) -> Reply {
        match (decided, note) {
            (Some(mut reply), _) => {
                if let Err(error) = started {
                    reply.detail =
                        format!("{}; changes will not be observed: {error}", reply.detail);
                }
                reply
            }
            (None, note) => {
                let note = note.unwrap_or_default();
                match started {
                    Err(error) => Reply::none(
                        "shell_unobserved",
                        format!("{note}; changes will not be observed: {error}"),
                    ),
                    Ok(()) if record.before.is_err() => Reply::none("shell_unobserved", note),
                    Ok(()) => Reply::none("shell_observing", note),
                }
            }
        }
    }

    /// `context`: the host's post-tool reply takes context, so the notice of
    /// replaced lines (issue #24) can reach the model.
    pub(crate) fn shell_post(
        &mut self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        context: bool,
    ) -> Reply {
        let state_dir = &self.config.state_dir;
        let Some(record) = crate::shell::load(state_dir, &ids.operation_id) else {
            return without_record(state_dir, &ids.operation_id);
        };
        let mut replaced = None;
        let (run, kept) = match record.finished_ms {
            Some(_) if record.pending => (record, Ok(())),
            Some(_) => {
                return Reply::none("unknown", "this command's changes were already handled");
            }
            None => {
                let mut checkout = None;
                let result = match &record.before {
                    Err(reason) => Err(reason.clone()),
                    Ok(before) => {
                        crate::shell::snapshot(&self.config.state_dir, self.root, self.deadline)
                            .and_then(|after| {
                                let changed = crate::shell::changed(before, &after, |path| {
                                    file_state(self.root, path)
                                });
                                if record.moves_checkout {
                                    checkout = crate::shell::checkout_left(
                                        before,
                                        &after,
                                        changed.as_ref().is_ok_and(|files| !files.is_empty()),
                                    );
                                }
                                changed
                            })
                    }
                };
                let mut run = record;
                run.checkout = checkout;
                run.finished_ms = Some(crate::shell::now_ms());
                run.finished_clock_ms = Some(crate::time::clock::now_ms());
                match result {
                    Ok(changed) => {
                        let mut running = live_runs(state_dir, self.deadline);
                        run.contested = crate::shell::contested(
                            state_dir,
                            &ids.operation_id,
                            &run,
                            &changed,
                            &mut running,
                        );
                        if let Ok(before) = &run.before {
                            let edits = crate::shell::overlapping_edits(state_dir, &run);
                            let (theirs, unknown) = crate::shell::classify_edits(
                                &edits.marks,
                                &changed,
                                |path| match before.files.get(path) {
                                    Some(entry) => Some(entry.state.clone()),
                                    None => worktree::head_state(
                                        self.root,
                                        path,
                                        before.head.as_deref(),
                                        self.deadline,
                                    ),
                                },
                                |path| file_state(self.root, path),
                            );
                            run.edited_elsewhere = theirs;
                            let overlapped: Vec<String> = run
                                .contested
                                .iter()
                                .filter(|path| !unknown.contains(path))
                                .cloned()
                                .collect();
                            run.contested.extend(unknown);
                            let mut noted = run.attributed(&changed);
                            let rewritten = worktree::rewrites_others(
                                state_dir,
                                self.root,
                                &ids.session_id,
                                &noted,
                                before,
                                self.deadline,
                            );
                            run.contested.extend(rewritten.iter().cloned());
                            let mut partial = Vec::new();
                            if edits.incomplete || run.outlived(run.finished_ms.unwrap_or_default())
                            {
                                run.contested.extend(changed.iter().cloned());
                                noted.clear();
                            } else {
                                let candidates: Vec<worktree::Candidate> = overlapped
                                    .into_iter()
                                    .map(|path| (path, true))
                                    .chain(rewritten.iter().map(|path| (path.clone(), false)))
                                    .filter(|(path, _)| !run.edited_elsewhere.contains(path))
                                    .map(|(path, overlapped)| worktree::Candidate {
                                        path,
                                        overlapped,
                                    })
                                    .collect();
                                let reformats = worktree::reformat_authors(
                                    state_dir,
                                    self.root,
                                    &ids.session_id,
                                    &candidates,
                                    before,
                                    self.deadline,
                                );
                                run.contested.retain(|path| !reformats.whole.contains(path));
                                noted.extend(reformats.whole.iter().cloned());
                                partial = reformats.partial;
                                replaced = Some(worktree::replaced_in(
                                    self.config,
                                    &ids.session_id,
                                    before,
                                    &changed,
                                    [&run.edited_elsewhere, &reformats.whole],
                                    self.deadline,
                                ));
                            }
                            run.contested.sort();
                            run.contested.dedup();
                            noted.sort();
                            noted.dedup();
                            self.note_shell_changes(&run, &noted);
                            run.reformatted =
                                partial.iter().map(|(path, _, _)| path.clone()).collect();
                            run.reformatted.dedup();
                            if let Err(error) = worktree::record_partial(
                                state_dir,
                                self.root,
                                &partial,
                                run.started_ms,
                            ) {
                                journal_unavailable(&mut std::io::stderr().lock(), &error);
                            }
                            let attributed = run.attributed(&changed);
                            if let Err(error) = worktree::record(
                                state_dir,
                                self.root,
                                &ids.session_id,
                                &attributed,
                                worktree::Origin::Shell {
                                    snapshot: before,
                                    deadline: self.deadline,
                                    started_ms: run.started_ms,
                                },
                            ) {
                                journal_unavailable(&mut std::io::stderr().lock(), &error);
                            }
                        }
                        run.changed = Some(changed);
                    }
                    Err(reason) => run.unobserved = Some(reason),
                }
                let kept = crate::shell::computed(state_dir, &ids.operation_id, &run);
                (run, kept)
            }
        };
        let reply = match self.publish_shell(ids, operation, &run) {
            Ok(reply) => super::shell_overwrite::attach(reply, replaced, context),
            Err(failure) => return unrecorded(failure, kept.err()),
        };
        match crate::shell::finish(state_dir, &ids.operation_id, &run) {
            Ok(()) => reply,
            Err(error) => Reply {
                detail: format!("{}; run record not closed: {error}", reply.detail),
                ..reply
            },
        }
    }

    /// Note, on this machine, that this run's command made each of `paths`
    /// the version on disk now, so that another session's refusal for one of
    /// them can name the command (issue #107). A file that cannot be read
    /// within the deadline is not noted; a failure is logged, not fatal.
    fn note_shell_changes(&self, run: &crate::shell::Record, paths: &[String]) {
        let files: Vec<(String, langspan_core::FileState)> = paths
            .iter()
            .take(crate::shell::MAX_NOTED_PER_RUN)
            .take_while(|_| Instant::now() < self.deadline)
            .filter_map(|path| Some((path.clone(), file_state(self.root, path)?)))
            .collect();
        if let Err(error) = crate::shell::note_changes(
            &self.config.state_dir,
            self.root,
            &run.session_id,
            run.command.as_deref(),
            &files,
        ) {
            crate::text::log_line::log_json(
                &json!({"event":"change_notes_unavailable","detail":error}),
            );
        }
    }

    /// Record a finished run's outcome with the daemon and complete its
    /// admission. Every step has a request ID derived from the tool call, so
    /// a retry after a failure repeats it without recording twice.
    fn publish_shell(
        &self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        run: &crate::shell::Record,
    ) -> Result<Reply, Failure> {
        let checkout = self.publish_checkout_run(ids, run)?;
        self.publish_shell_changes(ids, operation, run, checkout)
    }

    fn publish_checkout_run(
        &self,
        ids: &Identities,
        run: &crate::shell::Record,
    ) -> Result<CheckoutPublished, Failure> {
        if let Some(left) = &run.checkout {
            self.attach(ids)?;
            let now = crate::time::clock::now_ms();
            let (ran_ms, finished_ago_ms) = run.checkout_timing(now);
            match self.call(
                wire_id(
                    "checkout-run",
                    &[self.source, &ids.session_id, &ids.operation_id],
                ),
                Command::ObserveCheckoutRun {
                    session_id: ids.session_id.clone(),
                    command: run.command.clone(),
                    to_branch: left.branch.clone(),
                    to_head: left.head.clone(),
                    ran_ms,
                    finished_ago_ms,
                    finished_clock_ms: run.checkout_finish_clock(now),
                    files_unchanged: left.files_unchanged,
                },
            ) {
                Ok(_) => {}
                Err(Failure::Rejected(reason)) => crate::text::log_line::log_json(
                    &json!({"event":"checkout_run_refused","detail":reason}),
                ),
                Err(failure) => return Err(failure),
            }
        }
        Ok(CheckoutPublished)
    }

    fn publish_shell_changes(
        &self,
        ids: &Identities,
        operation: &langspan_core::ToolIdentity,
        run: &crate::shell::Record,
        _checkout: CheckoutPublished,
    ) -> Result<Reply, Failure> {
        let changed = match (&run.changed, &run.unobserved) {
            (Some(changed), _) => changed,
            (None, reason) => {
                self.release(ids, run)?;
                return Ok(Reply::none(
                    "shell_unobserved",
                    format!(
                        "{}; nothing recorded",
                        reason.as_deref().unwrap_or("the change set is unknown")
                    ),
                ));
            }
        };
        if changed.is_empty() {
            self.release(ids, run)?;
            return Ok(Reply::none(
                "shell_unchanged",
                "the command changed no file; nothing recorded",
            ));
        }
        let attributed = run.attributed(changed);
        if attributed.len() > 64 {
            self.release(ids, run)?;
            return Ok(Reply::none(
                "shell_unobserved",
                "more than 64 files changed; nothing recorded",
            ));
        }
        let mut relation = String::new();
        if !attributed.is_empty() {
            self.attach(ids)?;
            match self.call(
                wire_id(
                    "observe-shell",
                    &[self.source, &ids.session_id, &ids.operation_id],
                ),
                Command::ObserveTool {
                    session_id: ids.session_id.clone(),
                    operation: operation.clone(),
                    paths: attributed.clone(),
                    result: ToolResult::Succeeded,
                    lease_id: Some(super::wait::admission_of(
                        &self.config.state_dir,
                        &ids.operation_id,
                        &ids.admit,
                    )),
                },
            )? {
                Response {
                    outcome: Outcome::Observed { observation },
                    ..
                } => {
                    relation = format!(
                        "; admission {}",
                        format!("{:?}", observation.lease_relation).to_lowercase()
                    );
                }
                other => {
                    return Ok(Reply::none(
                        "unknown",
                        format!("unexpected outcome {other:?}"),
                    ));
                }
            }
            let _ = self.record_source(
                ids,
                observed_files(self.root, &attributed),
                langspan_core::SourceOrigin::Write,
            );
        }
        self.release(ids, run)?;
        let elsewhere = match run.edited_elsewhere.len() {
            0 => String::new(),
            theirs => format!(
                "; {theirs} to another session's edit made while the command ran, recorded by that session's hooks"
            ),
        };
        let partly = match run.reformatted.len() {
            0 => String::new(),
            partly => format!(
                " ({partly} of them keep the authors of the lines the command only reformatted)"
            ),
        };
        Ok(if run.contested.is_empty() {
            Reply::none(
                "shell_observed",
                format!(
                    "{} changed file(s) attributed to this session{elsewhere}{relation}",
                    attributed.len()
                ),
            )
        } else {
            Reply::none(
                "contested",
                format!(
                    "{} changed file(s) attributed to this session{elsewhere}; {} attributed to no session{partly}, because another session's shell run or edit overlapped and could have written them, or the command rewrote another session's uncommitted lines{relation}",
                    attributed.len(),
                    run.contested.len()
                ),
            )
        })
    }

    /// The command has finished, so an admission made for it is over. A
    /// daemon that cannot be reached is a failure to retry; a refusal (the
    /// admission already ended) is not.
    fn release(&self, ids: &Identities, record: &crate::shell::Record) -> Result<(), Failure> {
        if record.admitted {
            match self.call(
                ids.complete.clone(),
                Command::Complete {
                    session_id: ids.session_id.clone(),
                    lease_id: super::wait::admission_of(
                        &self.config.state_dir,
                        &ids.operation_id,
                        &ids.admit,
                    ),
                },
            ) {
                Ok(_) | Err(Failure::Rejected(_)) => {}
                Err(failure) => return Err(failure),
            }
        }
        Ok(())
    }
}

struct CheckoutPublished;

fn journal_unavailable(out: &mut impl std::io::Write, error: &str) {
    let _ = crate::text::log_line::write_json_line(
        out,
        &json!({"event":"journal_unavailable","detail":error}),
    );
}

#[cfg(test)]
mod log_line_tests {
    #[test]
    fn a_journal_unavailable_record_reaches_stderr_in_one_write() {
        let mut out = crate::text::log_line::recorder::WriteRecorder::default();
        let error =
            "could not write the change journal for /work/app: permission denied; ".repeat(3);
        super::journal_unavailable(&mut out, &error);
        assert_eq!(
            out.single_line(),
            serde_json::json!({"event":"journal_unavailable","detail":error})
        );
    }
}
