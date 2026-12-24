use super::*;
use crate::hook_workspace::resolve_workspace;
use crate::ownership::worktree::left_sessions;

/// The context the hooks may add to a typical session per turn, on average
/// over its turns (issue #222): about 64 tokens. `langspan status` reports
/// what a session actually received; a test holds a typical session to it.
pub const CONTEXT_BUDGET_BYTES_PER_TURN: u64 = 256;
const BRIEF_PEERS: u32 = 6;

#[derive(serde::Deserialize)]
pub(crate) struct LifecycleEvent {
    pub(crate) hook_event_name: String,
    source: Option<String>,
    session_id: Option<String>,
    pub(crate) agent_id: Option<String>,
    cwd: Option<String>,
    prompt: Option<String>,
    /// Claude Code numbers prompts; Codex numbers turns. Either makes a
    /// redelivered prompt event the same request.
    prompt_id: Option<String>,
    turn_id: Option<String>,
    /// StopFailure's error type. Other fields of that event, including the
    /// rendered error text, are never read.
    pub(crate) error: Option<Value>,
    /// PostToolBatch's calls. Only each call's `tool_use_id` is read.
    pub(crate) tool_calls: Option<Value>,
    /// A stop's transcript, opened only with `--usage on` (issue #92).
    transcript_path: Option<String>,
    agent_transcript_path: Option<String>,
}

/// The end of a reply or of a tool batch: bookkeeping, never a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnKind {
    /// Stop, or StopFailure with the host's error type.
    Stop {
        failure: Option<String>,
        read_usage: bool,
    },
    /// The subagent finished: its reply ends, and so does its session.
    SubagentStop,
    /// PostToolBatch, with the tool-call IDs it names, in order.
    Batch { calls: Vec<String>, total: usize },
}

/// Handle a session lifecycle event, or return `None` for any other event so
/// the vendor adapter parses it as a tool call.
pub(crate) fn lifecycle_event(
    body: &[u8],
    vendor: Vendor,
    parse_turn: impl FnOnce(&LifecycleEvent) -> Result<TurnKind, Reply>,
    config: &Config,
    deadline: Instant,
) -> Option<Reply> {
    let source = vendor.name();
    let event: LifecycleEvent = serde_json::from_slice(body).ok()?;
    if let Some(prompt) = vendor.watcher_event()
        && event.agent_id.is_none()
        && let Some(host) = event.session_id.as_deref().filter(|s| valid_host_id(s))
    {
        let opened = event.hook_event_name == prompt;
        if opened
            || matches!(
                event.hook_event_name.as_str(),
                "Stop" | "StopFailure" | "SessionEnd"
            )
        {
            let id = prompt_event_id(event.prompt_id.as_deref().or(event.turn_id.as_deref()));
            let _ =
                crate::hook::between_steps::watch_turn::record(&config.state_dir, host, opened, id);
        }
    }
    let kind = match event.hook_event_name.as_str() {
        "SessionStart" => LifecycleKind::Start,
        "UserPromptSubmit" => LifecycleKind::Prompt {
            prompt: event.prompt.clone(),
        },
        "SessionEnd" => LifecycleKind::End,
        "Stop" | "StopFailure" | "SubagentStop" | "PostToolBatch" => {
            return Some(match parse_turn(&event) {
                Ok(kind) => turn_event(event, kind, source, config, deadline),
                Err(reply) => reply,
            });
        }
        "SubagentStart" => return Some(subagent_started(&event, source, config, deadline)),
        _ => return None,
    };
    if event.agent_id.is_some() {
        return Some(Reply::none(
            "unsupported",
            "subagent lifecycle events are not covered",
        ));
    }
    let Some(host_session) = event.session_id.filter(|id| valid_host_id(id)) else {
        return Some(Reply::none(
            "unsupported",
            "lifecycle event lacks a usable session identity",
        ));
    };
    let config = match resolve_workspace(config, event.cwd.as_deref(), deadline) {
        Ok(config) => config,
        Err(reply) => return Some(reply),
    };
    let (host_session, _) = enter_session(&config, source, host_session, None, deadline);
    let prompted = matches!(kind, LifecycleKind::Prompt { .. });
    let event_id = prompt_event_id(event.prompt_id.or(event.turn_id).as_deref())
        .filter(|_| prompted)
        .map(str::to_owned);
    let start_source = event
        .source
        .as_deref()
        .filter(|_| kind == LifecycleKind::Start);
    let owes = config.native_grok && kind == LifecycleKind::Start;
    let mut reply = lifecycle(
        source,
        (&host_session, derived_parent(source, &host_session)),
        kind,
        (&event.hook_event_name, event_id.as_deref(), start_source),
        &config,
        deadline,
        BRIEFING_LIMIT * usize::from(!config.native_grok),
    );
    if owes {
        let session = format!("{source}.{host_session}");
        let _ = held_once::mark(&config.state_dir.join(OWED_STARTS), &[session], "");
    }
    if prompted {
        super::swarm::observe_for_reply(
            &config.state_dir,
            source,
            &host_session,
            false,
            (&event.hook_event_name, None),
            deadline,
            &mut reply.message_output,
        );
    }
    Some(reply)
}

