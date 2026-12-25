//! The shell hooks: a shell tool call's operation, and the session's steps
//! before and after the command runs (what it may write, what it changed).
use super::{
    BreakCheck, Failure, Identities, Operation, Phase, Reply, Session, ShellCall, TurnNews,
    add_alert, failure_reply, file_key, file_state, input_fingerprint,
    observe::{FILES_PER_REQUEST, paged_id},
    observed_files, wire_id,
};
use crate::ownership::worktree;
use crate::protocol::Response;
use langspan_core::{Command, Outcome, ToolResult};
use serde_json::json;
use std::{path::Path, time::Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShellContext {
    pub(crate) turn_news: TurnNews,
    /// The host gives the model context from the pre-tool reply, so a break
    /// alert can reach it (ADR 0029).
    pub(crate) pre_tool_context: bool,
}

impl ShellContext {
    pub(crate) const NONE: Self = Self {
        turn_news: TurnNews::Nothing,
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
        (
            Vec::new(),
            Phase::ShellPost {
                background,
                ran: true,
            },
        )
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
        turn_news: context.turn_news,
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

fn tell_unrecorded(reply: &mut Reply, what: Option<String>, stuck: bool, context: bool) {
    let told = match what {
        _ if stuck => format!(
            "LangSpan could not see what your last {STUCK_AFTER} shell commands changed here, and other agents do not hear of it. Read a file again before you edit it."
        ),
        Some(what) => format!(
            "LangSpan did not record which lines are yours in {what} this command changed. Name the files that are yours when you commit: `langspan commit --mine -m MESSAGE FILE...`."
        ),
        None => return,
    };
    let note = "lines not recorded".to_owned();
    add_alert(reply, "PostToolUse", (context.then_some(told), note));
}

fn is_stuck(state_dir: &Path, session: &str, seen: bool) -> bool {
    use std::os::unix::fs::FileExt;
    let dir = state_dir.join("unseen-commands");
    let row = super::held_once::mark_path(&dir, session);
    if seen {
        let _ = std::fs::remove_file(row);
        return false;
    }
    let _ = crate::fs::local::private_directory(&dir);
    super::wait::prune(&dir);
    let Ok(row) = crate::fs::local::private_file(&row, true) else {
        return false;
    };
    let before = row.metadata().map_or(0, |row| row.len());
    row.write_all_at(b".", before).is_ok() && before + 1 == STUCK_AFTER
}

const STUCK_AFTER: u64 = 5;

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
    use langspan_core::{LivenessStatus, SessionLiveness};
    type Tables = (Vec<(u32, u32, String)>, Vec<SessionLiveness>);
    let mut read: Option<Option<Tables>> = None;
    move |run| {
        let tables = read.get_or_insert_with(|| {
            let left = deadline.saturating_duration_since(Instant::now());
            let table =
                crate::process::own_command_lines(left.min(crate::process::LISTING_TIMEOUT))?;
            let agents = crate::ipc::client::session_processes(state_dir, deadline);
            Some((table, agents.ok()?))
        });
        match tables {
            None => Running::Writing,
            Some((table, agents)) => {
                let others = agents
                    .iter()
                    .filter(|seen| seen.status != LivenessStatus::Exited)
                    .filter(|seen| seen.session_id != run.session_id)
                    .map(|seen| seen.process.pid)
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
        process_unseen: false,
        background,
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

impl Session<'_> {
    fn snapshot(
        &self,
        ids: &Identities,
        deadline: Instant,
    ) -> Result<crate::shell::Snapshot, String> {
        let taken = crate::shell::snapshot(&self.config.state_dir, self.root, deadline);
        if crate::shell::wants_a_copy(&self.config.state_dir, self.root, self.deadline)
            && self.attach(ids).is_ok()
        {
            let _ = self.call(
                wire_id("copy", &[self.source, &ids.operation_id]),
                Command::SessionSeen {
                    session_id: ids.session_id.clone(),
                },
            );
        }
        taken
    }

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
        self.begin(ids);
        let mut guarded = None;
        if let Some(call) = call {
            match worktree::guard_commit(self.config, &ids.session_id, call, self.deadline) {
                worktree::Guarded::Held(reply) => return reply,
                worktree::Guarded::Passed(detail) => guarded = Some(detail),
                worktree::Guarded::NotACommit => {}
            }
        }
        let now = Instant::now();
        let snapshot_deadline = now + self.deadline.saturating_duration_since(now) * 2 / 3;
        let before = self.snapshot(ids, snapshot_deadline);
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
            if let Some((next, why)) = &hold.reason {
                return Reply::deny("denied_rewrite", (next, why), hold.detail);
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
        record.process_unseen = self.config.native_grok;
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
        if record.names_sender && !self.reached.get() {
            let _ = self.attach(ids);
        }
        let started = crate::shell::start(&self.config.state_dir, &ids.operation_id, &record);
        let mut reply = self.shell_decided(decided, note, started, &record);
        for detail in [guarded, rewrite].into_iter().flatten() {
            reply.detail = format!("{}; {detail}", reply.detail);
        }
        if pre_tool_context
            && let Some(call) = call
            && let Some((target, body)) = crate::shell::heredoc_write(&call.command)
            && let Ok(key) = file_key(self.root, call.cwd.as_deref(), &target)
        {
            let alert = match self.attach(ids) {
                Ok(_) => {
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
            super::admit::say_unchecked(&mut reply, &self.unchecked.borrow());
        }
        reply
    }

    fn compared(
        &self,
        ids: &Identities,
        run: &mut crate::shell::Record,
        (background, ran): (bool, bool),
    ) -> Result<(Vec<String>, usize), crate::Error> {
        run.background = ran && (run.background || background);
        if !ran {
            run.named.clear();
            return Ok((Vec::new(), 0));
        }
        let before = run.before.as_ref().map_err(Clone::clone)?;
        let after = self.snapshot(ids, self.deadline)?;
        let head = before.head.as_deref();
        let at = (self.config.state_dir.as_path(), self.root);
        let not_compared = std::cell::Cell::new(0);
        let changed = crate::shell::changed(
            before,
            &after,
            |path| crate::shell::version(self.root, path),
            |files| {
                let same = worktree::unchanged_since(at, files, head, self.deadline);
                not_compared.set(same.as_ref().map_or(files.len(), |_| 0));
                same.unwrap_or_default()
            },
        );
        if before.head != after.head {
            run.unobserved = Some("HEAD moved".into());
        }
        if run.moves_checkout {
            let any = changed.as_ref().is_ok_and(|(files, _)| !files.is_empty());
            run.checkout = crate::shell::checkout_left(before, &after, any);
        }
        let (changed, unsure) = changed?;
        run.contested = unsure;
        Ok((changed, not_compared.get()))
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
        (context, background, ran): (bool, bool, bool),
    ) -> Reply {
        self.look_owed.set(true);
        let state_dir = &self.config.state_dir;
        let Some(record) = crate::shell::load(state_dir, &ids.operation_id) else {
            return Reply::none(
                "shell_unobserved",
                "no workspace snapshot from before this command; nothing recorded",
            );
        };
        let (mut replaced, mut not_compared, mut unrecorded_in) = (None, 0, None);
        let (run, kept, stuck) = match record.finished_ms {
            Some(_) if record.pending => (record, Ok(()), false),
            Some(_) => {
                return Reply::none("unknown", "this command's changes were already handled");
            }
            None => {
                let mut run = record;
                let result = self.compared(ids, &mut run, (background, ran));
                run.finish_now();
                match result {
                    Ok((changed, unknown)) => {
                        not_compared = unknown;
                        let unsure = std::mem::take(&mut run.contested);
                        let mut running = live_runs(state_dir, self.deadline);
                        run.contested = crate::shell::contested(
                            state_dir,
                            &ids.operation_id,
                            &run,
                            &changed,
                            &mut running,
                        );
                        if let Ok(before) = &run.before {
                            let edits =
                                crate::shell::overlapping_edits(state_dir, &run, self.deadline);
                            let (theirs, mut unknown) = crate::shell::classify_edits(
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
                            unknown.extend(unsure);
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
                            if edits.incomplete || run.outlived() {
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
                            unrecorded_in = self.record_lines(&run, before, &changed);
                        }
                        run.changed = Some(changed);
                    }
                    Err(reason) => {
                        unrecorded_in = run.before.is_ok().then(|| "any file".into());
                        run.unobserved = Some(reason.to_string());
                    }
                }
                let kept = crate::shell::computed(state_dir, &ids.operation_id, &run);
                let stuck = is_stuck(state_dir, &ids.session_id, run.before.is_ok());
                (run, kept, stuck)
            }
        };
        let tell = |reply: &mut Reply| tell_unrecorded(reply, unrecorded_in, stuck, context);
        let mut reply = match self.publish_shell(ids, operation, &run) {
            Ok(reply) => super::shell_overwrite::attach(reply, replaced, context),
            Err(failure) => {
                let mut reply = unrecorded(failure, kept.err());
                tell(&mut reply);
                return reply;
            }
        };
        tell(&mut reply);
        if not_compared > 0 {
            let told = format!(
                "LangSpan could not compare {not_compared} file(s) with the commit from before this command, so it records them as nobody's changes. Check them before you commit."
            );
            let note = format!("{not_compared} file(s) not compared");
            add_alert(&mut reply, "PostToolUse", (context.then_some(told), note));
        }
        match crate::shell::finish(state_dir, &ids.operation_id, &run) {
            Ok(()) => reply,
            Err(error) => Reply {
                detail: format!("{}; run record not closed: {error}", reply.detail),
                ..reply
            },
        }
    }

    fn record_lines(
        &self,
        run: &crate::shell::Record,
        before: &crate::shell::Snapshot,
        changed: &[String],
    ) -> Option<String> {
        let (paths, state_dir) = (run.attributed(changed), &*self.config.state_dir);
        let at = (state_dir, self.root);
        let missed = worktree::record_shell(at, run, before, &paths, self.deadline);
        let missed = missed.unwrap_or_else(|error| {
            journal_unavailable(&mut std::io::stderr().lock(), &error.to_string());
            0
        });
        let some = match paths.len() - missed {
            0 => "any".to_owned(),
            _ => missed.to_string(),
        };
        (missed > 0).then(|| format!("{some} of the {} files", paths.len()))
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
        let mut relation = String::new();
        let mut ended = false;
        let mut refused = (0, String::new());
        if !attributed.is_empty() {
            self.attach(ids)?;
        }
        for (page, paths) in attributed.chunks(FILES_PER_REQUEST).enumerate() {
            match self.call(
                paged_id("observe-shell", self.source, ids, page),
                Command::ObserveTool {
                    session_id: ids.session_id.clone(),
                    operation: operation.clone(),
                    paths: paths.to_vec(),
                    result: ToolResult::Succeeded,
                    lease_id: Some(super::wait::admission_of(
                        &self.config.state_dir,
                        &ids.operation_id,
                        &ids.admit,
                    )),
                    written: Some(observed_files(self.root, paths)),
                },
            ) {
                Err(Failure::Rejected(why)) => refused = (refused.0 + paths.len(), why),
                Err(failure) => return Err(failure),
                Ok(Response {
                    outcome: Outcome::Observed { observation },
                    ..
                }) => {
                    ended |= observation.lease_relation == langspan_core::LeaseRelation::Current;
                    relation = format!(
                        "; admission {}",
                        format!("{:?}", observation.lease_relation).to_lowercase()
                    );
                }
                Ok(other) => {
                    return Ok(Reply::none(
                        "unknown",
                        format!("unexpected outcome {other:?}"),
                    ));
                }
            }
        }
        if !ended {
            self.release(ids, run)?;
        }
        if refused.0 > 0 {
            relation.push_str(&format!(
                "; the coordinator refused {} of them: {}",
                refused.0, refused.1
            ));
        }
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
                    "{} changed file(s) attributed to this session{elsewhere}; {} attributed to no session{partly}, because another session's shell run or edit overlapped and could have written them, HEAD moved and they are committed, the commit of before could not be asked for them, or the command rewrote another session's uncommitted lines{relation}",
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
            self.attach(ids)?;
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
mod tests {
    use super::*;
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

    #[test]
    fn warning_before_a_command_gives_no_credit_for_a_newly_visible_file() {
        use crate::{git::test_support::git, shell};
        use std::{fs, os::unix::fs::PermissionsExt, time::Duration};
        let base = std::env::temp_dir().join(shell::run_nonce());
        let (state, root) = (base.join("state"), base.join("work"));
        let folder = root.join("closed");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir(&state).unwrap();
        let root = root.canonicalize().unwrap();
        git(&root, &["init", "-q"]);
        fs::write(root.join("tracked"), "old").unwrap();
        git(&root, &["add", "tracked"]);
        git(&root, &["commit", "-qm", "start"]);
        fs::write(root.join("visible"), "old").unwrap();
        let hidden = ["hidden", "staged", "staged-and-changed", "announced"];
        for hidden in hidden {
            fs::write(folder.join(hidden), "someone else's").unwrap();
        }
        let by = Instant::now() + Duration::from_secs(30);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
        let before = shell::snapshot(&state, &root, by);
        let run = new_shell_record("me".into(), &root, before, vec![], false, None);
        worktree::before_shell(&state, &root, run.before.as_ref().unwrap(), by);
        shell::start(&state, "operation", &run).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        let mut run = shell::load(&state, "operation").unwrap();
        let before = run.before.as_ref().unwrap();
        assert!(before.warned);
        assert!(!before.files.contains_key("closed/hidden"));
        for path in ["tracked", "visible"] {
            fs::write(root.join(path), "new").unwrap();
        }
        git(
            &root,
            &["add", "closed/staged", "closed/staged-and-changed"],
        );
        fs::write(folder.join("staged-and-changed"), "more of it").unwrap();
        git(&root, &["add", "-N", "closed/announced"]);
        let after = shell::snapshot(&state, &root, by).unwrap();
        let codes = hidden.map(|name| &*after.files[&format!("closed/{name}")].codes[0]);
        assert_eq!(codes, ["??", "A ", "AM", " A"]);
        let (changed, unsure) =
            shell::changed(before, &after, |_| None, |_| Default::default()).unwrap();
        run.contested = unsure;
        let paths = run.attributed(&changed);
        worktree::record_shell((&state, &root), &run, before, &paths, by).unwrap();
        let mut recorded = worktree::session_paths(&state, &root, "me", by);
        recorded.sort();
        fs::remove_dir_all(base).unwrap();
        assert_eq!(recorded, ["tracked", "visible"]);
        assert_eq!(paths, ["tracked", "visible"]);
    }
}
