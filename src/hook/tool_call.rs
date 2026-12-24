use super::*;
use crate::ownership::worktree;
mod edit_mark;

/// The host identity of a subagent: the parent's host session joined to the
/// subagent's ID, so each subagent is its own LangSpan session with its own
/// read and written versions. An agent ID outside the grammar, or long
/// enough to push the joined ID past 100 bytes, is replaced by a digest, so
/// two subagents never share an identity.
pub fn subagent_session(host_session: &str, agent_id: &str) -> Option<String> {
    if !valid_host_id(host_session) || agent_id.is_empty() || agent_id.len() > 4096 {
        return None;
    }
    let plain = agent_id.len() <= 40
        && agent_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte));
    let agent = if plain {
        agent_id.to_owned()
    } else {
        format!(
            "h{}",
            &sha256::hex(&sha256::digest(agent_id.as_bytes()))[..24]
        )
    };
    let joined = format!("{host_session}.{agent}");
    valid_host_id(&joined).then_some(joined)
}

pub fn headless_host(source: &str) -> bool {
    Vendor::of_source(source).is_some_and(Vendor::headless)
}

fn coordination_deadline(phase: Phase, deadline: Instant) -> Instant {
    if matches!(phase, Phase::Pre) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        deadline - (remaining / 2).min(Duration::from_millis(50))
    } else {
        deadline
    }
}

fn not_here(
    operation: &Operation,
    config: &Config,
    ids: &Identities,
    deadline: Instant,
) -> Option<Reply> {
    if !valid_host_id(&operation.host_session) || !valid_host_id(&operation.tool_use_id) {
        return Some(Reply::none(
            "unsupported",
            "missing or unusable native tool identity",
        ));
    }
    if Instant::now() >= deadline {
        return Some(Reply::none(
            "timeout",
            "hook deadline elapsed before coordination",
        ));
    }
    super::own_folder::before(operation, config, ids, deadline)
}