const OWED_STARTS: &str = "grok-starts";

/// The start briefing a Grok Build session is owed, for a tool's result: Grok
/// shows no text of `SessionStart` or `UserPromptSubmit`, so those deliver none.
pub(super) fn owed_start(session: &Session<'_>, ids: &Identities) -> Option<Reply> {
    session.config.native_grok.then_some(())?;
    let dir = session.config.state_dir.join(OWED_STARTS);
    std::fs::remove_file(held_once::mark_path(&dir, &ids.session_id)).ok()?;
    let (_, host_session) = ids.session_id.split_once('.')?;
    let reply = lifecycle(
        session.source,
        (host_session, session.parent.map(str::to_owned)),
        LifecycleKind::Start,
        ("PostToolUse", None, None),
        session.config,
        session.deadline,
        BRIEFING_LIMIT,
    );
    if reply.stdout.is_empty() {
        let _ = held_once::mark(&dir, std::slice::from_ref(&ids.session_id), "");
        return None;
    }
    Some(reply)
}

/// Registers a subagent below the session that starts it and briefs it with its
/// own session ID first. No later event of a Grok Build subagent names its
/// parent, and a Codex subagent is otherwise told its parent's ID alone.
fn subagent_started(
    event: &LifecycleEvent,
    source: &str,
    config: &Config,
    deadline: Instant,
) -> Reply {
    let usable = |id: &Option<String>| id.clone().filter(|id| valid_host_id(id));
    let own = usable(&event.session_id)
        .zip(usable(&event.agent_id))
        .and_then(|(host, agent)| match config.native_grok {
            true => Some((agent, Some(format!("{source}.{host}")))),
            false => own_session(source, &host, Some(&agent)),
        });
    let Some((own, parent)) = own else {
        return Reply::none("unsupported", "subagent start lacks a usable identity");
    };
    let config = match resolve_workspace(config, event.cwd.as_deref(), deadline) {
        Ok(config) => config,
        Err(reply) => return reply,
    };
    let (own, parent) = enter_session(&config, source, own, parent, deadline);
    lifecycle(
        source,
        (&own, parent),
        LifecycleKind::Start,
        (&event.hook_event_name, None, None),
        &config,
        deadline,
        BRIEFING_LIMIT,
    )
}

/// What a submitted prompt contributes, within the settings of the workspace
/// it resolved to: its summary, if shared, and the names to look up, if code
/// briefing is on.
fn prompt_parts(prompt: Option<&str>, config: &Config) -> (Option<PromptLines>, CodeAsk) {
    let code = prompt.filter(|_| config.code_briefing);
    (
        prompt
            .filter(|_| config.share_prompt)
            .map(PromptLines::new)
            .filter(|lines| lines.summary().is_some()),
        CodeAsk {
            names: code.map(prompt_identifiers).unwrap_or_default(),
            qualifiers: code.map(prompt_qualifiers).unwrap_or_default(),
        },
    )
}

/// What a prompt asks the source index about: its candidate names and the
/// paths and qualifiers that rank their definitions.
#[derive(Default)]
pub(super) struct CodeAsk {
    pub(super) names: Vec<String>,
    pub(super) qualifiers: Vec<String>,
}

/// Record a prompt's summary and line digests. A prompt without a task line
/// whose leading lines a live peer's prompt in the repository begins with
/// too, as when several sessions start from one template, is recorded again
/// under its first line that differs, so that briefings tell them apart.
fn record_prompt(
    step: &impl Fn(&str, Command) -> Result<Response, Failure>,
    session_id: &str,
    lines: &PromptLines,
) -> Result<(), Failure> {
    let Some(summary) = lines.summary() else {
        return Ok(());
    };
    let line_digests = lines.digests();
    let command = |summary: String| Command::SessionPrompt {
        session_id: session_id.to_owned(),
        summary,
        line_digests: line_digests.clone(),
    };
    let response = step("prompt", command(summary.clone()))?;
    let Outcome::SessionPrompted { shared_lines, .. } = response.outcome else {
        return Ok(());
    };
    if lines.task_line().is_some() || shared_lines == 0 {
        return Ok(());
    }
    match lines.0.get(shared_lines as usize) {
        Some(differs) if *differs != summary => {
            step("prompt-differs", command(differs.clone())).map(drop)
        }
        _ => Ok(()),
    }
}

/// A lifecycle event an adapter has already parsed, for a host whose
/// envelope differs from the one `lifecycle_event` reads, in a workspace it
/// has already resolved (`resolve_workspace`), and with the session's parent
/// if it is a subagent. The reply's context is in the shape
/// `lifecycle_event` writes; the adapter translates it.
/// `room` is what is left of the briefing limit for this workspace's
/// context when one reply joins several (at most `BRIEFING_LIMIT`). With
/// less than the whole limit, the briefing is first looked at without
/// delivery and delivered only if it fits `room`; otherwise nothing is
/// delivered, and its messages and check results wait for the next event.
pub fn lifecycle_resolved(
    source: &str,
    (host_session, parent): (&str, Option<String>),
    kind: LifecycleKind,
    event_name: &str,
    config: &Config,
    deadline: Instant,
    room: usize,
) -> Reply {
    if !valid_host_id(host_session) {
        return no_session_identity();
    }
    lifecycle(
        source,
        (host_session, parent),
        kind,
        (event_name, None, Some("startup")),
        config,
        deadline,
        room.min(BRIEFING_LIMIT),
    )
}

fn no_session_identity() -> Reply {
    Reply::none(
        "unsupported",
        "lifecycle event lacks a usable session identity",
    )
}

fn left_apart(
    config: &Config,
    session_id: &str,
    deadline: Instant,
) -> std::thread::JoinHandle<Vec<String>> {
    let (state_dir, root) = (config.state_dir.clone(), config.root.clone());
    let session_id = session_id.to_owned();
    let now = Instant::now();
    let until = now + deadline.saturating_duration_since(now) / 2;
    std::thread::spawn(move || left_sessions(&state_dir, &root, &session_id, until))
}

fn lifecycle(
    source: &str,
    (host_session, parent): (&str, Option<String>),
    kind: LifecycleKind,
    (event_name, event_id, start_source): (&str, Option<&str>, Option<&str>),
    config: &Config,
    deadline: Instant,
    room: usize,
) -> Reply {
    if Instant::now() >= deadline {
        return Reply::none("timeout", "hook deadline elapsed before coordination");
    }
    let nonce = match event_id {
        Some(id) => format!("prompt-{id}"),
        None => format!(
            "life-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ),
    };
    let ids = identities_for(source, host_session, &nonce);
    let starting = kind == LifecycleKind::Start;
    if starting {
        crate::ownership::worktree::push_hook::complete(&config.root, &config.state_dir, deadline);
    }
    let closed = if kind == LifecycleKind::End {
        closed_runs(&config.state_dir, &ids.session_id, "the session ended")
    } else {
        String::new()
    };
    let session = Session::new(config, deadline, source, parent.as_deref(), false);
    let failed = |failure| {
        let mut reply = failure_reply(failure);
        reply.detail.push_str(&closed);
        reply
    };
    let upstream = super::main_moved::look(config, deadline);
    let left = starting.then(|| left_apart(config, &ids.session_id, deadline));
    let _recording = match session.attach(&ids) {
        Ok(recording) => recording,
        Err(failure) => return failed(failure),
    };
    // The default is sent here, at each session event, so that a session
    // whose hook turned presence back on is shown again.
    if session.default_presence()
        && let Err(failure) = session.set_presence(&ids)
    {
        return failed(failure);
    }
    session.report_liveness(&ids, start_source);
    let step = |kind: &str, command: Command| {
        session.call(wire_id(kind, &[source, &ids.operation_id]), command)
    };
    if starting && start_source == Some("startup") {
        crate::install::setup_connection::hook(
            &config.state_dir,
            &config.root,
            source,
            &ids.session_id,
        );
    }
    let join_event = super::swarm::join_event(&kind, source, event_name);
    let (in_swarm, swarm_room) = super::swarm::attach(&step, join_event, source, &ids.session_id);
    let (ask, prompt_recorded) = match kind {
        LifecycleKind::End => {
            let now = Instant::now();
            let until = now + deadline.saturating_duration_since(now) / 2;
            let trail = context::trail_facts(
                &config.state_dir,
                &config.root,
                &ids.session_id,
                config.share_prompt,
                until,
            );
            return match step(
                "session-end",
                Command::SessionEnd {
                    session_id: ids.session_id.clone(),
                    trail: Some(trail),
                },
            ) {
                Ok(_) => end_host_sessions(&session, &ids.session_id, &closed),
                Err(failure) => failed(failure),
            };
        }
        LifecycleKind::Prompt { prompt } => {
            let (lines, ask) = prompt_parts(prompt.as_deref(), config);
            let recorded = lines.is_some();
            if let Some(lines) = lines
                && let Err(failure) = record_prompt(&step, &ids.session_id, &lines)
            {
                return failure_reply(failure);
            }
            (ask, recorded)
        }
        LifecycleKind::Start => (CodeAsk::default(), false),
    };
    session.count_turn(&ids, event_name != "PostToolUse");
    let mut away_note = String::new();
    let (own_id, id_room) = own_id_line(starting, &ids.session_id);
    let room = room.saturating_sub(id_room + swarm_room);
    let since_section = starting
        .then(|| since_section(&step, &config.workspace_id, room, &mut away_note))
        .flatten();
    let room = since_section
        .as_ref()
        .map_or(room, |text| room.saturating_sub(text.len() + 2));
    let (upstream, since_section, room) =
        super::main_moved::after(since_section, config, &ids.session_id, room, upstream);
    // The code section is looked up before the briefing, so that the files
    // this prompt points at are compared with other sessions' in it.
    let code = session.code_context(&ids, ask);
    let mut targets_note = String::new();
    if prompt_recorded
        && let Some((matches, coverage)) = code.as_ref()
        && coverage.scanned
    {
        let paths = prompt_target_paths(matches);
        if !paths.is_empty()
            && let Err(failure) = step(
                "prompt-targets",
                Command::SetPromptTargets {
                    session_id: ids.session_id.clone(),
                    paths,
                },
            )
        {
            targets_note = format!(
                "; prompt targets not recorded: {}",
                failure_reply(failure).detail
            );
        }
    }
    let left = left.and_then(|left| left.join().ok()).unwrap_or_default();
    let code_part = || {
        code.as_ref()
            .map(|(matches, coverage)| (matches.as_slice(), coverage))
    };
    let brief = |kind: &str, deliver: bool| match step(
        kind,
        Command::Brief {
            session_id: ids.session_id.clone(),
            max_peers: BRIEF_PEERS,
            deliver,
            mid_turn: false,
            left: left.clone(),
            recent: starting,
            recent_window_ms: None,
            mcp: false,
            changes_only: !starting,
            confirm: deliver,
            confirm_messages: deliver,
            confirm_inflight: deliver,
            remote_messages: true,
        },
    ) {
        Ok(Response {
            outcome: Outcome::Briefing { briefing },
            ..
        }) => Ok(briefing),
        Ok(other) => Err(Reply::none(
            "unknown",
            format!("unexpected outcome {other:?}"),
        )),
        Err(failure) => Err(failure_reply(failure)),
    };
    // Delivery acknowledges messages and checks. Preview a reduced budget first.
    // If the briefing grows after preview, show everything already delivered.
    let own = config.root.to_str(); // Peers' worktrees are named from it (#674).
    let preview = if room.saturating_add(id_room + swarm_room) >= BRIEFING_LIMIT {
        None
    } else {
        match brief("brief-preview", false) {
            Ok(preview) => {
                Some(session.confirm_recent(preview, &ids.session_id, starting, &mut String::new()))
            }
            Err(reply) => return reply,
        }
    };
    // What the core recorded as told: what the text did not place is
    // forgotten below (review comment 4711375989).
    let mut delivered = None;
    let mut output = None;
    let briefing = match preview {
        Some(None) => None,
        Some(Some(preview)) if !fits_whole(&preview, code_part(), room, own) => {
            targets_note.push_str("; peer briefing deferred: no room left in this reply");
            None
        }
        _ => match session.message_output(&ids, "brief") {
            Ok(guard) => match brief("brief", true) {
                Ok(briefing) => {
                    output = (!briefing.messages.is_empty()
                        || briefing
                            .inflight
                            .iter()
                            .any(|notice| notice.output_key.is_some()))
                    .then_some(guard);
                    delivered = Some(briefing.clone());
                    session.confirm_recent(briefing, &ids.session_id, starting, &mut targets_note)
                }
                Err(reply) => return reply,
            },
            Err(error) => {
                targets_note.push_str(&format!("; peer briefing deferred: {error}"));
                None
            }
        },
    };
    let deliver = briefing.is_some();
    let (context, placed) = compose_context_placed(briefing.as_ref(), code_part(), room, own)
        .map_or((None, None), |(text, placed)| (Some(text), placed));
    targets_note.push_str(&away_note);
    let told_since = since_section.is_some();
    let context = joined(since_section, context);
    let roster = || match &delivered {
        Some(briefing) => briefing.swarm.clone(),
        None => brief("swarm-roster", false).ok()?.swarm,
    };
    let (context, briefed, told_swarm) =
        super::swarm::open(own_id, context, in_swarm, roster, &ids, config);
    if let Some(delivered) = &delivered {
        session.forget_unplaced(
            wire_id("forget", &[source, &ids.operation_id]),
            &ids.session_id,
            delivered,
            placed.as_ref().filter(|_| deliver),
        );
    }
    session.count_placed(&ids, context.as_deref().filter(|_| !config.native_grok));
    let Some(context) = context.clone().filter(|_| briefed) else {
        return nothing_new(context, event_name, &targets_note);
    };
    if let Some(briefing) = &briefing {
        targets_note.push_str(&report_shown(&step, briefing, &context));
    }
    PendingReply {
        session: &session,
        source,
        ids: &ids,
        state_dir: &config.state_dir,
        event_name,
        context,
        placed: placed.filter(|_| deliver),
        upstream,
        output,
        coverage: if deliver || told_since || told_swarm {
            "briefed"
        } else {
            "code_briefed"
        },
        detail: format!(
            "{} peer session(s); {} prompt name(s) found in the source index{targets_note}",
            briefing.as_ref().map_or(0, |b| b.peers.len()),
            code.map_or(0, |(matches, _)| matches.len()),
        ),
    }
    .finish()
}

struct PendingReply<'a> {
    session: &'a Session<'a>,
    source: &'a str,
    ids: &'a Identities,
    state_dir: &'a Path,
    event_name: &'a str,
    context: String,
    placed: Option<langspan_core::Briefing>,
    upstream: Option<super::main_moved::Upstream>,
    output: Option<super::message_output::MessageOutput>,
    coverage: &'static str,
    detail: String,
}