pub fn execute(operation: Operation, config: &Config, deadline: Instant) -> Reply {
    let ids = identities_for(
        &operation.source,
        &operation.host_session,
        &operation.tool_use_id,
    );
    if let Some(reply) = not_here(&operation, config, &ids, deadline) {
        return reply;
    }
    let followed = super::own_folder::after(&operation, config, deadline);
    let identity = langspan_core::ToolIdentity {
        operation_id: ids.operation_id.clone(),
        source: operation.source,
        tool: operation.tool,
        input_digest: operation.input_fingerprint,
    };
    // An edit's files, for a shell run of another session going at the same
    // time (ADR 0011): before a call, the versions it starts from; after
    // one, what it left. Both are read here, on entry and before any daemon
    // call, so that a shell write landing while this hook waits on the
    // daemon is not taken for the edit's result.
    let preparing = matches!(operation.phase, Phase::Pre)
        .then(|| edit_mark::EditStart::prepare(config, &ids, &operation.paths));
    let marked_after = matches!(operation.phase, Phase::Post(_))
        .then(|| edit_mark::versions(&config.root, &operation.paths));
    let files = match operation.phase {
        Phase::Post(ToolResult::Succeeded) | Phase::Read => {
            observed_files(&config.root, &operation.paths)
        }
        _ => Vec::new(),
    };
    let report = match operation.phase {
        Phase::Post(result) => Some(super::spool::Report::Post {
            result,
            paths: operation.paths.clone(),
            files: files.clone(),
        }),
        Phase::Read => Some(super::spool::Report::Read {
            files: files.clone(),
        }),
        Phase::ShellPost { .. } => Some(super::spool::Report::Shell),
        Phase::Pre | Phase::ShellPre { .. } => None,
    };
    let report_id = report
        .as_ref()
        .map(|report| report_request_id(&identity.source, &ids, report));
    let resent = resend_owed(
        config,
        deadline,
        &super::spool::Live {
            session: &ids.session_id,
            request_id: report_id.as_deref(),
            newer: matches!(operation.phase, Phase::Post(_) | Phase::Read).then_some(
                super::spool::Superseding {
                    paths: &operation.paths,
                    edit: matches!(operation.phase, Phase::Post(_)),
                },
            ),
        },
    );
    let mut session = Session::new(
        config,
        coordination_deadline(operation.phase, deadline),
        &identity.source,
        operation.parent.as_deref(),
        matches!(operation.phase, Phase::Pre | Phase::ShellPre { .. }),
    );
    let journaled = matches!(operation.phase, Phase::Post(ToolResult::Succeeded)).then(|| {
        worktree::record_with_edits(
            &config.state_dir,
            &config.root,
            &ids.session_id,
            &operation.paths,
            worktree::Origin::Edit {
                operation_id: &ids.operation_id,
            },
            &operation.edits,
        )
    });
    let prepared = match preparing
        .map(|work| work.ready(session.deadline))
        .transpose()
    {
        Ok(result) => result,
        Err(reply) => return reply,
    };
    let mut reply = match operation.phase {
        Phase::Pre => {
            let reply = session.pre(
                &ids,
                &identity,
                operation.paths.clone(),
                (&operation.edits, &operation.contents),
                operation.snapshot_unknown,
                if operation.pre_tool_context {
                    BreakCheck::Now
                } else {
                    BreakCheck::Off
                },
            );
            if !reply.coverage.starts_with("denied") {
                worktree::before_edit(
                    &config.state_dir,
                    &ids.operation_id,
                    &config.root,
                    &operation.paths,
                );
            }
            reply
        }
        Phase::Post(result) => session.observe(&ids, &identity, operation.paths, result, files),
        Phase::Read => session.read(&ids, files),
        Phase::ShellPre {
            unknown,
            background,
        } => session.shell_pre(
            &ids,
            &identity,
            operation.paths,
            unknown,
            background,
            operation.shell.as_ref(),
            operation.pre_tool_context,
        ),
        Phase::ShellPost { background, ran } => session.shell_post(
            &ids,
            &identity,
            (operation.turn_news == TurnNews::All, background, ran),
        ),
    };
    if matches!(operation.phase, Phase::ShellPost { ran: true, .. })
        && config.presence
        && answered(&reply)
        && let Some(call) = operation.shell.as_ref()
    {
        let paths = shell_looked_at(&config.root, call);
        let looked = if paths.is_empty() {
            Ok(0)
        } else {
            session
                .attach(&ids)
                .and_then(|_| session.look(&ids, langspan_core::PresenceKind::Shell, paths))
        };
        match looked {
            Ok(0) => {}
            Ok(count) => reply.detail = format!("{}; {count} path(s) looked at", reply.detail),
            Err(failure) => {
                reply.detail = format!(
                    "{}; presence not recorded: {}",
                    reply.detail,
                    failure_reply(failure).detail
                )
            }
        }
    }
    if let Some(Err(error)) = journaled {
        reply.detail = format!("{}; line journal: journal: {error}", reply.detail);
    }
    let marked = match (operation.phase, prepared, marked_after) {
        (Phase::Pre, Some(edit), _) if !reply.coverage.starts_with("denied") => Some(
            edit.and_then(crate::shell::PreparedEdit::publish)
                .map_err(|e| e.to_string()),
        ),
        (Phase::Post(_), _, Some(after)) => Some(crate::shell::edit_finished(
            &config.state_dir,
            &ids.operation_id,
            &ids.session_id,
            &config.root,
            after,
        )),
        _ => None,
    };
    if let Some(Err(error)) = marked {
        reply.detail = format!("{}; edit mark: {error}", reply.detail);
    }
    if let (Some(report), Some(request_id)) = (report, report_id)
        && session.unreachable.get()
    {
        let (created_ms, created_wall_ms) = super::spool::clocks();
        let entry = super::spool::Entry {
            request_id,
            created_ms,
            created_wall_ms,
            tries: 0,
            workspace_id: config.workspace_id.clone(),
            root: config.root.clone(),
            source: identity.source.clone(),
            host_session: operation.host_session.clone(),
            tool_use_id: operation.tool_use_id.clone(),
            tool: identity.tool.clone(),
            input_digest: identity.input_digest.clone(),
            parent: operation.parent.clone(),
            presence: super::spool::Presence {
                shown: config.presence,
                window_ms: config.presence_window_ms,
            },
            report,
        };
        reply.detail = match super::spool::keep(&config.state_dir, &entry, || {
            if matches!(entry.report, super::spool::Report::Shell)
                && let Err(error) =
                    crate::shell::sync_computed(&config.state_dir, &ids.operation_id)
            {
                crate::text::log_line::log_json(
                    &serde_json::json!({"event":"kept_run_not_synced","detail":error.to_string()}),
                );
            }
        }) {
            Ok(()) => format!(
                "{}; kept to send again at the next hook run that reaches the coordinator",
                reply.detail
            ),
            Err(error) => format!("{}; could not be kept to send again: {error}", reply.detail),
        };
    }
    if let Some(resent) = resent {
        reply.detail = format!("{}; {resent}", reply.detail);
    }
    if operation.turn_news != TurnNews::Nothing && reply.stdout.is_empty() && answered(&reply) {
        place_news(&session, &ids, operation.turn_news, &mut reply);
    }
    followed.inspect(|said| super::own_folder::tell(&mut reply, "PostToolUse", said));
    session.record_context(
        wire_id(
            "context-tool",
            &[
                &identity.source,
                &ids.operation_id,
                &format!("{:?}", operation.phase),
            ],
        ),
        &ids.session_id,
        reply_context_bytes(&reply.stdout),
        false,
    );
    report_advisory_liveness(&session, &ids, &reply);
    reply
}

fn answered(reply: &Reply) -> bool {
    !matches!(
        reply.coverage,
        "timeout" | "unavailable" | "unknown" | "unsupported"
    )
}