impl PendingReply<'_> {
    fn finish(self) -> Reply {
        if let Some(placed) = &self.placed {
            self.session.confirm_placed(
                wire_id("confirm", &[self.source, &self.ids.operation_id]),
                &self.ids.session_id,
                placed,
            );
        }
        if let Some(up) = self.upstream {
            up.told(self.state_dir);
        }
        let stdout = json!({
            "hookSpecificOutput": {
                "hookEventName": self.event_name,
                "additionalContext": self.context,
            }
        })
        .to_string();
        Reply {
            stdout,
            message_output: self
                .output
                .map_or_else(Vec::new, |guard| guard.placed(self.placed.as_ref())),
            coverage: self.coverage,
            detail: self.detail,
        }
    }
}

/// A starting context's first line, its own session ID, which `--session`
/// and a reply to a message name (issue #687); and the room it takes.
fn own_id_line(starting: bool, session_id: &str) -> (Option<String>, usize) {
    if !starting {
        return (None, 0);
    }
    let line = format!(
        "Your LangSpan session ID is {}.",
        crate::text::clean(session_id, 160)
    );
    let room = line.len() + 2;
    (Some(line), room)
}

/// `first`, a blank line and `rest`, of those that are there.
pub(super) fn joined(first: Option<String>, rest: Option<String>) -> Option<String> {
    match (first, rest) {
        (Some(first), Some(rest)) => Some(format!("{first}\n\n{rest}")),
        (first, rest) => first.or(rest),
    }
}

/// The reply when nothing was briefed: empty, or `context`, a starting
/// context's own session ID alone.
fn nothing_new(context: Option<String>, event_name: &str, note: &str) -> Reply {
    let mut reply = Reply::none("no_briefing", format!("no new relevant peer work{note}"));
    if let Some(context) = context {
        reply.stdout = json!({
            "hookSpecificOutput": {
                "hookEventName": event_name,
                "additionalContext": context,
            }
        })
        .to_string();
    }
    reply
}

/// The "since the last session here" section for a starting session
/// (roadmap C10): only while the workspace has been away, with no
/// interactive session at work since, and only when something happened.
/// A failure to ask is noted and leaves the briefing as it would have been.
/// The section and the separator after it fit `room`; with too little room
/// for even its shortest form, it is left out and the note says so.
fn since_section(
    step: &dyn Fn(&str, Command) -> Result<Response, Failure>,
    workspace_id: &str,
    room: usize,
    note: &mut String,
) -> Option<String> {
    let after_ms = match context::away_after_ms() {
        Ok(after_ms) => after_ms,
        Err(message) => {
            note.push_str(&format!("; since-away section left out: {message}"));
            return None;
        }
    };
    let asked = Command::Recap {
        workspace_id: workspace_id.into(),
        tag: None,
        since: Some(langspan_core::SinceFrom::Away { after_ms }),
    };
    let since = match step("since-away", asked) {
        Ok(Response {
            outcome: Outcome::Recap { recap },
            ..
        }) => recap.since?,
        Ok(_) => {
            note.push_str(
                "; since-away section left out: the daemon answered with another outcome",
            );
            return None;
        }
        Err(failure) => {
            note.push_str(&format!(
                "; since-away section left out: {}",
                failure_reply(failure).detail
            ));
            return None;
        }
    };
    context::away_section(&since, workspace_id, room, note)
}

/// The LangSpan host identity an event belongs to, and the parent's
/// LangSpan session ID for a subagent. A Claude Code subagent's events carry
/// the parent's `session_id` and the subagent's own `agent_id`; each
/// subagent is a session of its own. A Grok Build subagent already has its own
/// `session_id`, which its stop repeats as `agent_id`. `None` when the agent ID cannot make one.
pub fn own_session(
    source: &str,
    host_session: &str,
    agent: Option<&str>,
) -> Option<(String, Option<String>)> {
    match agent.filter(|agent| *agent != host_session) {
        None => Some((host_session.to_owned(), None)),
        Some(agent) => subagent_session(host_session, agent)
            .map(|own| (own, Some(format!("{source}.{host_session}")))),
    }
}

/// End every other session of the host session `own` belongs to: the plain
/// one and those derived for other workspaces (roadmap A14). A user-level
/// install only; a failure leaves them to end with the daemon's own
/// liveness checks, and says so.
fn end_host_sessions(session: &Session<'_>, own: &str, closed: &str) -> Reply {
    let others = other_sessions_ended(session, own);
    Reply::none(
        "session_ended",
        format!("session marked ended{others}{closed}"),
    )
}

fn other_sessions_ended(session: &Session<'_>, own: &str) -> String {
    if !session.config.user_level {
        return String::new();
    }
    let Ok(Response {
        outcome: Outcome::Status { state, .. },
        ..
    }) = session.call(
        wire_id("session-end-status", &[session.source, own]),
        Command::Status,
    )
    else {
        return "; the host session's sessions in other repositories were not looked up".into();
    };
    let host = own
        .strip_prefix(&format!("{}.", session.source))
        .unwrap_or(own);
    let mut ended = 0;
    for id in sessions_of_host(&state, session.source, host)
        .into_iter()
        .filter(|id| id != own)
    {
        let result = session.call(
            wire_id("session-end-derived", &[session.source, &id]),
            Command::SessionEnd {
                session_id: id,
                trail: None,
            },
        );
        ended += usize::from(result.is_ok());
    }
    if ended == 0 {
        String::new()
    } else {
        format!("; {ended} session(s) in other repositories ended")
    }
}