fn report_advisory_liveness(session: &Session<'_>, ids: &Identities, reply: &Reply) {
    if answered(reply) {
        session.report_liveness(ids, None);
    }
}
/// The request ID of the report a spool entry stands for: the one its first
/// call to record the observation carries, so a resend is the same request.
fn report_request_id(source: &str, ids: &Identities, report: &super::spool::Report) -> String {
    match report {
        super::spool::Report::Post { result, .. } => post_request_id(source, ids, *result),
        super::spool::Report::Read { .. } => {
            wire_id("source-read", &[source, &ids.session_id, &ids.operation_id])
        }
        super::spool::Report::Shell => wire_id(
            "observe-shell",
            &[source, &ids.session_id, &ids.operation_id],
        ),
    }
}

pub(super) fn post_request_id(source: &str, ids: &Identities, result: ToolResult) -> String {
    let phase = match result {
        ToolResult::Succeeded => "post_tool_use",
        _ => "post_tool_use_failure",
    };
    wire_id(
        &format!("observe-{phase}"),
        &[source, &ids.session_id, &ids.operation_id],
    )
}

/// Send what earlier hook runs could not, before this run's own report
/// ([ADR 0014](../docs/adr/0014-observation-spool.md)). Only when the daemon
/// accepts a connection (the client's nonblocking connect, bounded like the
/// rest), so a daemon that is down or not accepting spends no tries,
/// and within half of what is left of this run's budget. `live` is this run's
/// own report: the same report kept earlier, and older ones of the same
/// files, are owed no longer.
fn resend_owed(
    config: &Config,
    deadline: Instant,
    live: &super::spool::Live<'_>,
) -> Option<String> {
    let now = Instant::now();
    let until = now + deadline.saturating_duration_since(now) / 2;
    if !super::spool::directory(&config.state_dir).is_dir()
        || !crate::ipc::client::accepts(&config.state_dir, until)
    {
        return None;
    }
    super::spool::resend(&config.state_dir, live, |entry| {
        resend(config, until, entry)
    })
    .describe()
}

/// Make the report an entry stands for, as the run that kept it would have,
/// with the versions it read then. Every call has the request ID that run
/// used, so whatever the daemon already recorded is answered from its
/// receipt. Against a restarted daemon the session's registration is answered
/// from its receipt too, so the session stays from the earlier generation:
/// the observation is recorded as history (its admission ended with the
/// restart), and neither a written version nor a completion is recorded.
fn resend(config: &Config, until: Instant, entry: &super::spool::Entry) -> super::spool::Sent {
    let config = Config {
        workspace_id: entry.workspace_id.clone(),
        root: entry.root.clone(),
        presence: entry.presence.shown,
        presence_window_ms: entry.presence.window_ms,
        registered: false,
        ..config.clone()
    };
    let ids = identities_for(&entry.source, &entry.host_session, &entry.tool_use_id);
    let identity = langspan_core::ToolIdentity {
        operation_id: ids.operation_id.clone(),
        source: entry.source.clone(),
        tool: entry.tool.clone(),
        input_digest: entry.input_digest.clone(),
    };
    let mut session = Session::new(
        &config,
        until,
        &entry.source,
        entry.parent.as_deref(),
        false,
    );
    match &entry.report {
        super::spool::Report::Post {
            result,
            paths,
            files,
        } => {
            session.observe(&ids, &identity, paths.clone(), *result, files.clone());
        }
        super::spool::Report::Read { files } => {
            session.read(&ids, files.clone());
        }
        super::spool::Report::Shell => {
            session.shell_post(&ids, &identity, (false, false, true));
        }
    }
    if session.unreachable.get() {
        super::spool::Sent::Unreachable
    } else {
        super::spool::Sent::Answered
    }
}

/// Stable map ordering; only the digest enters storage, never edit text.
pub fn input_fingerprint(tool: &str, input: &Value) -> String {
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<_> = map.keys().collect();
                keys.sort();
                Value::Object(
                    keys.into_iter()
                        .map(|key| (key.clone(), canonical(&map[key])))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
            value => value.clone(),
        }
    }
    let bytes = serde_json::to_vec(&json!(["langspan-tool-input-v1", tool, canonical(input)]))
        .unwrap_or_default();
    sha256::hex(&sha256::digest(&bytes))
}

impl Session<'_> {
    pub(super) fn told_waiting(&self, ids: &Identities, mut reply: Reply) -> Reply {
        place_news(self, ids, TurnNews::All, &mut reply);
        let bytes = reply_context_bytes(&reply.stdout);
        self.record_context(
            wire_id("context-waiting", &[self.source, &ids.operation_id]),
            &ids.session_id,
            bytes,
            false,
        );
        reply
    }
}

fn place_news(session: &Session<'_>, ids: &Identities, which: TurnNews, reply: &mut Reply) {
    if let Some(start) = super::lifecycle::owed_start(session, ids) {
        reply.stdout = start.stdout;
        reply.message_output = start.message_output;
        reply.detail = format!("{}; start briefing delivered mid-turn", reply.detail);
        return;
    }
    if let Some((context, message_output)) = session.news(ids, which) {
        let context = with_entry_heading(session.config, &ids.session_id, context);
        reply.message_output = message_output;
        reply.stdout = Reply::told("PostToolUse", &context);
        reply.detail = format!("{}; briefing delivered mid-turn", reply.detail);
    }
}