/// Close `session_id`'s shell runs that got no result, for a hook's detail:
/// empty when there were none.
fn closed_runs(state_dir: &Path, session_id: &str, why: &str) -> String {
    let edits = match crate::shell::close_edits(state_dir, session_id) {
        0 => String::new(),
        closed => format!("; {closed} edit call(s) that got no result closed"),
    };
    match crate::shell::close_session(state_dir, session_id, why) {
        0 => edits,
        closed => format!("; {closed} shell run(s) that got no result closed{edits}"),
    }
}

/// Stop, StopFailure, SubagentStop and PostToolBatch
/// ([ADR 0027](../docs/adr/0027-turn-and-batch-events.md)). Nothing is ever
/// printed for a stop: on Claude Code, output from a Stop or SubagentStop
/// hook keeps the agent going, and StopFailure output is ignored.
fn turn_event(
    event: LifecycleEvent,
    kind: TurnKind,
    source: &str,
    config: &Config,
    deadline: Instant,
) -> Reply {
    let Some(host_session) = event.session_id.filter(|id| valid_host_id(id)) else {
        return Reply::none(
            "unsupported",
            "lifecycle event lacks a usable session identity",
        );
    };
    let Some((own, parent)) = own_session(source, &host_session, event.agent_id.as_deref()) else {
        return Reply::none(
            "unsupported",
            "subagent identity is outside supported grammar",
        );
    };
    let worker =
        (kind == TurnKind::SubagentStop && config.user_level).then(|| format!("{source}.{own}"));
    if let Some(plain) = &worker {
        super::ended_workers::owe(&config.state_dir, plain);
    }
    let config = match resolve_workspace(config, event.cwd.as_deref(), deadline) {
        Ok(config) => config,
        Err(reply) => {
            let Some(plain) = &worker else {
                return reply;
            };
            let session = Session::new(config, deadline, source, None, false);
            if !super::ended_workers::end_worker(&session, plain) {
                return reply;
            }
            super::ended_workers::settled(&config.state_dir, plain);
            return Reply::none(
                "subagent_ended",
                format!(
                    "{}; subagent sessions ended in every repository",
                    reply.detail
                ),
            );
        }
    };
    let (own, parent) = enter_session(&config, source, own, parent, deadline);
    if Instant::now() >= deadline {
        return Reply::none("timeout", "hook deadline elapsed before coordination");
    }
    let session = Session::new(&config, deadline, source, parent.as_deref(), false);
    let prompt = prompt_event_id(event.prompt_id.or(event.turn_id).as_deref()).map(str::to_owned);
    let transcript = match &kind {
        TurnKind::Stop {
            read_usage: true, ..
        } => Some(event.transcript_path),
        TurnKind::SubagentStop => Some(event.agent_transcript_path),
        TurnKind::Batch { .. }
        | TurnKind::Stop {
            read_usage: false, ..
        } => None,
    }
    .filter(|_| config.usage);
    let mut reply = match kind {
        TurnKind::Batch { calls, total } => session.batch(&own, &calls, total),
        TurnKind::Stop { failure, .. } => session.stop(&own, failure, prompt, false),
        TurnKind::SubagentStop => session.stop(&own, None, None, true),
    };
    if let Some(plain) = worker.filter(|_| reply.coverage == "subagent_ended") {
        super::ended_workers::settled(&config.state_dir, &plain);
    }
    if let Some(transcript) = transcript.filter(|_| reply.coverage != "no_session") {
        let recorded = session.record_usage(&own, transcript.as_deref());
        reply.detail.push_str(&recorded);
    }
    super::swarm::observe_for_reply(
        &config.state_dir,
        source,
        &own,
        event.agent_id.is_some(),
        (&event.hook_event_name, None),
        deadline,
        &mut reply.message_output,
    );
    reply
}

impl Session<'_> {
    /// End the reply: complete the tool admissions still open, and for a
    /// subagent end its session. A stop carries no identity of its own and
    /// may come more than once for one prompt, so each is a new request;
    /// repeating one releases nothing more. A session the coordinator never
    /// saw is not registered just to be stopped.
    fn stop(
        &self,
        own: &str,
        failure: Option<String>,
        prompt_id: Option<String>,
        end_session: bool,
    ) -> Reply {
        let nonce = format!(
            "stop-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let ids = identities_for(self.source, own, &nonce);
        let closed = closed_runs(&self.config.state_dir, &ids.session_id, "the reply ended");
        let stopped = self.call(
            wire_id("session-stop", &[self.source, &ids.operation_id]),
            Command::SessionStop {
                session_id: ids.session_id.clone(),
                failure: failure.clone(),
                prompt_id,
            },
        );
        let released = match stopped {
            Ok(Response {
                outcome: Outcome::SessionStopped { released, .. },
                ..
            }) => released.len(),
            Ok(other) => {
                return Reply::none("unknown", format!("unexpected outcome {other:?}"));
            }
            Err(Failure::Rejected(message)) if message.starts_with("session_not_found") => {
                return Reply::none(
                    "no_session",
                    format!(
                        "the coordinator has no record of this session; nothing to release{closed}"
                    ),
                );
            }
            Err(failure) => {
                let mut reply = failure_reply(failure);
                reply.detail.push_str(&closed);
                return reply;
            }
        };
        let mut detail = format!("reply ended; {released} open admission(s) released{closed}");
        if let Some(failure) = failure {
            detail.push_str(&format!("; the host reported error type {failure}"));
        }
        if !end_session {
            return Reply::none("stopped", detail);
        }
        match self.call(
            wire_id("session-end", &[self.source, &ids.operation_id]),
            Command::SessionEnd {
                session_id: ids.session_id.clone(),
                trail: None,
            },
        ) {
            Ok(_) => Reply::none(
                "subagent_ended",
                format!(
                    "{detail}; subagent session ended{}",
                    other_sessions_ended(self, &ids.session_id)
                ),
            ),
            Err(failure) => {
                let mut reply = failure_reply(failure);
                reply.detail = format!("{detail}; ending the subagent session: {}", reply.detail);
                reply
            }
        }
    }

    /// Record the end of a tool batch, then deliver what changed around the
    /// session since it was last told, if anything did. The request ID comes
    /// from the batch's tool calls, so a redelivered batch is one record.
    fn batch(&self, own: &str, calls: &[String], total: usize) -> Reply {
        if calls.is_empty() {
            return Reply::none(
                "unsupported",
                "PostToolBatch names no tool call with a usable identity",
            );
        }
        let named = &calls[..calls.len().min(langspan_core::MAX_BATCH_OPERATIONS)];
        let key = named.join("\n");
        let ids = identities_for(self.source, own, &wire_id("batch", &[&key]));
        if let Err(failure) = self.attach(&ids) {
            return failure_reply(failure);
        }
        let operation_ids: Vec<String> = named
            .iter()
            .map(|call| identities_for(self.source, own, call).operation_id)
            .collect();
        if let Err(failure) = self.call(
            wire_id("tool-batch", &[self.source, &ids.session_id, &key]),
            Command::ObserveToolBatch {
                session_id: ids.session_id.clone(),
                operation_ids,
                calls: u32::try_from(total).unwrap_or(u32::MAX),
            },
        ) {
            return failure_reply(failure);
        }
        let detail = format!("batch of {total} tool call(s) recorded");
        let news = self.news(&ids);
        self.record_context(
            wire_id("context-batch", &[self.source, &ids.session_id, &key]),
            &ids.session_id,
            news.as_ref().map_or(0, |(text, _)| text.len()),
            false,
        );
        match news {
            Some((context, message_output)) => Reply {
                message_output,
                stdout: json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PostToolBatch",
                        "additionalContext": context,
                    }
                })
                .to_string(),
                coverage: "batch_briefed",
                detail: format!("{detail}; briefing delivered mid-turn"),
            },
            None => Reply::none("batch_recorded", detail),
        }
    }
}

/// Tell the coordinator which interface notices of `briefing` the context
/// `text` placed showed, so a between-step watcher does not tell them
/// again (issue #214). Returns a note for the hook's diagnostic when that
/// fails; the briefing is delivered either way, and the cost of a failure
/// is one notice told twice.
fn report_shown(
    step: &impl Fn(&str, Command) -> Result<Response, Failure>,
    briefing: &langspan_core::Briefing,
    text: &str,
) -> String {
    let notice_ids = shown_notice_ids(briefing, text);
    if notice_ids.is_empty() {
        return String::new();
    }
    match step(
        "notices-shown",
        Command::InterfaceShown {
            session_id: briefing.session_id.clone(),
            notice_ids,
        },
    ) {
        Ok(_) => String::new(),
        Err(failure) => format!(
            "; shown interface notices not recorded: {}",
            failure_reply(failure).detail
        ),
    }
}

impl Session<'_> {
    /// Confirm the journal section within its share of the hook deadline.
    fn confirm_recent(
        &self,
        mut briefing: langspan_core::Briefing,
        session_id: &str,
        starting: bool,
        note: &mut String,
    ) -> Option<langspan_core::Briefing> {
        if let Some(recent) = briefing.recent.as_mut() {
            let share = (Instant::now() + self.config.budget / 4).min(self.deadline);
            if let Err(reason) =
                context::confirm_left(&self.config.state_dir, session_id, recent, share)
            {
                briefing.recent = None;
                note.push_str(&format!("; recent changes left out: {reason}"));
            }
        }
        (has_content(&briefing) && (starting || briefing.changed)).then_some(briefing)
    }

    /// The briefing, if it differs from the last one delivered to this
    /// session. Any failure is no news.
    pub(super) fn news(&self, ids: &Identities) -> Option<(String, Vec<OutputConfirmation>)> {
        if Instant::now() >= self.deadline {
            return None;
        }
        let guard = self.message_output(ids, "brief-mid-turn").ok()?;
        let response = self
            .call(
                guard.brief_id.clone(),
                Command::Brief {
                    session_id: ids.session_id.clone(),
                    max_peers: BRIEF_PEERS,
                    deliver: true,
                    mid_turn: true,
                    left: Vec::new(),
                    recent: false,
                    recent_window_ms: None,
                    mcp: false,
                    changes_only: true,
                    confirm: true,
                    confirm_messages: true,
                    confirm_inflight: true,
                    remote_messages: true,
                },
            )
            .ok()?;
        let Outcome::Briefing { briefing } = response.outcome else {
            return None;
        };
        let shown = briefing.changed && has_content(&briefing);
        let (text, placed) = if shown {
            let (text, placed) =
                render_briefing_placed(&briefing, BRIEFING_LIMIT, self.root.to_str());
            (Some(text), Some(placed))
        } else {
            (None, None)
        };
        // What the text did not place was recorded as told: it is not.
        self.forget_unplaced(
            wire_id("forget-mid-turn", &[self.source, &ids.operation_id]),
            &ids.session_id,
            &briefing,
            placed.as_ref(),
        );
        if let Some(text) = &text {
            let _ = report_shown(
                &|kind: &str, command| {
                    self.call(wire_id(kind, &[self.source, &ids.operation_id]), command)
                },
                &briefing,
                text,
            );
        }
        if let Some(placed) = &placed {
            self.confirm_placed(
                wire_id("confirm-mid-turn", &[self.source, &ids.operation_id]),
                &ids.session_id,
                placed,
            );
        }
        text.map(|text| (text, guard.placed(placed.as_ref())))
    }

    /// Have the core record as told what `placed`, this hook's text, shows
    /// (issue #531). Within the deadline; a failure, or a daemon of an
    /// earlier build, leaves the items untold, so they are told again.
    fn confirm_placed(
        &self,
        request_id: String,
        session_id: &str,
        placed: &langspan_core::Briefing,
    ) {
        let mut keys = langspan_core::briefing_keys(placed);
        keys.truncate(langspan_core::MAX_TOLD);
        if keys.is_empty() || Instant::now() >= self.deadline {
            return;
        }
        let _ = self.call(
            request_id,
            Command::ConfirmTold {
                session_id: session_id.to_owned(),
                keys,
            },
        );
    }

    /// Have the core forget the items of `delivered` that `placed`, what
    /// this hook's text showed in full, does not hold (review comment
    /// 4711375989), so the next briefing tells them. Within the deadline;
    /// a failure leaves them told, as before this record existed.
    fn forget_unplaced(
        &self,
        request_id: String,
        session_id: &str,
        delivered: &langspan_core::Briefing,
        placed: Option<&langspan_core::Briefing>,
    ) {
        let keys = unplaced_keys(delivered, placed);
        if keys.is_empty() || Instant::now() >= self.deadline {
            return;
        }
        let _ = self.call(
            request_id,
            Command::ForgetTold {
                session_id: session_id.to_owned(),
                keys,
            },
        );
    }

    /// Record that `bytes` of text went into the session's context, at a
    /// turn's start when `turn` (issue #222). A measurement only: within
    /// the hook's deadline, and any failure is left unsaid.
    pub(super) fn record_context(
        &self,
        request_id: String,
        session_id: &str,
        bytes: usize,
        turn: bool,
    ) {
        if (bytes == 0 && !turn) || Instant::now() >= self.deadline {
            return;
        }
        let _ = self.call(
            request_id,
            Command::RecordContext {
                session_id: session_id.to_owned(),
                bytes: u64::try_from(bytes).unwrap_or(u64::MAX),
                turn,
            },
        );
    }

    /// Count a start or prompt as a turn (issue #222), one that adds nothing
    /// too. Done before the hook's slow steps, so a hook that runs out of its
    /// budget once its briefing is asked for has still counted the turn
    /// (issue #753). The briefing call after it has the same deadline, so a
    /// hook out of time before it counted the turn gets no briefing either.
    pub(super) fn count_turn(&self, ids: &Identities, turn: bool) {
        self.record_context(
            wire_id("context", &[self.source, &ids.operation_id]),
            &ids.session_id,
            0,
            turn,
        );
    }

    /// Add the CONTEXT a start or prompt placed in the session to the turn
    /// `count_turn` counted.
    pub(super) fn count_placed(&self, ids: &Identities, context: Option<&str>) {
        self.record_context(
            wire_id("context-placed", &[self.source, &ids.operation_id]),
            &ids.session_id,
            context.map_or(0, str::len),
            false,
        );
    }

    /// Definitions of names from the owner's prompt, from the source index.
    /// A read-only query that the daemon never records. Any failure is
    /// nothing to say.
    pub(super) fn code_context(
        &self,
        ids: &Identities,
        ask: CodeAsk,
    ) -> Option<(
        Vec<langspan_core::NameContext>,
        langspan_core::GraphCoverage,
    )> {
        if ask.names.is_empty() || Instant::now() >= self.deadline {
            return None;
        }
        let response = self
            .call(
                wire_id("code-context", &[self.source, &ids.operation_id]),
                Command::GraphContext {
                    workspace_id: self.config.workspace_id.clone(),
                    names: ask.names,
                    limit: langspan_core::CONTEXT_DEFINITIONS,
                    rank: true,
                    session_id: Some(ids.session_id.clone()),
                    qualifiers: ask.qualifiers,
                },
            )
            .ok()?;
        match response.outcome {
            Outcome::GraphContext { matches, coverage } => Some((matches, coverage)),
            _ => None,
        }
    }
}
